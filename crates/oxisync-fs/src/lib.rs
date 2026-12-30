//! Filesystem abstraction, .stfolder markers, SHA-256 block scanner, watcher, versioning, conflicts, and Android SAF adapter.

#![forbid(unsafe_code)]

/// Canonical crate identifier for diagnostics and bootstrap smoke tests.
pub const CRATE_NAME: &str = "oxisync-fs";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "oxisync-fs");
    }
}
