//! Encrypted QUIC transport and mDNS zero-config discovery for OpenKVM.

pub mod discovery;
pub mod tls;
pub mod transport;

pub use discovery::{DiscoveredHost, MdnsAdvertiser, MdnsBrowser};
pub use tls::{cert_fingerprint, generate_self_signed_identity, normalize_fingerprint, Identity};
pub use transport::{QuicClient, QuicPeer, QuicServer};
