//! Syncthing `.stversions` archiving strategies (`Trashcan`, `Simple`, `Staggered`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::FsError;
use crate::atomic::safe_join;
use crate::scanner::VERSIONS_DIR;

/// Supported `.stversions` retention strategies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersioningPolicy {
    /// Keep deleted/replaced files indefinitely (or delete older than `cleanout_days`).
    Trashcan {
        /// Days before deletion (`0` = keep forever).
        cleanout_days: u32,
    },
    /// Keep at most `keep` timestamped versions per file.
    Simple {
        /// Maximum retained versions per original path.
        keep: usize,
    },
    /// Staggered retention up to `max_age_s` seconds.
    Staggered {
        /// Maximum version age in seconds (`0` = keep forever).
        max_age_s: u64,
    },
}

/// Formats a Syncthing versioned filename (`stem~YYYYMMDD-HHMMSS.ext`).
#[must_use]
pub fn versioned_file_name(file_name: &str, timestamp_compact: &str) -> String {
    match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem}~{timestamp_compact}.{ext}"),
        _ => format!("{file_name}~{timestamp_compact}"),
    }
}

/// Extracts the base original name from a versioned filename (`foo~20261230-120000.txt` -> `foo.txt`).
#[must_use]
pub fn strip_version_tag(file_name: &str) -> Option<String> {
    let (prefix, rest) = file_name.rsplit_once('~')?;
    if rest.len() >= 15 {
        let after_ts = rest.get(15..)?;
        if after_ts.is_empty() {
            return Some(prefix.to_owned());
        }
        if after_ts.starts_with('.') {
            return Some(format!("{prefix}{after_ts}"));
        }
    }
    None
}

/// Archives `root/<rel_path>` into `root/.stversions/` using the given timestamp (`YYYYMMDD-HHMMSS`).
///
/// # Errors
/// Returns [`FsError`] on invalid path or I/O error.
pub fn archive_file(
    root: &Path,
    rel_path: &str,
    timestamp_compact: &str,
) -> Result<PathBuf, FsError> {
    let src = safe_join(root, rel_path)?;
    let versions_root = root.join(VERSIONS_DIR);
    let dest_base = safe_join(&versions_root, rel_path)?;
    let parent = dest_base
        .parent()
        .ok_or_else(|| FsError::InvalidPath(rel_path.to_owned()))?;
    std::fs::create_dir_all(parent)?;

    let leaf = dest_base
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| FsError::InvalidPath(rel_path.to_owned()))?;
    let archived_path = parent.join(versioned_file_name(leaf, timestamp_compact));
    std::fs::rename(&src, &archived_path)?;
    Ok(archived_path)
}

/// Applies retention cleanup inside `root/.stversions/` and returns the count of removed files.
///
/// # Errors
/// Returns [`FsError::Io`] on filesystem failure.
pub fn cleanup_versions(
    root: &Path,
    policy: VersioningPolicy,
    now_unix_s: u64,
) -> Result<usize, FsError> {
    let versions_root = root.join(VERSIONS_DIR);
    if !versions_root.exists() {
        return Ok(0);
    }

    let mut files = Vec::new();
    collect_files(&versions_root, &mut files)?;
    let mut removed = 0usize;

    match policy {
        VersioningPolicy::Trashcan { cleanout_days } if cleanout_days > 0 => {
            let max_age = u64::from(cleanout_days).saturating_mul(86_400);
            for path in files {
                let age = file_age_s(&path, now_unix_s);
                if age > max_age {
                    std::fs::remove_file(&path)?;
                    removed += 1;
                }
            }
        }
        VersioningPolicy::Trashcan { .. } => {}
        VersioningPolicy::Simple { keep } => {
            let mut grouped: BTreeMap<(PathBuf, String), Vec<PathBuf>> = BTreeMap::new();
            for path in files {
                let Some(parent) = path.parent() else {
                    continue;
                };
                let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                let key_name = strip_version_tag(name).unwrap_or_else(|| name.to_owned());
                grouped
                    .entry((parent.to_path_buf(), key_name))
                    .or_default()
                    .push(path);
            }
            for mut group in grouped.into_values() {
                group.sort();
                let excess = group.len().saturating_sub(keep);
                for old in group.into_iter().take(excess) {
                    std::fs::remove_file(&old)?;
                    removed += 1;
                }
            }
        }
        VersioningPolicy::Staggered { max_age_s } if max_age_s > 0 => {
            for path in files {
                if file_age_s(&path, now_unix_s) > max_age_s {
                    std::fs::remove_file(&path)?;
                    removed += 1;
                }
            }
        }
        VersioningPolicy::Staggered { .. } => {}
    }

    Ok(removed)
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), FsError> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, out)?;
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn file_age_s(path: &Path, now_unix_s: u64) -> u64 {
    let mtime = std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or_else(
            || {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs())
            },
            |d| d.as_secs(),
        );
    now_unix_s.saturating_sub(mtime)
}
