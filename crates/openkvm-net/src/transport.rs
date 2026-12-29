use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use openkvm_proto::{decode_message, encode_message, Message};
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{ClientConfig, Connection, Endpoint, IdleTimeout, ServerConfig, TransportConfig};

use crate::tls::{
    crypto_provider, init_crypto_provider, normalize_fingerprint, FingerprintVerifier, Identity,
};

const ALPN_OPENKVM: &[u8] = b"openkvm/1";

fn build_transport_config() -> Result<Arc<TransportConfig>> {
    let mut transport = TransportConfig::default();
    transport.keep_alive_interval(Some(Duration::from_secs(5)));
    transport.max_idle_timeout(Some(IdleTimeout::try_from(Duration::from_secs(30))?));
    transport.datagram_receive_buffer_size(Some(65_536));
    transport.datagram_send_buffer_size(65_536);
    Ok(Arc::new(transport))
}

/// Upper bound for a single reliable frame; guards against corrupt length prefixes.
const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
/// Threshold above which an empty receive buffer is shrunk to avoid holding large clipboard peaks.
const RX_BUF_SHRINK_THRESHOLD: usize = 64 * 1024;

/// Receive side of the reliable channel: the stream plus bytes read but not yet framed.
struct ReliableRx {
    stream: Option<quinn::RecvStream>,
    buf: Vec<u8>,
}

impl ReliableRx {
    /// Splits one complete length-prefixed frame off the buffer, if present.
    fn take_frame(&mut self) -> Result<Option<Vec<u8>>> {
        if self.buf.len() < 4 {
            return Ok(None);
        }
        let len = u32::from_le_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
        if len == 0 {
            return Err(anyhow!("reliable frame length must be non-zero"));
        }
        if len > MAX_FRAME_BYTES {
            return Err(anyhow!("reliable frame too large: {len} bytes"));
        }
        if self.buf.len() < 4 + len {
            return Ok(None);
        }
        let frame = self.buf[4..4 + len].to_vec();
        self.buf.drain(..4 + len);
        if self.buf.is_empty() && self.buf.capacity() > RX_BUF_SHRINK_THRESHOLD {
            self.buf.shrink_to(4096);
        }
        Ok(Some(frame))
    }
}

/// Active QUIC connection wrapping both unreliable datagrams (mouse) and one ordered,
/// long-lived reliable stream per direction (keys/clicks/clipboard).
///
/// A single stream per direction guarantees in-order delivery, so a key-up can never
/// overtake its key-down, and avoids opening a stream for every message.
#[derive(Clone)]
pub struct QuicPeer {
    conn: Connection,
    reliable_tx: Arc<tokio::sync::Mutex<Option<quinn::SendStream>>>,
    reliable_rx: Arc<tokio::sync::Mutex<ReliableRx>>,
}

impl QuicPeer {
    pub fn new(conn: Connection) -> Self {
        Self {
            conn,
            reliable_tx: Arc::new(tokio::sync::Mutex::new(None)),
            reliable_rx: Arc::new(tokio::sync::Mutex::new(ReliableRx {
                stream: None,
                buf: Vec::new(),
            })),
        }
    }

    pub fn remote_address(&self) -> SocketAddr {
        self.conn.remote_address()
    }

    /// Returns the transport's current smoothed round-trip time estimate.
    pub fn rtt(&self) -> Duration {
        self.conn.rtt()
    }

    /// Sends a latency-sensitive message (e.g., MouseDelta or HeartbeatPing) via QUIC datagram.
    pub fn send_datagram(&self, msg: &Message) -> Result<()> {
        let payload = encode_message(msg)?;
        self.conn
            .send_datagram(payload)
            .context("failed to send QUIC datagram")?;
        Ok(())
    }

    /// Receives the next QUIC datagram and decodes it.
    pub async fn recv_datagram(&self) -> Result<Message> {
        let data = self
            .conn
            .read_datagram()
            .await
            .context("QUIC datagram channel closed")?;
        Ok(decode_message(&data)?)
    }

    /// Sends a reliable, ordered message as a length-prefixed frame on the connection's
    /// single outgoing stream (opened lazily on first use).
    pub async fn send_reliable(&self, msg: &Message) -> Result<()> {
        let payload = encode_message(msg)?;
        if payload.len() > MAX_FRAME_BYTES {
            return Err(anyhow!(
                "reliable frame exceeds max size: {} > {MAX_FRAME_BYTES}",
                payload.len()
            ));
        }
        let mut frame = Vec::with_capacity(4 + payload.len());
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(&payload);

        let mut guard = self.reliable_tx.lock().await;
        if guard.is_none() {
            *guard = Some(
                self.conn
                    .open_uni()
                    .await
                    .context("failed to open QUIC reliable stream")?,
            );
        }
        // Single write call so a frame is never interleaved or split by cancellation of
        // another sender.
        guard
            .as_mut()
            .expect("stream just opened")
            .write_all(&frame)
            .await
            .context("failed to write reliable frame")?;
        Ok(())
    }

