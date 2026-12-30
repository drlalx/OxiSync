//! Size-based rotating log file sink.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::LogError;

/// Configuration for size-based log file rotation.
#[derive(Debug, Clone)]
pub struct FileRotationConfig {
    /// Active log file path.
    pub path: PathBuf,
    /// Maximum size in bytes before rotating.
    pub max_size_bytes: u64,
    /// Maximum number of rotated backup files to keep (e.g. `3` keeps `.1`, `.2`, `.3`).
    pub max_files: usize,
}

/// Rotating file writer (intended to be wrapped in a `Mutex` by [`crate::OxiLogger`]).
#[derive(Debug)]
pub struct RotatingFileSink {
    config: FileRotationConfig,
    writer: BufWriter<File>,
    current_size: u64,
}

impl RotatingFileSink {
    /// Opens or creates the rotating log file.
    ///
    /// # Errors
    /// Returns [`LogError::InvalidConfig`] or [`LogError::Io`].
    pub fn new(config: FileRotationConfig) -> Result<Self, LogError> {
        if config.max_size_bytes == 0 {
            return Err(LogError::InvalidConfig(
                "max_size_bytes must be greater than zero".to_owned(),
            ));
        }
        if let Some(parent) = config.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let file = open_append(&config.path)?;
        let current_size = file.metadata()?.len();

        Ok(Self {
            config,
            writer: BufWriter::new(file),
            current_size,
        })
    }

    /// Appends `line` (adding a trailing newline if absent) and rotates if needed.
    ///
    /// # Errors
    /// Returns [`LogError::Io`] on write or rename failure.
    pub fn write_line(&mut self, line: &str) -> Result<(), LogError> {
        let needs_newline = !line.ends_with('\n');
        let added_bytes = u64::try_from(line.len()).unwrap_or(u64::MAX) + u64::from(needs_newline);

        if self.current_size > 0
            && self.current_size.saturating_add(added_bytes) > self.config.max_size_bytes
        {
            self.rotate()?;
        }

        self.writer.write_all(line.as_bytes())?;
        if needs_newline {
            self.writer.write_all(b"\n")?;
        }
        self.writer.flush()?;
        self.current_size = self.current_size.saturating_add(added_bytes);
        Ok(())
    }

    /// Flushes buffered log bytes to disk.
    ///
    /// # Errors
    /// Returns [`LogError::Io`] on flush failure.
    pub fn flush(&mut self) -> Result<(), LogError> {
        self.writer.flush()?;
        Ok(())
    }

    fn rotate(&mut self) -> Result<(), LogError> {
        self.writer.flush()?;

        if self.config.max_files == 0 {
            let truncated = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&self.config.path)?;
            self.writer = BufWriter::new(truncated);
            self.current_size = 0;
            return Ok(());
        }

        // Remove oldest backup if it exists, then shift `.i` -> `.{i+1}`.
        let oldest = rotated_path(&self.config.path, self.config.max_files);
        if oldest.exists() {
            fs::remove_file(&oldest)?;
        }

        for idx in (1..self.config.max_files).rev() {
            let src = rotated_path(&self.config.path, idx);
            let dst = rotated_path(&self.config.path, idx + 1);
            if src.exists() {
                fs::rename(&src, &dst)?;
            }
        }

        if self.config.path.exists() {
            let first_backup = rotated_path(&self.config.path, 1);
            fs::rename(&self.config.path, &first_backup)?;
        }

        let fresh = open_append(&self.config.path)?;
        self.writer = BufWriter::new(fresh);
        self.current_size = 0;
        Ok(())
    }
}

fn open_append(path: &Path) -> Result<File, LogError> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    Ok(file)
}

fn rotated_path(base: &Path, index: usize) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(format!(".{index}"));
    PathBuf::from(os)
}
