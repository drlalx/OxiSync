//! Safe path resolution, `.syncthing.<name>.tmp` naming, and atomic file replacement.

use std::io::Write;
use std::path::{Component, Path, PathBuf};

use crate::FsError;

/// Prefix used by Syncthing for in-progress temporary files.
pub const TEMP_PREFIX: &str = ".syncthing.";
/// Suffix used by Syncthing for in-progress temporary files.
pub const TEMP_SUFFIX: &str = ".tmp";

/// Normalizes and safely joins a folder-relative path onto `root`, rejecting
/// absolute paths, parent traversal (`..`), drive prefixes, NUL bytes, and backslashes.
///
/// # Errors
/// Returns [`FsError::InvalidPath`] if `rel_path` escapes `root`.
pub fn safe_join(root: &Path, rel_path: &str) -> Result<PathBuf, FsError> {
    if rel_path.is_empty()
        || rel_path.starts_with('/')
        || rel_path.contains('\\')
        || rel_path.contains('\0')
        || rel_path.contains(':')
    {
        return Err(FsError::InvalidPath(rel_path.to_owned()));
    }
    let mut joined = root.to_path_buf();
    let mut count = 0usize;
    for seg in rel_path.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(FsError::InvalidPath(rel_path.to_owned()));
        }
        let mut comps = Path::new(seg).components();
        match (comps.next(), comps.next()) {
            (Some(Component::Normal(c)), None) => joined.push(c),
            _ => return Err(FsError::InvalidPath(rel_path.to_owned())),
        }
        count += 1;
    }
    if count == 0 {
        return Err(FsError::InvalidPath(rel_path.to_owned()));
    }
    Ok(joined)
}

/// Returns the Syncthing temporary file name for a leaf filename.
#[must_use]
pub fn temp_name_for(file_name: &str) -> String {
    format!("{TEMP_PREFIX}{file_name}{TEMP_SUFFIX}")
}

/// Returns `true` if `file_name` matches Syncthing's temporary file naming convention.
#[must_use]
pub fn is_temp_file(file_name: &str) -> bool {
    file_name.starts_with(TEMP_PREFIX) && file_name.ends_with(TEMP_SUFFIX)
}

/// Atomically writes `data` to `root/<rel_path>` via a sibling temporary file,
/// `sync_all()`, and `rename()`.
///
/// # Errors
/// Returns [`FsError`] on traversal attempt or filesystem failure.
pub fn atomic_write_file(root: &Path, rel_path: &str, data: &[u8]) -> Result<PathBuf, FsError> {
    let dest = safe_join(root, rel_path)?;
    let parent = dest
        .parent()
        .ok_or_else(|| FsError::InvalidPath(rel_path.to_owned()))?;
    std::fs::create_dir_all(parent)?;

    let leaf = dest
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| FsError::InvalidPath(rel_path.to_owned()))?;
    let tmp_path = parent.join(temp_name_for(leaf));

    {
        let mut file = std::fs::File::create(&tmp_path)?;
        file.write_all(data)?;
        file.sync_all()?;
    }

    if let Err(err) = std::fs::rename(&tmp_path, &dest) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(FsError::Io(err));
    }
    Ok(dest)
}