    /// Receives the next reliable message from the peer's single ordered stream.
    ///
    /// Cancel-safe: partial frames stay buffered, so wrapping this in a timeout never
    /// corrupts framing.
    pub async fn recv_reliable(&self) -> Result<Message> {
        let mut rx = self.reliable_rx.lock().await;
        loop {
            if let Some(frame) = rx.take_frame()? {
                return Ok(decode_message(&frame)?);
            }
            if rx.stream.is_none() {
                let stream = self
                    .conn
                    .accept_uni()
                    .await
                    .context("QUIC reliable stream closed")?;
                rx.stream = Some(stream);
            }
            let mut chunk = [0u8; 4096];
            let stream = rx.stream.as_mut().expect("stream just accepted");
            match stream
                .read(&mut chunk)
                .await
                .context("reliable stream read failed")?
            {
                Some(n) => rx.buf.extend_from_slice(&chunk[..n]),
                None => return Err(anyhow!("QUIC reliable stream finished")),
            }
        }
    }

    /// Gracefully closes the QUIC connection.
    pub fn close(&self, reason: &[u8]) {
        self.conn.close(0u32.into(), reason);
    }
}

/// QUIC server listening for OpenKVM client connections.
pub struct QuicServer {
    endpoint: Endpoint,
    fingerprint: String,
}

impl QuicServer {
    pub fn bind(bind_addr: SocketAddr, identity: Identity) -> Result<Self> {
        init_crypto_provider();
        let mut tls_cfg = rustls::ServerConfig::builder_with_provider(crypto_provider())
            .with_safe_default_protocol_versions()
            .context("failed to configure TLS protocol versions")?
            .with_no_client_auth()
            .with_single_cert(vec![identity.cert_der], identity.key_der)
            .context("invalid server TLS identity")?;
        tls_cfg.alpn_protocols = vec![ALPN_OPENKVM.to_vec()];

        let quic_tls = QuicServerConfig::try_from(tls_cfg)
            .map_err(|e| anyhow!("failed to build QuicServerConfig: {e}"))?;
        let mut server_cfg = ServerConfig::with_crypto(Arc::new(quic_tls));
        server_cfg.transport_config(build_transport_config()?);

        let endpoint = Endpoint::server(server_cfg, bind_addr)
            .with_context(|| format!("failed to bind QUIC server on {bind_addr}"))?;

        Ok(Self {
            endpoint,
            fingerprint: identity.fingerprint,
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.endpoint.local_addr()?)
    }

    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub async fn accept(&self) -> Result<QuicPeer> {
        let incoming = self
            .endpoint
            .accept()
            .await
            .ok_or_else(|| anyhow!("QUIC server endpoint shut down"))?;
        let conn = incoming.await.context("QUIC handshake failed")?;
        Ok(QuicPeer::new(conn))
    }

    /// Closes the server endpoint and notifies active peers.
    pub fn close(&self, reason: &[u8]) {
        self.endpoint.close(0u32.into(), reason);
    }
}

/// QUIC client connecting to an OpenKVM host.
pub struct QuicClient {
    client_cfg: ClientConfig,
    endpoint_v4: std::sync::Mutex<Option<Endpoint>>,
    endpoint_v6: std::sync::Mutex<Option<Endpoint>>,
}

impl QuicClient {
    pub fn new(expected_fingerprint: Option<String>) -> Result<Self> {
        init_crypto_provider();
        let verifier = match expected_fingerprint {
            Some(fp) => FingerprintVerifier::pinned(normalize_fingerprint(&fp)?),
            None => FingerprintVerifier::insecure_skip_verify(),
        };

        let mut tls_cfg = rustls::ClientConfig::builder_with_provider(crypto_provider())
            .with_safe_default_protocol_versions()
            .context("failed to configure TLS protocol versions")?
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth();
        tls_cfg.alpn_protocols = vec![ALPN_OPENKVM.to_vec()];

        let quic_tls = QuicClientConfig::try_from(tls_cfg)
            .map_err(|e| anyhow!("failed to build QuicClientConfig: {e}"))?;
        let mut client_cfg = ClientConfig::new(Arc::new(quic_tls));
        client_cfg.transport_config(build_transport_config()?);

        Ok(Self {
            client_cfg,
            endpoint_v4: std::sync::Mutex::new(None),
            endpoint_v6: std::sync::Mutex::new(None),
        })
    }

    fn endpoint_for(&self, server_addr: SocketAddr) -> Result<Endpoint> {
        let (slot, bind_addr) = if server_addr.is_ipv6() {
            (&self.endpoint_v6, "[::]:0")
        } else {
            (&self.endpoint_v4, "0.0.0.0:0")
        };
        let mut guard = slot
            .lock()
            .map_err(|_| anyhow!("QUIC client endpoint lock poisoned"))?;
        if let Some(ep) = guard.as_ref() {
            return Ok(ep.clone());
        }
        let mut endpoint = Endpoint::client(bind_addr.parse()?)?;
        endpoint.set_default_client_config(self.client_cfg.clone());
        *guard = Some(endpoint.clone());
        Ok(endpoint)
    }

