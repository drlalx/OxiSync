//! Desktop tray wrapper with embedded OS WebView and SyncTrayzor-compatible features.

#![forbid(unsafe_code)]

/// Canonical crate identifier for diagnostics and bootstrap smoke tests.
pub const CRATE_NAME: &str = "oxisync-tray";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "oxisync-tray");
    }
}
