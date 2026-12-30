//! Syncthing Local Discovery v4 UDP codec, TTL cache, and async UDP helpers.

use std::collections::BTreeMap;
use std::net::SocketAddr;

use oxisync_identity::DeviceId;
use oxisync_proto::wire::{Reader, Writer};
use tokio::net::UdpSocket;

use crate::DiscoveryError;

/// Magic 32-bit big-endian prefix for Syncthing Local Discovery v4 datagrams.
pub const LOCAL_DISCOVERY_MAGIC: u32 = 0x2EA7_D90B;

/// Default UDP port for IPv4 broadcast local discovery.
pub const LOCAL_DISCOVERY_PORT: u16 = 21027;

/// Default IPv6 multicast group for local discovery.
pub const LOCAL_DISCOVERY_MULTICAST_V6: &str = "ff12::8384";

/// Maximum UDP announce packet size accepted.
pub const MAX_ANNOUNCE_SIZE: usize = 4096;

/// Local Discovery v4 `Announce` message (`local.proto`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announce {
    /// Sender 256-bit Device ID (`field 1`).
    pub id: DeviceId,
    /// Reachable peer URIs, e.g. `tcp://0.0.0.0:22000` (`field 2`).
    pub addresses: Vec<String>,
    /// Random instance identifier changed on restart (`field 3`).
    pub instance_id: i64,
}

/// Encodes an [`Announce`] packet (`4-byte BE magic + protobuf`).
#[must_use]
pub fn encode_announce(announce: &Announce) -> Vec<u8> {
    let mut w = Writer::new();
    w.write_bytes(1, announce.id.as_bytes());
    for addr in &announce.addresses {
        w.write_string(2, addr);
    }
    w.write_i64(3, announce.instance_id);
    let payload = w.into_bytes();

    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&LOCAL_DISCOVERY_MAGIC.to_be_bytes());
    out.extend_from_slice(&payload);
    out
}

/// Decodes a Local Discovery v4 UDP packet.
///
/// # Errors
/// Returns [`DiscoveryError`] on oversized datagram, wrong magic, or invalid payload.
pub fn decode_announce(buf: &[u8]) -> Result<Announce, DiscoveryError> {
    if buf.len() > MAX_ANNOUNCE_SIZE {
        return Err(DiscoveryError::PacketTooLarge(buf.len()));
    }
    let Some((magic_slice, payload)) = buf.split_at_checked(4) else {
        return Err(DiscoveryError::InvalidPacket("packet shorter than 4 bytes"));
    };
    let magic = u32::from_be_bytes([
        magic_slice.first().copied().unwrap_or(0),
        magic_slice.get(1).copied().unwrap_or(0),
        magic_slice.get(2).copied().unwrap_or(0),
        magic_slice.get(3).copied().unwrap_or(0),
    ]);
    if magic != LOCAL_DISCOVERY_MAGIC {
        return Err(DiscoveryError::InvalidMagic(magic));
    }

    let mut r = Reader::new(payload);
    let mut id_bytes: Option<[u8; 32]> = None;
    let mut addresses = Vec::new();
    let mut instance_id = 0i64;
    while let Some((field, wt)) = r.read_tag()? {
        match field {
            1 => {
                let raw = r.read_bytes(wt)?;
                if raw.len() != 32 {
                    return Err(DiscoveryError::InvalidDeviceId);
                }
                let mut arr = [0u8; 32];
                arr.copy_from_slice(raw);
                id_bytes = Some(arr);
            }
            2 => addresses.push(r.read_string(wt)?),
            3 => instance_id = r.read_i64(wt)?,
            _ => r.skip_field(wt)?,
        }
    }

    let bytes = id_bytes.ok_or(DiscoveryError::InvalidDeviceId)?;
    Ok(Announce {
        id: DeviceId::from_bytes(bytes),
        addresses,
        instance_id,
    })
}

/// Cached peer discovery entry with expiration and instance-ID restart tracking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedPeer {
    /// Advertised addresses (with wildcard hosts replaced by `source_ip` when applied).
    pub addresses: Vec<String>,
    /// Last seen `instance_id`.
    pub instance_id: i64,
    /// Expiration timestamp in Unix milliseconds.
    pub expires_at_ms: u64,
}

/// In-memory TTL cache of discovered peer endpoints.
#[derive(Debug, Clone, Default)]
pub struct DiscoveryCache {
    ttl_ms: u64,
    peers: BTreeMap<DeviceId, CachedPeer>,
}

impl DiscoveryCache {
    /// Creates a new cache with the given entry lifetime in milliseconds.
    #[must_use]
    pub const fn new(ttl_ms: u64) -> Self {
        Self {
            ttl_ms,
            peers: BTreeMap::new(),
        }
    }

    /// Inserts or refreshes a peer entry. Returns `true` if the peer restarted
    /// (its `instance_id` changed compared to the previous non-expired entry).
    pub fn record(&mut self, announce: &Announce, now_ms: u64) -> bool {
        let restarted = self.peers.get(&announce.id).is_some_and(|prev| {
            prev.expires_at_ms > now_ms && prev.instance_id != announce.instance_id
        });
        self.peers.insert(
            announce.id,
            CachedPeer {
                addresses: announce.addresses.clone(),
                instance_id: announce.instance_id,
                expires_at_ms: now_ms.saturating_add(self.ttl_ms),
            },
        );
        restarted
    }

    /// Returns currently valid addresses for `id`, or an empty slice if absent/expired.
    #[must_use]
    pub fn lookup(&self, id: &DeviceId, now_ms: u64) -> &[String] {
        match self.peers.get(id) {
            Some(entry) if entry.expires_at_ms > now_ms => &entry.addresses,
            _ => &[],
        }
    }

    /// Removes all expired entries.
    pub fn prune_expired(&mut self, now_ms: u64) {
        self.peers.retain(|_, entry| entry.expires_at_ms > now_ms);
    }

    /// Number of stored entries (including not-yet-pruned expired entries).
    #[must_use]
    pub fn len(&self) -> usize {
        self.peers.len()
    }

    /// Returns `true` when empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }
}

/// Sends a Local Discovery v4 announce datagram over `socket`.
///
/// # Errors
/// Returns [`DiscoveryError::Io`] on socket send failure.
pub async fn send_announce(
    socket: &UdpSocket,
    target: SocketAddr,
    announce: &Announce,
) -> Result<(), DiscoveryError> {
    let bytes = encode_announce(announce);
    let _ = socket.send_to(&bytes, target).await?;
    Ok(())
}

/// Receives and decodes a single Local Discovery v4 datagram from `socket`.
///
/// # Errors
/// Returns [`DiscoveryError`] on I/O error or malformed packet.
pub async fn recv_announce(socket: &UdpSocket) -> Result<(SocketAddr, Announce), DiscoveryError> {
    let mut buf = [0u8; MAX_ANNOUNCE_SIZE];
    let (n, src) = socket.recv_from(&mut buf).await?;
    let slice = buf
        .get(..n)
        .ok_or(DiscoveryError::InvalidPacket("invalid recv length"))?;
    let announce = decode_announce(slice)?;
    Ok((src, announce))
}
