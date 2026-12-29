use std::net::SocketAddr;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use openkvm_net::{QuicClient, QuicPeer};
use openkvm_proto::{Message, PROTOCOL_VERSION};
use tracing::warn;

fn summarize(label: &str, sent: u32, mut rtts_us: Vec<u64>) {
    let received = rtts_us.len() as u32;
    let loss_pct = if sent == 0 {
        0.0
    } else {
        (f64::from(sent - received) / f64::from(sent)) * 100.0
    };

    if rtts_us.is_empty() {
        println!("{label}: 0/{sent} replies (100.0% loss)");
        return;
    }

    rtts_us.sort_unstable();
    let pct = |p: f64| -> f64 {
        let idx = ((p / 100.0) * (rtts_us.len() - 1) as f64).round() as usize;
        rtts_us[idx] as f64 / 1000.0
    };

    println!(
        "{label}: {received}/{sent} ({loss_pct:.1}% loss) | min={:.2}ms p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms",
        rtts_us[0] as f64 / 1000.0,
        pct(50.0),
        pct(95.0),
        pct(99.0),
        rtts_us[rtts_us.len() - 1] as f64 / 1000.0,
    );
}

async fn bench_datagrams(peer: &QuicPeer, count: u32) -> Result<Vec<u64>> {
    let start = Instant::now();
    let mut samples = Vec::with_capacity(count as usize);

    for seq in 0..count {
        let sent_ns = start.elapsed().as_nanos() as u64;
        peer.send_datagram(&Message::HeartbeatPing { seq, sent_ns })?;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(250);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, peer.recv_datagram()).await {
                Ok(Ok(Message::HeartbeatPong {
                    seq: rseq,
                    sent_ns: rsent,
                })) if rseq == seq => {
                    let now_ns = start.elapsed().as_nanos() as u64;
                    samples.push(now_ns.saturating_sub(rsent) / 1_000);
                    break;
                }
                // Ignore unrelated traffic (e.g., MouseDelta) or late pongs from prior pings.
                Ok(Ok(_)) => continue,
                _ => break,
            }
        }
    }
    Ok(samples)
}

async fn bench_streams(peer: &QuicPeer, count: u32) -> Result<Vec<u64>> {
    let start = Instant::now();
    let mut samples = Vec::with_capacity(count as usize);

    for seq in 0..count {
        let sent_ns = start.elapsed().as_nanos() as u64;
        peer.send_reliable(&Message::HeartbeatPing { seq, sent_ns })
            .await?;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, peer.recv_reliable()).await {
                Ok(Ok(Message::HeartbeatPong {
                    seq: rseq,
                    sent_ns: rsent,
                })) if rseq == seq => {
                    let now_ns = start.elapsed().as_nanos() as u64;
                    samples.push(now_ns.saturating_sub(rsent) / 1_000);
                    break;
                }
                Ok(Ok(_)) => continue,
                _ => break,
            }
        }
    }
    Ok(samples)
}

pub async fn run_bench(
    connect: SocketAddr,
    pin: Option<String>,
    insecure_skip_verify: bool,
    count: u32,
) -> Result<()> {
    if pin.is_none() && !insecure_skip_verify {
        bail!("pass --pin <FINGERPRINT> or --insecure-skip-verify");
    }
    let expected = if insecure_skip_verify { None } else { pin };
    let client = QuicClient::new(expected)?;
    let peer = client.connect(connect, "localhost").await?;

    // Drain initial Hello message from server on reliable stream.
    let hello_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let remaining = hello_deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, peer.recv_reliable()).await {
            Ok(Ok(Message::Hello { version, name })) => {
                if version != PROTOCOL_VERSION {
                    warn!(
                        server_version = version,
                        client_version = PROTOCOL_VERSION,
                        host = %name,
                        "protocol version mismatch"
                    );
                }
                break;
            }
            Ok(Ok(_)) => continue,
            _ => break,
        }
    }

    println!("Benchmarking OpenKVM QUIC link to {connect} ({count} pings per mode)...");
    let dgram_rtts = bench_datagrams(&peer, count).await;
    let stream_rtts = match &dgram_rtts {
        Ok(_) => bench_streams(&peer, count).await,
        Err(_) => Ok(Vec::new()),
    };

    peer.close(b"bench complete");

    let dgram_rtts = dgram_rtts?;
    let stream_rtts = stream_rtts?;

    summarize("QUIC Datagrams (mouse) ", count, dgram_rtts);
    summarize("QUIC Streams   (keys)  ", count, stream_rtts);
    Ok(())
}
