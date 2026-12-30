//! Cross-platform filesystem watcher wrapping `notify` with `.stignore` filtering.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use oxisync_config::IgnoreMatcher;

use crate::FsError;

/// Recursive folder change watcher filtering events through [`IgnoreMatcher`].
pub struct FolderWatcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<notify::Result<Event>>,
    root: PathBuf,
    ignores: IgnoreMatcher,
}

impl FolderWatcher {
    /// Starts watching `root` recursively.
    ///
    /// # Errors
    /// Returns [`FsError::Watch`] if the OS watcher cannot be initialized.
    pub fn start(root: impl AsRef<Path>, ignores: IgnoreMatcher) -> Result<Self, FsError> {
        let root = root.as_ref().to_path_buf();
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |res| {
            let _ = tx.send(res);
        })
        .map_err(|e| FsError::Watch(e.to_string()))?;
        watcher
            .watch(&root, RecursiveMode::Recursive)
            .map_err(|e| FsError::Watch(e.to_string()))?;
        Ok(Self {
            _watcher: watcher,
            rx,
            root,
            ignores,
        })
    }

    /// Waits up to `timeout` for the next non-ignored relative path change event.
    #[must_use]
    pub fn recv_changed_path(&self, timeout: Duration) -> Option<String> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let event = self.rx.recv_timeout(remaining).ok()?.ok()?;
            for path in event.paths {
                let Ok(rel) = path.strip_prefix(&self.root) else {
                    continue;
                };
                let rel_str = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                if rel_str.is_empty() || self.ignores.matches(&rel_str).ignored {
                    continue;
                }
                return Some(rel_str);
            }
        }
    }
}