    pub async fn connect(&self, server_addr: SocketAddr, server_name: &str) -> Result<QuicPeer> {
        let endpoint = self.endpoint_for(server_addr)?;
        let conn = endpoint
            .connect(server_addr, server_name)?
            .await
            .with_context(|| format!("failed to connect to OpenKVM host at {server_addr}"))?;
        Ok(QuicPeer::new(conn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tls::generate_self_signed_identity;

    async fn pair() -> (QuicPeer, QuicPeer) {
        let id = generate_self_signed_identity("localhost").unwrap();
        let fp = id.fingerprint.clone();
        let server = QuicServer::bind("127.0.0.1:0".parse().unwrap(), id).unwrap();
        let addr = server.local_addr().unwrap();
        let client = QuicClient::new(Some(fp)).unwrap();
        let (s, c) = tokio::join!(server.accept(), client.connect(addr, "localhost"));
        (s.unwrap(), c.unwrap())
    }

    #[tokio::test]
    async fn reliable_messages_arrive_in_order_on_one_stream() {
        let (server, client) = pair().await;
        for code in 0..200u32 {
            server
                .send_reliable(&Message::KeyEvent {
                    code,
                    pressed: code % 2 == 0,
                })
                .await
                .unwrap();
        }
        for code in 0..200u32 {
            match client.recv_reliable().await.unwrap() {
                Message::KeyEvent { code: c, pressed } => {
                    assert_eq!(c, code);
                    assert_eq!(pressed, code % 2 == 0);
                }
                other => panic!("unexpected message {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn recv_reliable_survives_timeout_cancellation() {
        let (server, client) = pair().await;
        // Nothing sent yet: the timeout cancels recv_reliable mid-wait.
        assert!(
            tokio::time::timeout(Duration::from_millis(50), client.recv_reliable())
                .await
                .is_err()
        );
        server
            .send_reliable(&Message::ClipboardText {
                text: "hello".into(),
            })
            .await
            .unwrap();
        assert_eq!(
            client.recv_reliable().await.unwrap(),
            Message::ClipboardText {
                text: "hello".into()
            }
        );
    }

    #[tokio::test]
    async fn datagram_roundtrip_succeeds() {
        let (server, client) = pair().await;
        let msg = Message::MouseDelta {
            seq: 7,
            dx: -15,
            dy: 22,
        };
        server.send_datagram(&msg).unwrap();
        assert_eq!(client.recv_datagram().await.unwrap(), msg);
    }

    #[tokio::test]
    async fn mismatched_fingerprint_is_rejected() {
        let id = generate_self_signed_identity("localhost").unwrap();
        let server = QuicServer::bind("127.0.0.1:0".parse().unwrap(), id).unwrap();
        let addr = server.local_addr().unwrap();
        let wrong_fp = vec!["00"; 32].join(":");
        let client = QuicClient::new(Some(wrong_fp)).unwrap();

        let accept = tokio::spawn(async move { server.accept().await });
        let connect_res = client.connect(addr, "localhost").await;
        assert!(connect_res.is_err(), "mismatched pin must be rejected");
        let _ = tokio::time::timeout(Duration::from_millis(200), accept).await;
    }

    #[test]
    fn invalid_fingerprint_rejected_by_client_constructor() {
        assert!(QuicClient::new(Some("not-a-fingerprint".into())).is_err());
    }

    #[tokio::test]
    async fn ipv6_loopback_connect_when_supported() {
        let id = generate_self_signed_identity("localhost").unwrap();
        let fp = id.fingerprint.clone();
        let bind_v6: SocketAddr = "[::1]:0".parse().unwrap();
        let Ok(server) = QuicServer::bind(bind_v6, id) else {
            return; // Kernel/container has IPv6 disabled.
        };
        let addr = server.local_addr().unwrap();
        let client = QuicClient::new(Some(fp)).unwrap();
        let (s, c) = tokio::join!(server.accept(), client.connect(addr, "localhost"));
        let (s, c) = (s.unwrap(), c.unwrap());
        s.send_reliable(&Message::ReleaseAllModifiers)
            .await
            .unwrap();
        assert_eq!(
            c.recv_reliable().await.unwrap(),
            Message::ReleaseAllModifiers
        );
    }

    #[test]
    fn reliable_rx_rejects_zero_and_oversized_frames_and_shrinks() {
        let mut rx = ReliableRx {
            stream: None,
            buf: 0u32.to_le_bytes().to_vec(),
        };
        assert!(rx.take_frame().is_err());

        rx.buf = ((MAX_FRAME_BYTES as u32) + 1).to_le_bytes().to_vec();
        assert!(rx.take_frame().is_err());

        let payload = vec![0x42u8; RX_BUF_SHRINK_THRESHOLD + 1024];
        let mut big = Vec::with_capacity(4 + payload.len());
        big.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        big.extend_from_slice(&payload);
        rx.buf = big;
        let out = rx.take_frame().unwrap().unwrap();
        assert_eq!(out.len(), payload.len());
        assert!(rx.buf.is_empty());
        assert!(rx.buf.capacity() <= RX_BUF_SHRINK_THRESHOLD);
    }
}
