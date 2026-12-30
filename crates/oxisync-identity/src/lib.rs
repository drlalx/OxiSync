//! X.509 certificate handling, 56-character Syncthing device IDs, and QR encoding.

#![forbid(unsafe_code)]

/// Canonical crate identifier for diagnostics and bootstrap smoke tests.
pub const CRATE_NAME: &str = "oxisync-identity";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "oxisync-identity");
    }
}
