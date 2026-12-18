use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use openkvm_proto::{decode_message, encode_message, Message};
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{ClientConfig, Connection, Endpoint, IdleTimeout, ServerConfig, TransportConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::tls::{init_crypto_provider, FingerprintVerifier, Identity};

const ALPN_OPENKVM: &[u8] = b"openkvm/1";

fn build_transport_config() -> Result<Arc<TransportConfig>> {
    let mut transport = TransportConfig::default();
    transport.keep_alive_interval(Some(Duration::from_secs(5)));
    transport.max_idle_timeout(Some(IdleTimeout::try_from(Duration::from_secs(30))?));
    transport.datagram_receive_buffer_size(Some(65_536));
    transport.datagram_send_buffer_size(65_536);
    Ok(Arc::new(transport))
}

/// Active QUIC connection wrapping both unreliable datagrams (mouse) and reliable streams (keys/clipboard).
#[derive(Clone)]
pub struct QuicPeer {
    conn: Connection,
}

impl QuicPeer {
    pub fn new(conn: Connection) -> Self {
        Self { conn }
    }

    pub fn remote_address(&self) -> SocketAddr {
        self.conn.remote_address()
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

    /// Sends a reliable message over a lightweight length-prefixed unidirectional QUIC stream.
    pub async fn send_reliable(&self, msg: &Message) -> Result<()> {
        let payload = encode_message(msg)?;
        let mut send = self
            .conn
            .open_uni()
            .await
            .context("failed to open QUIC uni stream")?;
        send.write_u32_le(payload.len() as u32).await?;
        send.write_all(&payload).await?;
        send.finish()?;
        Ok(())
    }

    /// Accepts the next reliable unidirectional stream and decodes one message.
    pub async fn recv_reliable(&self) -> Result<Message> {
        let mut recv = self
            .conn
            .accept_uni()
            .await
            .context("QUIC reliable stream closed")?;
        let len = recv.read_u32_le().await? as usize;
        let mut buf = vec![0u8; len];
        recv.read_exact(&mut buf).await?;
        Ok(decode_message(&buf)?)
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
        let mut tls_cfg = rustls::ServerConfig::builder()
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
}

/// QUIC client connecting to an OpenKVM host.
pub struct QuicClient {
    endpoint: Endpoint,
}

impl QuicClient {
    pub fn new(expected_fingerprint: Option<String>) -> Result<Self> {
        init_crypto_provider();
        let verifier = match expected_fingerprint {
            Some(fp) => FingerprintVerifier::pinned(fp),
            None => FingerprintVerifier::insecure_skip_verify(),
        };

        let mut tls_cfg = rustls::ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth();
        tls_cfg.alpn_protocols = vec![ALPN_OPENKVM.to_vec()];

        let quic_tls = QuicClientConfig::try_from(tls_cfg)
            .map_err(|e| anyhow!("failed to build QuicClientConfig: {e}"))?;
        let mut client_cfg = ClientConfig::new(Arc::new(quic_tls));
        client_cfg.transport_config(build_transport_config()?);

        let mut endpoint = Endpoint::client("0.0.0.0:0".parse()?)?;
        endpoint.set_default_client_config(client_cfg);
        Ok(Self { endpoint })
    }

    pub async fn connect(&self, server_addr: SocketAddr, server_name: &str) -> Result<QuicPeer> {
        let conn = self
            .endpoint
            .connect(server_addr, server_name)?
            .await
            .with_context(|| format!("failed to connect to OpenKVM host at {server_addr}"))?;
        Ok(QuicPeer::new(conn))
    }
}
