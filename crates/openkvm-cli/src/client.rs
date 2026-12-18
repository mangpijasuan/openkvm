use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Result};
use openkvm_input::{create_injector, ClipboardSync, InputInjector};
use openkvm_net::QuicClient;
use openkvm_proto::Message;
use tracing::{info, warn};

pub async fn run_client(
    connect: SocketAddr,
    pin: Option<String>,
    insecure_skip_verify: bool,
    mock_input: bool,
) -> Result<()> {
    if pin.is_none() && !insecure_skip_verify {
        bail!("refusing unverified TLS connection: pass --pin <FINGERPRINT> or --insecure-skip-verify");
    }

    let expected = if insecure_skip_verify { None } else { pin };
    let injector = Arc::new(Mutex::new(create_injector(mock_input)?));
    let mut backoff = Duration::from_millis(500);
    let max_backoff = Duration::from_secs(10);

    loop {
        let client = QuicClient::new(expected.clone())?;
        match client.connect(connect, "localhost").await {
            Ok(peer) => {
                backoff = Duration::from_millis(500);
                info!(remote = %peer.remote_address(), "connected to OpenKVM host");
                run_session(peer, Arc::clone(&injector)).await;
                if let Ok(mut inj) = injector.lock() {
                    let _ = inj.release_all_modifiers();
                }
                warn!("disconnected from OpenKVM host; reconnecting in {backoff:?}...");
            }
            Err(e) => {
                warn!("connect failed ({e}); retrying in {backoff:?}...");
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(max_backoff);
    }
}

async fn run_session(peer: openkvm_net::QuicPeer, injector: Arc<Mutex<Box<dyn InputInjector>>>) {
    let dgram_peer = peer.clone();
    let dgram_injector = Arc::clone(&injector);
    let dgram_task = tokio::spawn(async move {
        let mut last_seq: u32 = 0;
        while let Ok(msg) = dgram_peer.recv_datagram().await {
            if let Message::MouseDelta { seq, dx, dy } = msg {
                if seq > last_seq || last_seq.wrapping_sub(seq) > u32::MAX / 2 {
                    last_seq = seq;
                    if let Ok(mut inj) = dgram_injector.lock() {
                        let _ = inj.move_mouse_relative(dx, dy);
                    }
                }
            }
        }
    });

    let stream_peer = peer.clone();
    let stream_injector = Arc::clone(&injector);
    let stream_task = tokio::spawn(async move {
        let mut clipboard = ClipboardSync::new();
        while let Ok(msg) = stream_peer.recv_reliable().await {
            match msg {
                Message::Hello { version, name } => {
                    info!(version, host = %name, "handshake complete");
                }
                Message::MouseButton { button, pressed } => {
                    if let Ok(mut inj) = stream_injector.lock() {
                        let _ = inj.mouse_button(button, pressed);
                    }
                }
                Message::MouseWheel { dx, dy } => {
                    if let Ok(mut inj) = stream_injector.lock() {
                        let _ = inj.mouse_wheel(dx, dy);
                    }
                }
                Message::KeyEvent { code, pressed } => {
                    if let Ok(mut inj) = stream_injector.lock() {
                        let _ = inj.key_event(code, pressed);
                    }
                }
                Message::EdgeSwitch {
                    enter,
                    edge,
                    pos_norm,
                } => {
                    if let Ok(mut inj) = stream_injector.lock() {
                        if enter {
                            let _ = inj.warp_to_edge(edge.opposite(), pos_norm);
                        } else {
                            let _ = inj.release_all_modifiers();
                        }
                    }
                }
                Message::ReleaseAllModifiers => {
                    if let Ok(mut inj) = stream_injector.lock() {
                        let _ = inj.release_all_modifiers();
                    }
                }
                Message::ClipboardText { text } => {
                    let _ = clipboard.set_text(&text);
                }
                _ => {}
            }
        }
    });

    tokio::select! {
        _ = dgram_task => {}
        _ = stream_task => {}
    }
}
