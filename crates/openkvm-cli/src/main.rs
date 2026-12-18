mod bench;
mod client;
mod server;

use std::net::SocketAddr;
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use openkvm_net::MdnsBrowser;
use openkvm_proto::ScreenEdge;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliEdge {
    Left,
    Right,
    Top,
    Bottom,
}

impl From<CliEdge> for ScreenEdge {
    fn from(v: CliEdge) -> Self {
        match v {
            CliEdge::Left => ScreenEdge::Left,
            CliEdge::Right => ScreenEdge::Right,
            CliEdge::Top => ScreenEdge::Top,
            CliEdge::Bottom => ScreenEdge::Bottom,
        }
    }
}

#[derive(Parser)]
#[command(
    name = "openkvm",
    version,
    about = "OpenKVM — Clean-room low-latency software KVM over QUIC"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run as the host machine (shares this computer's keyboard & mouse).
    Server {
        /// UDP bind address for the QUIC listener.
        #[arg(long, default_value = "0.0.0.0:24800")]
        bind: SocketAddr,
        /// Friendly hostname advertised via mDNS.
        #[arg(long, default_value = "openkvm-host")]
        name: String,
        /// Screen edge that transitions focus to the connected client.
        #[arg(long, value_enum, default_value_t = CliEdge::Right)]
        edge: CliEdge,
        /// Run QUIC server in benchmark/echo mode without starting desktop input capture.
        #[arg(long, default_value_t = false)]
        bench_only: bool,
    },
    /// Run as a client machine (receives remote keyboard, mouse, and clipboard).
    Client {
        /// Host address (e.g. 192.168.1.10:24800).
        #[arg(long)]
        connect: SocketAddr,
        /// Expected host SHA-256 certificate fingerprint (required unless --insecure-skip-verify).
        #[arg(long)]
        pin: Option<String>,
        /// Skip TLS certificate fingerprint verification (local testing only).
        #[arg(long, default_value_t = false)]
        insecure_skip_verify: bool,
        /// Log injected events without moving the real cursor/keyboard.
        #[arg(long, default_value_t = false)]
        mock_input: bool,
    },
    /// Discover OpenKVM hosts on the local network via mDNS.
    Discover {
        /// Discovery scan duration in seconds.
        #[arg(long, default_value_t = 3)]
        timeout_secs: u64,
    },
    /// Benchmark real Wi-Fi/LAN round-trip latency (QUIC datagrams vs. streams).
    Bench {
        /// Host address (e.g. 192.168.1.10:24800).
        #[arg(long)]
        connect: SocketAddr,
        /// Expected host SHA-256 certificate fingerprint.
        #[arg(long)]
        pin: Option<String>,
        /// Skip TLS certificate fingerprint verification (local testing only).
        #[arg(long, default_value_t = false)]
        insecure_skip_verify: bool,
        /// Number of pings per transport mode.
        #[arg(long, default_value_t = 500)]
        count: u32,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();
    match cli.command {
        Commands::Server {
            bind,
            name,
            edge,
            bench_only,
        } => {
            server::run_server(bind, name, edge.into(), bench_only).await?;
        }
        Commands::Client {
            connect,
            pin,
            insecure_skip_verify,
            mock_input,
        } => {
            client::run_client(connect, pin, insecure_skip_verify, mock_input).await?;
        }
        Commands::Discover { timeout_secs } => {
            println!("Scanning LAN for OpenKVM hosts ({timeout_secs}s)...");
            let hosts = MdnsBrowser::scan(Duration::from_secs(timeout_secs))?;
            if hosts.is_empty() {
                println!("No OpenKVM hosts found on the local network.");
            } else {
                for h in hosts {
                    let addrs: Vec<String> = h.addresses.iter().map(|a| a.to_string()).collect();
                    println!(
                        "- {} | {}:{} | fp={}",
                        h.name,
                        addrs.join(", "),
                        h.port,
                        h.fingerprint.as_deref().unwrap_or("unknown")
                    );
                }
            }
        }
        Commands::Bench {
            connect,
            pin,
            insecure_skip_verify,
            count,
        } => {
            bench::run_bench(connect, pin, insecure_skip_verify, count).await?;
        }
    }
    Ok(())
}
