//! Syncthing conflict naming, discovery, and resolution helpers
//! (used by SyncTrayzor-style Conflict Resolver UI and engine).

use std::path::Path;

use crate::FsError;
use crate::atomic::safe_join;
use crate::scanner::VERSIONS_DIR;

/// Marker segment embedded in Syncthing conflict filenames.
pub const CONFLICT_MARKER: &str = ".sync-conflict-";

/// Strategy for resolving a detected `.sync-conflict-` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictResolution {
    /// Keep the original file and delete the conflict copy.
    KeepOriginal,
    /// Replace the original file with the conflict copy.
    KeepConflict,
    /// Leave both files untouched.
    KeepBoth,
}

/// Builds a canonical Syncthing conflict filename:
/// `<stem>.sync-conflict-<YYYYMMDD-HHMMSS>-<SHORTID>.<ext>`.
#[must_use]
pub fn conflict_name(rel_path: &str, timestamp_compact: &str, short_device_id: &str) -> String {
    let (dir_prefix, file_name) = match rel_path.rsplit_once('/') {
        Some((dir, name)) => (format!("{dir}/"), name),
        None => (String::new(), rel_path),
    };
    let short = short_device_id.chars().take(7).collect::<String>();
    match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => {
            format!("{dir_prefix}{stem}{CONFLICT_MARKER}{timestamp_compact}-{short}.{ext}")
        }
        _ => format!("{dir_prefix}{file_name}{CONFLICT_MARKER}{timestamp_compact}-{short}"),
    }
}

/// Returns `true` if `path` is a Syncthing conflict copy.
#[must_use]
pub fn is_conflict_file(path: &str) -> bool {
    path.contains(CONFLICT_MARKER)
}

/// Derives the original relative path corresponding to a conflict copy path.
#[must_use]
pub fn original_path_for_conflict(conflict_rel: &str) -> Option<String> {
    let (before, after) = conflict_rel.split_once(CONFLICT_MARKER)?;
    // Skip `<YYYYMMDD-HHMMSS>-<SHORTID>` (15 + 1 + 7 = 23 chars minimum).
    let suffix = after.get(23..)?;
    if suffix.is_empty() || suffix.starts_with('.') {
        Some(format!("{before}{suffix}"))
    } else {
        None
    }
}

/// Recursively lists all `.sync-conflict-` files inside `root` (skipping `.stversions`).
///
/// # Errors
/// Returns [`FsError::Io`] on directory read failure.
pub fn find_conflicts(root: &Path) -> Result<Vec<String>, FsError> {
    let mut out = Vec::new();
    scan_conflicts(root, root, &mut out)?;
    out.sort();
    Ok(out)
}

fn scan_conflicts(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), FsError> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        if dir == root && name.to_str() == Some(VERSIONS_DIR) {
            continue;
        }
        if path.is_dir() {
            scan_conflicts(root, &path, out)?;
        } else if let Ok(rel) = path.strip_prefix(root) {
            let rel_str = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if is_conflict_file(&rel_str) {
                out.push(rel_str);
            }
        }
    }
    Ok(())
}

/// Applies a [`ConflictResolution`] to `conflict_rel` inside `root`.
///
/// # Errors
/// Returns [`FsError`] if paths are invalid or filesystem operations fail.
pub fn resolve_conflict(
    root: &Path,
    conflict_rel: &str,
    resolution: ConflictResolution,
) -> Result<(), FsError> {
    let conflict_path = safe_join(root, conflict_rel)?;
    match resolution {
        ConflictResolution::KeepBoth => Ok(()),
        ConflictResolution::KeepOriginal => {
            std::fs::remove_file(conflict_path)?;
            Ok(())
        }
        ConflictResolution::KeepConflict => {
            let orig_rel = original_path_for_conflict(conflict_rel)
                .ok_or_else(|| FsError::InvalidPath(conflict_rel.to_owned()))?;
            let orig_path = safe_join(root, &orig_rel)?;
            std::fs::rename(conflict_path, orig_path)?;
            Ok(())
        }
    }
}
