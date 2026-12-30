//! Syncthing-compatible `config.xml` (v1/v2) and `.stignore` pattern parser.

#![forbid(unsafe_code)]

mod ignore;
mod xml;

use std::fmt;
use std::io;

use oxisync_identity::IdentityError;

pub use ignore::{IgnoreMatch, IgnoreMatcher, MAX_INCLUDE_DEPTH};
pub use xml::{
    Compression, Config, DeviceConfig, FolderConfig, FolderDeviceConfig, FolderType, GuiConfig,
    OptionsConfig, VersioningConfig,
};

/// Errors returned while parsing or writing `config.xml` and `.stignore`.
#[derive(Debug)]
pub enum ConfigError {
    /// XML parsing or serialization error.
    Xml(String),
    /// Invalid Device ID inside `config.xml`.
    InvalidDeviceId(IdentityError),
    /// Malformed `.stignore` rule or invalid `#include` directive.
    IgnorePattern(String),
    /// Underlying I/O error.
    Io(io::Error),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Xml(msg) => write!(f, "XML config error: {msg}"),
            Self::InvalidDeviceId(err) => write!(f, "invalid device ID in config: {err}"),
            Self::IgnorePattern(msg) => write!(f, "invalid .stignore pattern: {msg}"),
            Self::Io(err) => write!(f, "config I/O error: {err}"),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidDeviceId(err) => Some(err),
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<IdentityError> for ConfigError {
    fn from(err: IdentityError) -> Self {
        Self::InvalidDeviceId(err)
    }
}

impl From<io::Error> for ConfigError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}
