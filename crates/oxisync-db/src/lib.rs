//! SQLite metadata index (Syncthing v2.0 compatible) and read-only LevelDB-to-SQLite migrator.

#![forbid(unsafe_code)]

/// Canonical crate identifier for diagnostics and bootstrap smoke tests.
pub const CRATE_NAME: &str = "oxisync-db";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "oxisync-db");
    }
}
