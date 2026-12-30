//! Async BEP block puller, server request handler, and peer synchronization driver.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

use oxisync_config::{FolderType, IgnoreMatcher};
use oxisync_db::MetadataStore;
use oxisync_fs::{atomic_write_file, safe_join, scan_folder};
use oxisync_net::BepConnection;
use oxisync_proto::{
    BepMessage, ClusterConfig, ErrorCode, FileInfo, FileInfoType, Hello, Index, MessageCompression,
    Request, Response,
};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::EngineError;
use crate::plan::{SyncAction, plan_folder_sync};
use crate::version::increment_vector;

/// Summary of a completed folder sync exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncSummary {
    /// Files downloaded and verified via SHA-256.
    pub files_pulled: usize,
    /// Directories created locally.
    pub dirs_created: usize,
    /// Block requests served to the remote peer.
    pub requests_served: usize,
}

/// Serves a single incoming BEP [`Request`] strictly inside `folder_root`.
#[must_use]
pub fn handle_block_request(folder_root: &Path, req: &Request) -> Response {
    let Ok(path) = safe_join(folder_root, &req.name) else {
        return Response {
            id: req.id,
            data: Vec::new(),
            code: ErrorCode::InvalidFile,
        };
    };
    let Ok(size_usize) = usize::try_from(req.size) else {
        return Response {
            id: req.id,
            data: Vec::new(),
            code: ErrorCode::Generic,
        };
    };
    let Ok(offset_u64) = u64::try_from(req.offset) else {
        return Response {
            id: req.id,
            data: Vec::new(),
            code: ErrorCode::Generic,
        };
    };

    let Ok(mut file) = std::fs::File::open(path) else {
        return Response {
            id: req.id,
            data: Vec::new(),
            code: ErrorCode::NoSuchFile,
        };
    };
    if file.seek(SeekFrom::Start(offset_u64)).is_err() {
        return Response {
            id: req.id,
            data: Vec::new(),
            code: ErrorCode::Generic,
        };
    }

    let mut data = vec![0u8; size_usize];
    if file.read_exact(&mut data).is_err() {
        return Response {
            id: req.id,
            data: Vec::new(),
            code: ErrorCode::Generic,
        };
    }

    Response {
        id: req.id,
        data,
        code: ErrorCode::NoError,
    }
}

/// Pulls all blocks of `file_info` from `conn`, verifying every block's SHA-256
/// digest before atomically writing the file into `folder_root`.
///
/// Any interleaved peer [`Request`]s arriving while waiting for our [`Response`]
/// are served transparently from `folder_root`.
///
/// # Errors
/// Returns [`EngineError`] on peer error code, hash mismatch, or I/O failure.
pub async fn pull_file_blocks<S: AsyncRead + AsyncWrite + Unpin>(
    conn: &mut BepConnection<S>,
    folder_id: &str,
    folder_root: &Path,
    file_info: &FileInfo,
    next_request_id: &mut i32,
    requests_served: &mut usize,
) -> Result<(), EngineError> {
    let total_size = usize::try_from(file_info.size).unwrap_or(0);
    let mut assembled = Vec::with_capacity(total_size);

    for blk in &file_info.blocks {
        let req_id = *next_request_id;
        *next_request_id = next_request_id.wrapping_add(1).max(1);

        let req = Request {
            id: req_id,
            folder: folder_id.to_owned(),
            name: file_info.name.clone(),
            offset: blk.offset,
            size: blk.size,
            hash: blk.hash.clone(),
            from_temporary: false,
        };
        conn.send_message(&BepMessage::Request(req), MessageCompression::None)
            .await?;

        let data = loop {
            let incoming = tokio::time::timeout(Duration::from_secs(10), conn.recv_message())
                .await
                .map_err(|_| EngineError::Timeout)??;
            match incoming {
                BepMessage::Response(resp) if resp.id == req_id => {
                    if resp.code != ErrorCode::NoError {
                        return Err(EngineError::RemoteError(format!(
                            "block request failed for '{}': {:?}",
                            file_info.name, resp.code
                        )));
                    }
                    break resp.data;
                }
                BepMessage::Request(peer_req) => {
                    let resp = handle_block_request(folder_root, &peer_req);
                    *requests_served += 1;
                    conn.send_message(&BepMessage::Response(resp), MessageCompression::None)
                        .await?;
                }
                BepMessage::Ping | BepMessage::DownloadProgress(_) => {}
                BepMessage::Close(c) => {
                    return Err(EngineError::RemoteError(format!(
                        "peer closed connection: {}",
                        c.reason
                    )));
                }
                _ => {}
            }
        };

        let digest = Sha256::digest(&data);
        if !blk.hash.is_empty() && digest.as_slice() != blk.hash.as_slice() {
            return Err(EngineError::HashMismatch(file_info.name.clone()));
        }
        assembled.extend_from_slice(&data);
    }

    let _ = atomic_write_file(folder_root, &file_info.name, &assembled)?;
    Ok(())
}

