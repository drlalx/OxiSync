//! Structured logging backend with live ring buffer, module filters, and memory/perf telemetry.

#![forbid(unsafe_code)]

/// Canonical crate identifier for diagnostics and bootstrap smoke tests.
pub const CRATE_NAME: &str = "oxisync-log";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "oxisync-log");
    }
}
