//! Folder marker validation (`.stfolder`) and recursive SHA-256 folder scanner.

use std::path::Path;
use std::time::UNIX_EPOCH;

use oxisync_config::IgnoreMatcher;
use oxisync_proto::{FileInfo, FileInfoType};

use crate::FsError;
use crate::atomic::is_temp_file;
use crate::blocks::hash_file_blocks;

/// Standard Syncthing versions archive directory.
pub const VERSIONS_DIR: &str = ".stversions";
/// Standard Syncthing ignore rules filename.
pub const IGNORE_FILE: &str = ".stignore";

/// Verifies that the folder marker (typically `.stfolder`) exists inside `root`.
///
/// # Errors
/// Returns [`FsError::MissingMarker`] if the marker does not exist.
pub fn ensure_marker(root: &Path, marker_name: &str) -> Result<(), FsError> {
    let marker = root.join(marker_name);
    if !marker.exists() {
        return Err(FsError::MissingMarker(marker_name.to_owned()));
    }
    Ok(())
}

/// Scans `root` recursively into normalized [`FileInfo`] entries, enforcing the
/// folder marker check and skipping `.stfolder`, `.stversions`, `.stignore`,
/// temporary `.syncthing.*.tmp` files, and `ignores` matches.
///
/// # Errors
/// Returns [`FsError`] if the marker is missing or directory traversal fails.
pub fn scan_folder(
    root: &Path,
    marker_name: &str,
    ignores: &IgnoreMatcher,
) -> Result<Vec<FileInfo>, FsError> {
    ensure_marker(root, marker_name)?;
    let mut out = Vec::new();
    walk_dir(root, root, marker_name, ignores, &mut out)?;
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

fn walk_dir(
    root: &Path,
    dir: &Path,
    marker_name: &str,
    ignores: &IgnoreMatcher,
    out: &mut Vec<FileInfo>,
) -> Result<(), FsError> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);

    for entry in entries {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if dir == root && (name == marker_name || name == VERSIONS_DIR || name == IGNORE_FILE) {
            continue;
        }
        if is_temp_file(name) {
            continue;
        }

        let path = entry.path();
        let rel = relative_slash_path(root, &path)?;
        if ignores.matches(&rel).ignored {
            continue;
        }

        let meta = std::fs::symlink_metadata(&path)?;
        let (modified_s, modified_ns) = mtime_parts(&meta);
        let permissions = file_permissions(&meta);

        if meta.file_type().is_symlink() {
            let target = std::fs::read_link(&path)?;
            out.push(FileInfo {
                name: rel,
                file_type: FileInfoType::Symlink,
                permissions,
                modified_s,
                modified_ns,
                symlink_target: target.to_string_lossy().into_owned(),
                ..FileInfo::default()
            });
        } else if meta.is_dir() {
            out.push(FileInfo {
                name: rel,
                file_type: FileInfoType::Directory,
                permissions,
                modified_s,
                modified_ns,
                ..FileInfo::default()
            });
            walk_dir(root, &path, marker_name, ignores, out)?;
        } else if meta.is_file() {
            let size = i64::try_from(meta.len()).unwrap_or(i64::MAX);
            let (block_size, blocks) = hash_file_blocks(&path)?;
            out.push(FileInfo {
                name: rel,
                file_type: FileInfoType::File,
                size,
                permissions,
                modified_s,
                modified_ns,
                block_size,
                blocks,
                ..FileInfo::default()
            });
        }
    }
    Ok(())
}

fn relative_slash_path(root: &Path, path: &Path) -> Result<String, FsError> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| FsError::InvalidPath(path.to_string_lossy().into_owned()))?;
    let mut parts = Vec::new();
    for comp in rel.components() {
        parts.push(comp.as_os_str().to_string_lossy().into_owned());
    }
    Ok(parts.join("/"))
}

fn mtime_parts(meta: &std::fs::Metadata) -> (i64, i32) {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or((0, 0), |d| {
            (
                i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
                i32::try_from(d.subsec_nanos()).unwrap_or(0),
            )
        })
}

#[cfg(unix)]
fn file_permissions(meta: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn file_permissions(meta: &std::fs::Metadata) -> u32 {
    if meta.permissions().readonly() {
        0o444
    } else {
        0o644
    }
}