/// Scans `folder_root` and tags each entry with a sequence number and version counter
/// belonging to `local_short_id`.
///
/// # Errors
/// Returns [`EngineError::Fs`] if scanning fails.
pub fn scan_with_versions(
    folder_root: &Path,
    marker_name: &str,
    ignores: &IgnoreMatcher,
    local_short_id: u64,
    start_seq: i64,
) -> Result<Vec<FileInfo>, EngineError> {
    let mut files = scan_folder(folder_root, marker_name, ignores)?;
    let mut seq = start_seq;
    for f in &mut files {
        seq = seq.saturating_add(1);
        f.sequence = seq;
        f.modified_by = local_short_id;
        f.version = increment_vector(&f.version, local_short_id);
        f.no_permissions = true;
    }
    Ok(files)
}

/// Performs a complete BEP handshake, index exchange, bidirectional pull/serve,
/// and SQLite index persistence for a single shared folder.
///
/// # Errors
/// Returns [`EngineError`] on network, protocol, hash, or filesystem errors.
#[allow(clippy::too_many_arguments)]
pub async fn sync_folder_with_peer<S: AsyncRead + AsyncWrite + Unpin>(
    conn: &mut BepConnection<S>,
    local_hello: &Hello,
    cluster_cfg: &ClusterConfig,
    folder_id: &str,
    folder_root: &Path,
    local_files: &[FileInfo],
    store: &mut MetadataStore,
    folder_type: FolderType,
    now_unix_s: i64,
) -> Result<SyncSummary, EngineError> {
    conn.send_hello(local_hello).await?;
    let _peer_hello = tokio::time::timeout(Duration::from_secs(10), conn.recv_hello())
        .await
        .map_err(|_| EngineError::Timeout)??;

    conn.send_message(
        &BepMessage::ClusterConfig(cluster_cfg.clone()),
        MessageCompression::None,
    )
    .await?;
    let _peer_cc = tokio::time::timeout(Duration::from_secs(10), conn.recv_message())
        .await
        .map_err(|_| EngineError::Timeout)??;

    // Advertise local index.
    conn.send_message(
        &BepMessage::Index(Index {
            folder: folder_id.to_owned(),
            files: local_files.to_vec(),
        }),
        MessageCompression::None,
    )
    .await?;

    let mut remote_files: Vec<FileInfo> = Vec::new();
    let mut requests_served = 0usize;

    // Wait for remote Index (serving any early Requests).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        let Ok(Ok(msg)) = tokio::time::timeout(remaining, conn.recv_message()).await else {
            break;
        };
        match msg {
            BepMessage::Index(idx) | BepMessage::IndexUpdate(idx) if idx.folder == folder_id => {
                remote_files.extend(idx.files);
                if !remote_files.is_empty() {
                    break;
                }
            }
            BepMessage::Request(req) => {
                let resp = handle_block_request(folder_root, &req);
                requests_served += 1;
                conn.send_message(&BepMessage::Response(resp), MessageCompression::None)
                    .await?;
            }
            BepMessage::Ping | BepMessage::DownloadProgress(_) => {}
            BepMessage::Close(_) => break,
            _ => {}
        }
    }

    let peer_id = conn.peer_id();
    store.upsert_batch(folder_id, peer_id, &remote_files, now_unix_s)?;

    let actions = plan_folder_sync(local_files, &remote_files, folder_type);
    let mut next_req_id = 1i32;
    let mut summary = SyncSummary {
        requests_served,
        ..SyncSummary::default()
    };

    for action in actions {
        match action {
            SyncAction::CreateDir { name, .. } => {
                let dir_path = safe_join(folder_root, &name)?;
                std::fs::create_dir_all(dir_path)?;
                summary.dirs_created += 1;
            }
            SyncAction::PullFile { remote, .. } | SyncAction::ResolveConflict { remote, .. } => {
                if remote.file_type == FileInfoType::File {
                    pull_file_blocks(
                        conn,
                        folder_id,
                        folder_root,
                        &remote,
                        &mut next_req_id,
                        &mut summary.requests_served,
                    )
                    .await?;
                    summary.files_pulled += 1;
                }
            }
            SyncAction::DeleteFile { name, .. } => {
                if let Ok(p) = safe_join(folder_root, &name)
                    && p.is_file()
                {
                    let _ = std::fs::remove_file(p);
                }
            }
            SyncAction::KeepLocal { .. } => {}
        }
    }

    Ok(summary)
}
