use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Result};
use openkvm_input::{create_injector, ClipboardSync, InputInjector};
use openkvm_net::QuicClient;
use openkvm_proto::{Message, MAX_CLIPBOARD_BYTES, PROTOCOL_VERSION};
use tracing::{debug, info, warn};

/// Returns `true` if `seq` is strictly newer than `last`, handling `u32` wrap-around and
/// accepting the very first datagram even when `seq == 0`.
fn is_newer_seq(last: Option<u32>, seq: u32) -> bool {
    match last {
        None => true,
        Some(prev) => seq != prev && seq.wrapping_sub(prev) < u32::MAX / 2,
    }
}

pub async fn run_client(
    connect: SocketAddr,
    pin: Option<String>,
    insecure_skip_verify: bool,
    mock_input: bool,
) -> Result<()> {
    if pin.is_none() && !insecure_skip_verify {
        bail!(
            "refusing unverified TLS connection: pass --pin <FINGERPRINT> or --insecure-skip-verify"
        );
    }

    let expected = if insecure_skip_verify { None } else { pin };
    let client = QuicClient::new(expected)?;
    let injector = Arc::new(Mutex::new(create_injector(mock_input)?));
    let mut backoff = Duration::from_millis(500);
    let max_backoff = Duration::from_secs(10);

    loop {
        let connect_result = tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("shutting down OpenKVM client");
                break;
            }
            res = client.connect(connect, "localhost") => res,
        };

        match connect_result {
            Ok(peer) => {
                backoff = Duration::from_millis(500);
                info!(remote = %peer.remote_address(), "connected to OpenKVM host");
                let shutdown = run_session(peer.clone(), Arc::clone(&injector)).await;
                if let Ok(mut inj) = injector.lock() {
                    let _ = inj.release_all_modifiers();
                }
                if shutdown {
                    peer.close(b"client shutdown");
                    break;
                }
                warn!("disconnected from OpenKVM host; reconnecting in {backoff:?}...");
            }
            Err(e) => {
                warn!("connect failed ({e}); retrying in {backoff:?}...");
            }
        }

        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("shutting down OpenKVM client");
                break;
            }
            _ = tokio::time::sleep(backoff) => {}
        }
        backoff = (backoff * 2).min(max_backoff);
    }

    if let Ok(mut inj) = injector.lock() {
        let _ = inj.release_all_modifiers();
    }
    Ok(())
}

/// Runs a single connected client session. Returns `true` if terminated by Ctrl-C.
async fn run_session(
    peer: openkvm_net::QuicPeer,
    injector: Arc<Mutex<Box<dyn InputInjector>>>,
) -> bool {
    // Share one ClipboardSync instance between receive and poll tasks to avoid echo loops.
    let clipboard = Arc::new(Mutex::new(ClipboardSync::new()));

    let dgram_peer = peer.clone();
    let dgram_injector = Arc::clone(&injector);
    let dgram_task = tokio::spawn(async move {
        let mut last_seq: Option<u32> = None;
        loop {
            match dgram_peer.recv_datagram().await {
                Ok(Message::MouseDelta { seq, dx, dy }) => {
                    if is_newer_seq(last_seq, seq) {
                        last_seq = Some(seq);
                        if let Ok(mut inj) = dgram_injector.lock() {
                            if let Err(e) = inj.move_mouse_relative(dx, dy) {
                                warn!("mouse move injection failed: {e}");
                            }
                        }
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    debug!("client datagram loop ended: {e}");
                    break;
                }
            }
        }
    });

    let stream_peer = peer.clone();
    let stream_injector = Arc::clone(&injector);
    let stream_cb = Arc::clone(&clipboard);
    let stream_task = tokio::spawn(async move {
        loop {
            match stream_peer.recv_reliable().await {
                Ok(Message::Hello { version, name }) => {
                    if version != PROTOCOL_VERSION {
                        warn!(
                            server_version = version,
                            client_version = PROTOCOL_VERSION,
                            host = %name,
                            "protocol version mismatch"
                        );
                    } else {
                        info!(version, host = %name, "handshake complete");
                    }
                }
                Ok(Message::MouseButton { button, pressed }) => {
                    if let Ok(mut inj) = stream_injector.lock() {
                        if let Err(e) = inj.mouse_button(button, pressed) {
                            warn!("mouse button injection failed: {e}");
                        }
                    }
                }
                Ok(Message::MouseWheel { dx, dy }) => {
                    if let Ok(mut inj) = stream_injector.lock() {
                        if let Err(e) = inj.mouse_wheel(dx, dy) {
                            warn!("mouse wheel injection failed: {e}");
                        }
                    }
                }
                Ok(Message::KeyEvent { code, pressed }) => {
                    if let Ok(mut inj) = stream_injector.lock() {
                        if let Err(e) = inj.key_event(code, pressed) {
                            warn!("key event injection failed: {e}");
                        }
                    }
                }
                Ok(Message::EdgeSwitch {
                    enter,
                    edge,
                    pos_norm,
                }) => {
                    if let Ok(mut inj) = stream_injector.lock() {
                        let res = if enter {
                            inj.warp_to_edge(edge.opposite(), pos_norm)
                        } else {
                            inj.release_all_modifiers()
                        };
                        if let Err(e) = res {
                            warn!("edge switch handling failed: {e}");
                        }
                    }
                }
                Ok(Message::ReleaseAllModifiers) => {
                    if let Ok(mut inj) = stream_injector.lock() {
                        let _ = inj.release_all_modifiers();
                    }
                }
                Ok(Message::ClipboardText { text }) => {
                    if let Ok(mut cb) = stream_cb.lock() {
                        if let Err(e) = cb.set_text(&text) {
                            warn!("failed to apply remote clipboard update: {e}");
                        }
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    debug!("client reliable loop ended: {e}");
                    break;
                }
            }
        }
    });

    let cb_peer = peer.clone();
    let poll_cb = Arc::clone(&clipboard);
    let cb_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(400));
        loop {
            interval.tick().await;
            let update = poll_cb.lock().ok().and_then(|mut cb| cb.poll_change());
            if let Some(text) = update {
                if text.len() > MAX_CLIPBOARD_BYTES {
                    warn!(
                        size = text.len(),
                        max = MAX_CLIPBOARD_BYTES,
                        "skipping oversized clipboard update"
                    );
                    continue;
                }
                if let Err(e) = cb_peer
                    .send_reliable(&Message::ClipboardText { text })
                    .await
                {
                    debug!("client clipboard send failed: {e}");
                    break;
                }
            }
        }
    });

    let dgram_abort = dgram_task.abort_handle();
    let stream_abort = stream_task.abort_handle();
    let cb_abort = cb_task.abort_handle();

    let shutdown = tokio::select! {
        _ = tokio::signal::ctrl_c() => true,
        _ = dgram_task => false,
        _ = stream_task => false,
        _ = cb_task => false,
    };

    dgram_abort.abort();
    stream_abort.abort();
    cb_abort.abort();
    shutdown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_newer_seq_accepts_zero_and_handles_wraparound() {
        assert!(is_newer_seq(None, 0));
        assert!(is_newer_seq(None, 42));
        assert!(!is_newer_seq(Some(5), 5));
        assert!(!is_newer_seq(Some(5), 4));
        assert!(is_newer_seq(Some(5), 6));
        assert!(is_newer_seq(Some(u32::MAX - 1), 1));
        assert!(!is_newer_seq(Some(1), u32::MAX - 1));
    }
}
