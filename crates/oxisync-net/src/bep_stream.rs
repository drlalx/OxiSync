//! Async BEP connection wrapper and TCP mTLS client/listener.

use std::net::SocketAddr;

use oxisync_identity::DeviceId;
use oxisync_proto::{
    BepMessage, BepSession, Hello, MessageCompression, decode_hello, decode_message, encode_hello,
    encode_message,
};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, TlsConnector, client, server};

use crate::NetError;
use crate::tls::{BEP_ALPN, TlsIdentity, build_client_config, build_server_config};

const READ_CHUNK_SIZE: usize = 16 * 1024;

/// Framed BEP stream paired with a [`BepSession`] state machine and verified peer ID.
pub struct BepConnection<S> {
    stream: S,
    peer_id: DeviceId,
    session: BepSession,
    read_buf: Vec<u8>,
}

impl<S: AsyncRead + AsyncWrite + Unpin> BepConnection<S> {
    /// Wraps an already-authenticated stream with its verified `peer_id`.
    #[must_use]
    pub const fn new(stream: S, peer_id: DeviceId) -> Self {
        Self {
            stream,
            peer_id,
            session: BepSession::new(),
            read_buf: Vec::new(),
        }
    }

    /// Verified remote [`DeviceId`].
    #[must_use]
    pub const fn peer_id(&self) -> DeviceId {
        self.peer_id
    }

    /// Current BEP session state machine.
    #[must_use]
    pub const fn session(&self) -> &BepSession {
        &self.session
    }

    /// Writes a pre-auth `Hello` frame.
    ///
    /// # Errors
    /// Returns [`NetError`] on encoding or I/O failure.
    pub async fn send_hello(&mut self, hello: &Hello) -> Result<(), NetError> {
        let bytes = encode_hello(hello)?;
        self.stream.write_all(&bytes).await?;
        self.stream.flush().await?;
        Ok(())
    }

    /// Reads and validates the remote peer's pre-auth `Hello` frame.
    ///
    /// # Errors
    /// Returns [`NetError`] on EOF, framing error, or illegal session transition.
    pub async fn recv_hello(&mut self) -> Result<Hello, NetError> {
        loop {
            if let Some((hello, consumed)) = decode_hello(&self.read_buf)? {
                let _ = self.read_buf.drain(..consumed);
                self.session.on_hello(hello.clone())?;
                return Ok(hello);
            }
            self.read_more().await?;
        }
    }

    /// Writes a post-authentication BEP message frame.
    ///
    /// # Errors
    /// Returns [`NetError`] on encoding or I/O failure.
    pub async fn send_message(
        &mut self,
        msg: &BepMessage,
        compression: MessageCompression,
    ) -> Result<(), NetError> {
        let bytes = encode_message(msg, compression)?;
        self.stream.write_all(&bytes).await?;
        self.stream.flush().await?;
        Ok(())
    }

    /// Reads and validates the next post-authentication BEP message frame.
    ///
    /// # Errors
    /// Returns [`NetError`] on EOF, decompression/protobuf error, or illegal state transition.
    pub async fn recv_message(&mut self) -> Result<BepMessage, NetError> {
        loop {
            if let Some((msg, consumed)) = decode_message(&self.read_buf)? {
                let _ = self.read_buf.drain(..consumed);
                self.session.on_message(&msg)?;
                return Ok(msg);
            }
            self.read_more().await?;
        }
    }

    async fn read_more(&mut self) -> Result<(), NetError> {
        let mut chunk = [0u8; READ_CHUNK_SIZE];
        let n = self.stream.read(&mut chunk).await?;
        if n == 0 {
            return Err(NetError::UnexpectedEof);
        }
        if let Some(slice) = chunk.get(..n) {
            self.read_buf.extend_from_slice(slice);
        }
        Ok(())
    }
}

/// Connects to a Syncthing/OxiSync peer over TCP with mutual TLS (`bep/1.0`)
/// and verifies that the remote certificate matches `expected_peer`.
///
/// # Errors
/// Returns [`NetError`] on TCP, TLS, ALPN, or Device ID verification failure.
pub async fn connect_tcp(
    addr: SocketAddr,
    expected_peer: DeviceId,
    identity: &TlsIdentity,
) -> Result<BepConnection<client::TlsStream<TcpStream>>, NetError> {
    let tcp = TcpStream::connect(addr).await?;
    let _ = tcp.set_nodelay(true);
    let cfg = build_client_config(identity, expected_peer)?;
    let connector = TlsConnector::from(cfg);
    let server_name = ServerName::try_from("syncthing")
        .map_err(|e| NetError::Tls(e.to_string()))?
        .to_owned();
    let tls = connector
        .connect(server_name, tcp)
        .await
        .map_err(|e| NetError::Tls(e.to_string()))?;

    let (_, conn) = tls.get_ref();
    if conn.alpn_protocol() != Some(BEP_ALPN) {
        return Err(NetError::AlpnMismatch);
    }
    Ok(BepConnection::new(tls, expected_peer))
}

/// TCP mTLS listener accepting Syncthing/OxiSync BEP connections.
pub struct BepTcpListener {
    listener: TcpListener,
    acceptor: TlsAcceptor,
}

impl BepTcpListener {
    /// Binds `addr` with mutual TLS (`bep/1.0`). When `allowed_peers` is `Some`,
    /// only listed Device IDs are accepted during the TLS handshake.
    ///
    /// # Errors
    /// Returns [`NetError`] on socket bind or TLS config error.
    pub async fn bind(
        addr: SocketAddr,
        identity: &TlsIdentity,
        allowed_peers: Option<Vec<DeviceId>>,
    ) -> Result<Self, NetError> {
        let listener = TcpListener::bind(addr).await?;
        let cfg = build_server_config(identity, allowed_peers)?;
        Ok(Self {
            listener,
            acceptor: TlsAcceptor::from(cfg),
        })
    }

    /// Returns the actual bound local socket address.
    ///
    /// # Errors
    /// Returns [`NetError::Io`] if querying the local address fails.
    pub fn local_addr(&self) -> Result<SocketAddr, NetError> {
        Ok(self.listener.local_addr()?)
    }

    /// Accepts one incoming mTLS BEP connection and returns its verified peer Device ID.
    ///
    /// # Errors
    /// Returns [`NetError`] on accept, TLS, missing cert, or ALPN error.
    pub async fn accept(
        &self,
    ) -> Result<(DeviceId, BepConnection<server::TlsStream<TcpStream>>), NetError> {
        let (tcp, _) = self.listener.accept().await?;
        let _ = tcp.set_nodelay(true);
        let tls = self
            .acceptor
            .accept(tcp)
            .await
            .map_err(|e| NetError::Tls(e.to_string()))?;

        let (_, conn) = tls.get_ref();
        if conn.alpn_protocol() != Some(BEP_ALPN) {
            return Err(NetError::AlpnMismatch);
        }
        let peer_cert = conn
            .peer_certificates()
            .and_then(|certs| certs.first())
            .ok_or(NetError::MissingPeerCert)?;
        let peer_id = DeviceId::from_cert_der(peer_cert.as_ref());
        Ok((peer_id, BepConnection::new(tls, peer_id)))
    }
}
