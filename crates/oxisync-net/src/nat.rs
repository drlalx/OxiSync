//! Sans-I/O NAT traversal codecs (NAT-PMP, PCP, STUN Binding) and
//! multi-connection BEP v2 role descriptor.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use crate::NetError;

/// STUN RFC 5389 magic cookie (`0x2112A442`).
pub const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;

/// Connection role for Syncthing v2.0 multi-connection BEP channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionRole {
    /// Primary channel carrying index metadata (`ClusterConfig.secondary = false`).
    PrimaryMetadata,
    /// Secondary parallel channel carrying block data (`ClusterConfig.secondary = true`).
    SecondaryData,
}

impl ConnectionRole {
    /// Returns the matching BEP v2 `ClusterConfig.secondary` wire flag.
    #[must_use]
    pub const fn is_secondary(self) -> bool {
        matches!(self, Self::SecondaryData)
    }
}

/// Encodes a NAT-PMP external address request (RFC 6886, 2 bytes).
#[must_use]
pub const fn encode_natpmp_external_ip_request() -> [u8; 2] {
    [0, 0]
}

/// Encodes a NAT-PMP UDP/TCP port mapping request (RFC 6886, 12 bytes).
#[must_use]
pub fn encode_natpmp_map_request(
    is_tcp: bool,
    internal_port: u16,
    external_port: u16,
    lifetime_s: u32,
) -> [u8; 12] {
    let mut buf = [0u8; 12];
    buf[0] = 0; // version 0
    buf[1] = if is_tcp { 2 } else { 1 };
    let ip_b = internal_port.to_be_bytes();
    let ep_b = external_port.to_be_bytes();
    let lt_b = lifetime_s.to_be_bytes();
    buf[4] = ip_b[0];
    buf[5] = ip_b[1];
    buf[6] = ep_b[0];
    buf[7] = ep_b[1];
    buf[8] = lt_b[0];
    buf[9] = lt_b[1];
    buf[10] = lt_b[2];
    buf[11] = lt_b[3];
    buf
}

/// Decodes a NAT-PMP external IPv4 response (12 bytes).
///
/// # Errors
/// Returns [`NetError::InvalidRelayFrame`] if truncated or result code != 0.
pub fn decode_natpmp_external_ip_response(buf: &[u8]) -> Result<Ipv4Addr, NetError> {
    if buf.len() < 12 || buf.first().copied() != Some(0) || buf.get(1).copied() != Some(128) {
        return Err(NetError::InvalidRelayFrame("invalid NAT-PMP response"));
    }
    let code = u16::from_be_bytes([
        buf.get(2).copied().unwrap_or(0),
        buf.get(3).copied().unwrap_or(0),
    ]);
    if code != 0 {
        return Err(NetError::InvalidRelayFrame("NAT-PMP returned error code"));
    }
    Ok(Ipv4Addr::new(
        buf.get(8).copied().unwrap_or(0),
        buf.get(9).copied().unwrap_or(0),
        buf.get(10).copied().unwrap_or(0),
        buf.get(11).copied().unwrap_or(0),
    ))
}

/// Encodes a minimal RFC 6887 PCP MAP request header + payload (60 bytes).
#[must_use]
pub fn encode_pcp_map_request(
    client_ip: Ipv6Addr,
    nonce: [u8; 12],
    protocol: u8,
    internal_port: u16,
    suggested_external_port: u16,
    lifetime_s: u32,
) -> [u8; 60] {
    let mut buf = [0u8; 60];
    buf[0] = 2; // PCP version 2
    buf[1] = 1; // opcode MAP
    let lt = lifetime_s.to_be_bytes();
    buf[4] = lt[0];
    buf[5] = lt[1];
    buf[6] = lt[2];
    buf[7] = lt[3];
    if let Some(dst) = buf.get_mut(8..24) {
        dst.copy_from_slice(&client_ip.octets());
    }
    if let Some(dst) = buf.get_mut(24..36) {
        dst.copy_from_slice(&nonce);
    }
    buf[36] = protocol;
    let ip = internal_port.to_be_bytes();
    let ep = suggested_external_port.to_be_bytes();
    buf[40] = ip[0];
    buf[41] = ip[1];
    buf[42] = ep[0];
    buf[43] = ep[1];
    buf
}

/// Encodes an RFC 5389 STUN Binding Request (20 bytes).
#[must_use]
pub fn encode_stun_binding_request(tx_id: [u8; 12]) -> [u8; 20] {
    let mut buf = [0u8; 20];
    buf[0] = 0x00;
    buf[1] = 0x01; // Binding Request
    let cookie = STUN_MAGIC_COOKIE.to_be_bytes();
    buf[4] = cookie[0];
    buf[5] = cookie[1];
    buf[6] = cookie[2];
    buf[7] = cookie[3];
    if let Some(dst) = buf.get_mut(8..20) {
        dst.copy_from_slice(&tx_id);
    }
    buf
}

/// Extracts an IPv4 `XOR-MAPPED-ADDRESS` (`0x0020`) from a STUN Binding Success response.
///
/// # Errors
/// Returns [`NetError::InvalidRelayFrame`] if the STUN header or attribute is invalid.
pub fn decode_stun_xor_mapped_ipv4(buf: &[u8]) -> Result<(IpAddr, u16), NetError> {
    if buf.len() < 20 || buf.first().copied() != Some(0x01) || buf.get(1).copied() != Some(0x01) {
        return Err(NetError::InvalidRelayFrame("invalid STUN binding response"));
    }
    let cookie = u32::from_be_bytes([
        buf.get(4).copied().unwrap_or(0),
        buf.get(5).copied().unwrap_or(0),
        buf.get(6).copied().unwrap_or(0),
        buf.get(7).copied().unwrap_or(0),
    ]);
    if cookie != STUN_MAGIC_COOKIE {
        return Err(NetError::InvalidRelayFrame("invalid STUN magic cookie"));
    }
    let cookie_b = STUN_MAGIC_COOKIE.to_be_bytes();
    let mut rest = buf.get(20..).unwrap_or(&[]);
    while rest.len() >= 4 {
        let attr_type = u16::from_be_bytes([
            rest.first().copied().unwrap_or(0),
            rest.get(1).copied().unwrap_or(0),
        ]);
        let attr_len = usize::from(u16::from_be_bytes([
            rest.get(2).copied().unwrap_or(0),
            rest.get(3).copied().unwrap_or(0),
        ]));
        let pad = (4 - (attr_len % 4)) % 4;
        let Some(after_hdr) = rest.get(4..) else {
            break;
        };
        let Some((val, tail)) = after_hdr.split_at_checked(attr_len) else {
            break;
        };
        rest = tail.get(pad..).unwrap_or(&[]);
        if attr_type == 0x0020 && val.len() == 8 && val.get(1).copied() == Some(0x01) {
            let xport = u16::from_be_bytes([
                val.get(2).copied().unwrap_or(0),
                val.get(3).copied().unwrap_or(0),
            ]);
            let port = xport ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
            let ip = Ipv4Addr::new(
                val.get(4).copied().unwrap_or(0) ^ cookie_b[0],
                val.get(5).copied().unwrap_or(0) ^ cookie_b[1],
                val.get(6).copied().unwrap_or(0) ^ cookie_b[2],
                val.get(7).copied().unwrap_or(0) ^ cookie_b[3],
            );
            return Ok((IpAddr::V4(ip), port));
        }
    }
    Err(NetError::InvalidRelayFrame(
        "XOR-MAPPED-ADDRESS not found in STUN response",
    ))
}
