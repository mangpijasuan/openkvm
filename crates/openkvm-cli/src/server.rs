use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use openkvm_input::{spawn_input_capture, ClipboardSync};
use openkvm_net::{generate_self_signed_identity, MdnsAdvertiser, QuicPeer, QuicServer};
use openkvm_proto::{Message, ScreenEdge, PROTOCOL_VERSION};
use tokio::sync::broadcast;
use tracing::{info, warn};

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

    if !bench_only {
        let mut rx = spawn_input_capture(edge);
        let fanout = Arc::clone(&input_tx);
        tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                let _ = fanout.send(msg);
            }
        });
    }

    println!("OpenKVM Server listening on {local_addr}");
    println!("Transition edge : {edge:?}");
    println!("Input capture   : {}", if bench_only { "disabled (--bench-only)" } else { "active" });
    println!("SHA-256 Pin     : {fingerprint}");
    println!("Waiting for client connections...");

    loop {
        let peer = server.accept().await?;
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

    // Task 1a: Forward mouse deltas over QUIC datagrams on their own task, so a slow
    // reliable send (flow control, retransmit) can never delay cursor movement.
    let mut mouse_rx = input_rx.resubscribe();
    let mouse_peer = peer.clone();
    let fwd_mouse_task = tokio::spawn(async move {
        loop {
            match mouse_rx.recv().await {
                Ok(msg @ Message::MouseDelta { .. }) => {
                    if mouse_peer.send_datagram(&msg).is_err() {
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
                    if fwd_peer.send_reliable(&msg).await.is_err() {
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
        while let Ok(msg) = dgram_peer.recv_datagram().await {
            if let Message::HeartbeatPing { seq, sent_ns } = msg {
                let _ = dgram_peer.send_datagram(&Message::HeartbeatPong { seq, sent_ns });
            }
        }
    });

    // Task 3: Handle reliable stream messages (bench pings + client clipboard updates).
    let stream_peer = peer.clone();
    let stream_task = tokio::spawn(async move {
        let mut clipboard = ClipboardSync::new();
        while let Ok(msg) = stream_peer.recv_reliable().await {
            match msg {
                Message::HeartbeatPing { seq, sent_ns } => {
                    let _ = stream_peer
                        .send_reliable(&Message::HeartbeatPong { seq, sent_ns })
                        .await;
                }
                Message::ClipboardText { text } => {
                    let _ = clipboard.set_text(&text);
                }
                _ => {}
            }
        }
    });

    // Task 4: Poll local clipboard and push changes to the connected client.
    let cb_peer = peer.clone();
    let cb_task = tokio::spawn(async move {
        let mut clipboard = ClipboardSync::new();
        let mut interval = tokio::time::interval(Duration::from_millis(400));
        loop {
            interval.tick().await;
            if let Some(text) = clipboard.poll_change() {
                if cb_peer
                    .send_reliable(&Message::ClipboardText { text })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    });

    tokio::select! {
        _ = fwd_mouse_task => {}
        _ = fwd_task => {}
        _ = dgram_task => {}
        _ = stream_task => {}
        _ = cb_task => {}
    }

    let _ = peer.send_reliable(&Message::ReleaseAllModifiers).await;
    Ok(())
}
