//! Sans-I/O folder synchronization planner respecting Syncthing folder modes.

use std::collections::BTreeMap;

use oxisync_config::FolderType;
use oxisync_proto::{FileInfo, FileInfoType};

use crate::version::{Winner, select_global_winner};

/// Single planned synchronization action for a folder-relative path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncAction {
    /// Download file blocks from the remote peer and replace atomically.
    PullFile {
        /// Folder-relative path.
        name: String,
        /// Winning remote file metadata.
        remote: FileInfo,
    },
    /// Create a local directory.
    CreateDir {
        /// Folder-relative path.
        name: String,
        /// Remote directory metadata.
        remote: FileInfo,
    },
    /// Delete a local file/directory (or archive to `.stversions`).
    DeleteFile {
        /// Folder-relative path.
        name: String,
        /// Remote tombstone metadata.
        remote: FileInfo,
    },
    /// Concurrent edit detected: preserve losing copy as `.sync-conflict-*` and pull winner.
    ResolveConflict {
        /// Folder-relative path.
        name: String,
        /// Winning remote metadata.
        remote: FileInfo,
    },
    /// Retain local entry without pulling remote changes.
    KeepLocal {
        /// Folder-relative path.
        name: String,
    },
}

/// Computes the deterministic list of actions needed to converge the local
/// folder state toward `remote` according to `folder_type`.
#[must_use]
pub fn plan_folder_sync(
    local: &[FileInfo],
    remote: &[FileInfo],
    folder_type: FolderType,
) -> Vec<SyncAction> {
    if matches!(folder_type, FolderType::SendOnly) {
        return local
            .iter()
            .map(|f| SyncAction::KeepLocal {
                name: f.name.clone(),
            })
            .collect();
    }

    let local_map: BTreeMap<&str, &FileInfo> = local.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut actions = Vec::new();

    for rem in remote {
        if rem.invalid {
            continue;
        }
        match local_map.get(rem.name.as_str()) {
            None => {
                if !rem.deleted {
                    actions.push(action_for_remote(rem));
                }
            }
            Some(loc) => match select_global_winner(loc, rem) {
                Winner::Equal | Winner::Left => {
                    actions.push(SyncAction::KeepLocal {
                        name: loc.name.clone(),
                    });
                }
                Winner::Right => {
                    actions.push(action_for_remote(rem));
                }
                Winner::LeftConflict => {
                    if !loc.deleted && !rem.deleted {
                        actions.push(SyncAction::KeepLocal {
                            name: loc.name.clone(),
                        });
                    }
                }
                Winner::RightConflict => {
                    if rem.deleted {
                        actions.push(SyncAction::DeleteFile {
                            name: rem.name.clone(),
                            remote: rem.clone(),
                        });
                    } else if loc.deleted {
                        actions.push(action_for_remote(rem));
                    } else {
                        actions.push(SyncAction::ResolveConflict {
                            name: rem.name.clone(),
                            remote: rem.clone(),
                        });
                    }
                }
            },
        }
    }

    actions
}

fn action_for_remote(rem: &FileInfo) -> SyncAction {
    if rem.deleted {
        SyncAction::DeleteFile {
            name: rem.name.clone(),
            remote: rem.clone(),
        }
    } else if rem.file_type == FileInfoType::Directory {
        SyncAction::CreateDir {
            name: rem.name.clone(),
            remote: rem.clone(),
        }
    } else {
        SyncAction::PullFile {
            name: rem.name.clone(),
            remote: rem.clone(),
        }
    }
}
