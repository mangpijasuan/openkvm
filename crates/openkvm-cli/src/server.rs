use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use openkvm_input::{spawn_input_capture, ClipboardSync};
use openkvm_net::{generate_self_signed_identity, MdnsAdvertiser, QuicPeer, QuicServer};
use openkvm_proto::{Message, ScreenEdge, MAX_CLIPBOARD_BYTES, PROTOCOL_VERSION};
use tokio::sync::broadcast;
use tracing::{debug, info, warn};

pub async fn run_server(
    bind: SocketAddr,
    name: String,
    edge: ScreenEdge,
    bench_only: bool,
) -> Result<()> {
    let identity = generate_self_signed_identity(&name)?;
    let fingerprint = identity.fingerprint.clone();
    let server = QuicServer::bind(bind, identity)?;
    let local_addr = server.local_addr()?;

    let _mdns = match MdnsAdvertiser::register(&name, local_addr.port(), &fingerprint) {
        Ok(adv) => Some(adv),
        Err(e) => {
            warn!("mDNS advertising unavailable (continuing with direct IP): {e}");
            None
        }
    };

    let (input_tx, _) = broadcast::channel::<Message>(1024);
    let input_tx = Arc::new(input_tx);

    let capture_task = if !bench_only {
        let mut rx = spawn_input_capture(edge);
        let fanout = Arc::clone(&input_tx);
        Some(tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                let _ = fanout.send(msg);
            }
        }))
    } else {
        None
    };

    println!("OpenKVM Server listening on {local_addr}");
    println!("Transition edge : {edge:?}");
    println!(
        "Input capture   : {}",
        if bench_only {
            "disabled (--bench-only)"
        } else {
            "active"
        }
    );
    println!("SHA-256 Pin     : {fingerprint}");
    println!("Waiting for client connections...");

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("shutting down OpenKVM server");
                server.close(b"server shutdown");
                break;
            }
            accepted = server.accept() => {
                let peer = match accepted {
                    Ok(peer) => peer,
                    Err(e) => {
                        warn!("failed to accept incoming client connection: {e}");
                        continue;
                    }
                };
                let host_name = name.clone();
                let input_rx = input_tx.subscribe();
                tokio::spawn(async move {
                    info!(remote = %peer.remote_address(), "client connected");
                    if let Err(e) = handle_client(peer, &host_name, input_rx).await {
                        warn!("client session ended: {e}");
                    }
                });
            }
        }
    }

    if let Some(task) = capture_task {
        task.abort();
    }
    Ok(())
}

async fn handle_client(
    peer: QuicPeer,
    host_name: &str,
    mut input_rx: broadcast::Receiver<Message>,
) -> Result<()> {
    peer.send_reliable(&Message::Hello {
        version: PROTOCOL_VERSION,
        name: host_name.to_owned(),
    })
    .await?;

    // Share one ClipboardSync instance so updates received from the client do not echo back.
    let clipboard = Arc::new(Mutex::new(ClipboardSync::new()));

    // Task 1a: Forward mouse deltas over QUIC datagrams on their own task, so a slow
    // reliable send (flow control, retransmit) can never delay cursor movement.
    let mut mouse_rx = input_rx.resubscribe();
    let mouse_peer = peer.clone();
    let fwd_mouse_task = tokio::spawn(async move {
        loop {
            match mouse_rx.recv().await {
                Ok(msg @ Message::MouseDelta { .. }) => {
                    if let Err(e) = mouse_peer.send_datagram(&msg) {
                        debug!("mouse datagram send failed: {e}");
                        break;
                    }
                }
                Ok(_) => {}
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    // Task 1b: Forward keys, clicks, wheel and edge events in order over the reliable stream.
    let fwd_peer = peer.clone();
    let fwd_task = tokio::spawn(async move {
        loop {
            match input_rx.recv().await {
                Ok(Message::MouseDelta { .. }) => {}
                Ok(msg) => {
                    if let Err(e) = fwd_peer.send_reliable(&msg).await {
                        debug!("reliable input send failed: {e}");
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    // Task 2: Echo datagram heartbeat pings immediately for `openkvm bench`.
    let dgram_peer = peer.clone();
    let dgram_task = tokio::spawn(async move {
        loop {
            match dgram_peer.recv_datagram().await {
                Ok(Message::HeartbeatPing { seq, sent_ns }) => {
                    let _ = dgram_peer.send_datagram(&Message::HeartbeatPong { seq, sent_ns });
                }
                Ok(_) => {}
                Err(e) => {
                    debug!("datagram receive loop ended: {e}");
                    break;
                }
            }
        }
    });

    // Task 3: Handle reliable stream messages (bench pings + client clipboard updates).
    let stream_peer = peer.clone();
    let stream_cb = Arc::clone(&clipboard);
    let stream_task = tokio::spawn(async move {
        loop {
            match stream_peer.recv_reliable().await {
                Ok(Message::HeartbeatPing { seq, sent_ns }) => {
                    if let Err(e) = stream_peer
                        .send_reliable(&Message::HeartbeatPong { seq, sent_ns })
                        .await
                    {
                        debug!("failed to send heartbeat pong: {e}");
                        break;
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
                    debug!("reliable receive loop ended: {e}");
                    break;
                }
            }
        }
    });

    // Task 4: Poll local clipboard and push changes to the connected client.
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
                    debug!("clipboard send failed: {e}");
                    break;
                }
            }
        }
    });

    let fwd_mouse_abort = fwd_mouse_task.abort_handle();
    let fwd_abort = fwd_task.abort_handle();
    let dgram_abort = dgram_task.abort_handle();
    let stream_abort = stream_task.abort_handle();
    let cb_abort = cb_task.abort_handle();

    tokio::select! {
        _ = fwd_mouse_task => {}
        _ = fwd_task => {}
        _ = dgram_task => {}
        _ = stream_task => {}
        _ = cb_task => {}
    }

    fwd_mouse_abort.abort();
    fwd_abort.abort();
    dgram_abort.abort();
    stream_abort.abort();
    cb_abort.abort();

    let _ = tokio::time::timeout(
        Duration::from_millis(500),
        peer.send_reliable(&Message::ReleaseAllModifiers),
    )
    .await;
    Ok(())
}
