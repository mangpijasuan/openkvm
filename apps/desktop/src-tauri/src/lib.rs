use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;

use openkvm_net::{generate_self_signed_identity, normalize_fingerprint, MdnsBrowser};
use serde::Serialize;
use tauri::State;

#[derive(Debug, Clone, Serialize)]
pub struct PeerInfo {
    pub name: String,
    pub address: String,
    pub port: u16,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DaemonStatus {
    pub running: bool,
    pub mode: String,
    pub edge: String,
    pub fingerprint: String,
    pub clipboard_sync: bool,
    pub connected_peers: usize,
}

struct AppState {
    status: Mutex<DaemonStatus>,
}

fn validate_edge(edge: &str) -> Result<String, String> {
    match edge {
        "left" | "right" | "top" | "bottom" => Ok(edge.to_owned()),
        other => Err(format!("invalid screen edge: {other}")),
    }
}

#[tauri::command]
fn get_status(state: State<'_, AppState>) -> Result<DaemonStatus, String> {
    state
        .status
        .lock()
        .map(|s| s.clone())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn update_edge(state: State<'_, AppState>, edge: String) -> Result<DaemonStatus, String> {
    let edge = validate_edge(&edge)?;
    let mut guard = state.status.lock().map_err(|e| e.to_string())?;
    guard.edge = edge;
    Ok(guard.clone())
}

#[tauri::command]
fn set_clipboard_sync(state: State<'_, AppState>, enabled: bool) -> Result<DaemonStatus, String> {
    let mut guard = state.status.lock().map_err(|e| e.to_string())?;
    guard.clipboard_sync = enabled;
    Ok(guard.clone())
}

#[tauri::command]
fn start_host(
    state: State<'_, AppState>,
    bind: String,
    edge: String,
) -> Result<DaemonStatus, String> {
    let _bind_addr: SocketAddr = bind
        .trim()
        .parse()
        .map_err(|e| format!("invalid bind address '{bind}': {e}"))?;
    let edge = validate_edge(&edge)?;
    let mut guard = state.status.lock().map_err(|e| e.to_string())?;
    guard.mode = "host".into();
    guard.edge = edge;
    guard.running = true;
    Ok(guard.clone())
}

#[tauri::command]
fn start_client(
    state: State<'_, AppState>,
    connect: String,
    pin: Option<String>,
) -> Result<DaemonStatus, String> {
    let _connect_addr: SocketAddr = connect
        .trim()
        .parse()
        .map_err(|e| format!("invalid host address '{connect}': {e}"))?;
    if let Some(ref raw_pin) = pin {
        let trimmed = raw_pin.trim();
        if !trimmed.is_empty() {
            normalize_fingerprint(trimmed).map_err(|e| e.to_string())?;
        }
    }
    let mut guard = state.status.lock().map_err(|e| e.to_string())?;
    guard.mode = "client".into();
    guard.running = true;
    Ok(guard.clone())
}

#[tauri::command]
fn stop_service(state: State<'_, AppState>) -> Result<DaemonStatus, String> {
    let mut guard = state.status.lock().map_err(|e| e.to_string())?;
    guard.running = false;
    guard.connected_peers = 0;
    Ok(guard.clone())
}

#[tauri::command]
async fn discover_peers() -> Result<Vec<PeerInfo>, String> {
    tokio::task::spawn_blocking(|| {
        let hosts = MdnsBrowser::scan(Duration::from_secs(2)).map_err(|e| e.to_string())?;
        Ok(hosts
            .into_iter()
            .filter_map(|h| {
                let addr = h.addresses.first()?.to_string();
                Some(PeerInfo {
                    name: h.name,
                    address: addr,
                    port: h.port,
                    fingerprint: h.fingerprint.unwrap_or_default(),
                })
            })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

pub fn run() {
    let fp = generate_self_signed_identity("openkvm-desktop")
        .map(|id| id.fingerprint)
        .unwrap_or_else(|_| "UNAVAILABLE".into());

    let state = AppState {
        status: Mutex::new(DaemonStatus {
            running: false,
            mode: "host".into(),
            edge: "right".into(),
            fingerprint: fp,
            clipboard_sync: true,
            connected_peers: 0,
        }),
    };

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            get_status,
            update_edge,
            set_clipboard_sync,
            start_host,
            start_client,
            stop_service,
            discover_peers,
        ])
        .run(tauri::generate_context!())
        .expect("error while running OpenKVM desktop app");
}
