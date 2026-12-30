//! TLS 1.3 peer-pinned transport over TCP and QUIC, relay v1 client, STUN, UPnP-IGD, NAT-PMP, and PCP.

#![forbid(unsafe_code)]

/// Canonical crate identifier for diagnostics and bootstrap smoke tests.
pub const CRATE_NAME: &str = "oxisync-net";

#[cfg(test)]
mod tests {
    use super::CRATE_NAME;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "oxisync-net");
    }
}
