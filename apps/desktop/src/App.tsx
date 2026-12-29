import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Monitor,
  Wifi,
  ShieldCheck,
  RefreshCw,
  Clipboard,
  ArrowLeftRight,
  Activity,
  Copy,
  Check,
} from "lucide-react";

type Edge = "left" | "right" | "top" | "bottom";
type Mode = "host" | "client";

interface PeerInfo {
  name: string;
  address: string;
  port: number;
  fingerprint: string;
}

interface DaemonStatus {
  running: boolean;
  mode: Mode;
  edge: Edge;
  fingerprint: string;
  clipboard_sync: boolean;
  connected_peers: number;
}

const EDGE_POSITIONS: Record<Edge, { col: number; row: number; label: string }> = {
  top: { col: 2, row: 1, label: "Top" },
  left: { col: 1, row: 2, label: "Left" },
  right: { col: 3, row: 2, label: "Right" },
  bottom: { col: 2, row: 3, label: "Bottom" },
};

function formatHostAddr(address: string, port: number): string {
  const host = address.includes(":") && !address.startsWith("[") ? `[${address}]` : address;
  return `${host}:${port}`;
}

export default function App() {
  const [status, setStatus] = useState<DaemonStatus>({
    running: false,
    mode: "host",
    edge: "right",
    fingerprint: "Initializing...",
    clipboard_sync: true,
    connected_peers: 0,
  });
  const [peers, setPeers] = useState<PeerInfo[]>([]);
  const [scanning, setScanning] = useState(false);
  const [hostAddr, setHostAddr] = useState("192.168.1.10:24800");
  const [pinInput, setPinInput] = useState("");
  const [notice, setNotice] = useState<string | null>(null);
  const [copiedFp, setCopiedFp] = useState(false);

  useEffect(() => {
    invoke<DaemonStatus>("get_status")
      .then(setStatus)
      .catch((e) => {
        if ("__TAURI_INTERNALS__" in window) {
          setNotice(`Failed to read daemon status: ${String(e)}`);
        }
      });
  }, []);

  async function handleDiscover() {
    setScanning(true);
    setNotice(null);
    try {
      const found = await invoke<PeerInfo[]>("discover_peers");
      setPeers(found);
      if (found.length === 0) setNotice("No OpenKVM hosts found on LAN.");
    } catch (e) {
      setNotice(`Discovery error: ${String(e)}`);
    } finally {
      setScanning(false);
    }
  }

  async function handleToggleService() {
    setNotice(null);
    try {
      if (status.running) {
        const next = await invoke<DaemonStatus>("stop_service");
        setStatus(next);
      } else if (status.mode === "host") {
        const next = await invoke<DaemonStatus>("start_host", {
          bind: "0.0.0.0:24800",
          edge: status.edge,
        });
        setStatus(next);
      } else {
        const trimmedAddr = hostAddr.trim();
        if (!trimmedAddr) {
          setNotice("Enter a host IP:Port before connecting.");
          return;
        }
        const trimmedPin = pinInput.trim();
        const next = await invoke<DaemonStatus>("start_client", {
          connect: trimmedAddr,
          pin: trimmedPin || null,
        });
        setStatus(next);
      }
    } catch (e) {
      setNotice(String(e));
    }
  }

  async function handleEdgeSelect(edge: Edge) {
    const prev = status.edge;
    setNotice(null);
    setStatus((s) => ({ ...s, edge }));
    try {
      const next = await invoke<DaemonStatus>("update_edge", { edge });
      setStatus(next);
    } catch (e) {
      if ("__TAURI_INTERNALS__" in window) {
        setStatus((s) => ({ ...s, edge: prev }));
        setNotice(`Failed to update edge: ${String(e)}`);
      }
    }
  }

  async function handleClipboardToggle(enabled: boolean) {
    const prev = status.clipboard_sync;
    setNotice(null);
    setStatus((s) => ({ ...s, clipboard_sync: enabled }));
    try {
      const next = await invoke<DaemonStatus>("set_clipboard_sync", { enabled });
      setStatus(next);
    } catch (e) {
      if ("__TAURI_INTERNALS__" in window) {
        setStatus((s) => ({ ...s, clipboard_sync: prev }));
        setNotice(`Failed to update clipboard setting: ${String(e)}`);
      }
    }
  }

  async function handleCopyFingerprint() {
    if (!navigator.clipboard) {
      setNotice("Clipboard API unavailable in this environment.");
      return;
    }
    try {
      await navigator.clipboard.writeText(status.fingerprint);
      setCopiedFp(true);
      window.setTimeout(() => setCopiedFp(false), 1500);
    } catch (e) {
      setNotice(`Failed to copy fingerprint: ${String(e)}`);
    }
  }

  return (
    <div className="min-h-screen bg-surface-950 p-6 text-slate-100">
      <header className="mb-6 flex items-center justify-between border-b border-slate-800 pb-4">
        <div className="flex items-center gap-3">
          <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-sky-500/15 text-sky-400 ring-1 ring-sky-500/30">
            <ArrowLeftRight className="h-5 w-5" />
          </div>
          <div>
            <h1 className="text-lg font-semibold tracking-tight">OpenKVM</h1>
            <p className="text-xs text-slate-400">QUIC TLS 1.3 Software KVM</p>
          </div>
        </div>

        <div className="flex items-center gap-3">
          <span
            className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-xs font-medium ${
              status.running
                ? "bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-500/30"
                : "bg-slate-800 text-slate-400"
            }`}
          >
            <Activity className="h-3.5 w-3.5" />
            {status.running
              ? `Active (${status.connected_peers} peer${status.connected_peers === 1 ? "" : "s"})`
              : "Idle"}
          </span>
          <button
            onClick={handleToggleService}
            className={`rounded-lg px-4 py-2 text-sm font-medium transition ${
              status.running
                ? "bg-rose-500/20 text-rose-300 hover:bg-rose-500/30"
                : "bg-sky-500 text-slate-950 hover:bg-sky-400"
            }`}
          >
            {status.running ? "Stop" : status.mode === "host" ? "Start Host" : "Connect"}
          </button>
        </div>
      </header>

      {notice && (
        <div className="mb-4 rounded-lg border border-amber-500/30 bg-amber-500/10 px-4 py-2.5 text-xs text-amber-200">
          {notice}
        </div>
      )}

      <div className="grid gap-5 md:grid-cols-2">
        {/* Left column: Visual monitor layout */}
        <section className="rounded-2xl border border-slate-800 bg-surface-900 p-5">
          <div className="mb-4 flex items-center justify-between">
            <h2 className="text-sm font-semibold text-slate-200">Monitor Layout</h2>
            <div className="inline-flex rounded-lg bg-surface-950 p-1 text-xs">
              {(["host", "client"] as Mode[]).map((m) => (
                <button
                  key={m}
                  disabled={status.running}
                  onClick={() => setStatus((s) => ({ ...s, mode: m }))}
                  className={`rounded-md px-3 py-1 capitalize transition disabled:cursor-not-allowed disabled:opacity-50 ${
                    status.mode === m
                      ? "bg-slate-800 text-white"
                      : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  {m}
                </button>
              ))}
            </div>
          </div>

          <div className="grid grid-cols-3 grid-rows-3 gap-2 rounded-xl bg-surface-950 p-4">
            <div
              style={{ gridColumn: 2, gridRow: 2 }}
              className="flex flex-col items-center justify-center rounded-xl border-2 border-sky-500/70 bg-sky-500/10 p-4 text-center"
            >
              <Monitor className="mb-1 h-6 w-6 text-sky-400" />
              <span className="text-xs font-semibold">This PC</span>
              <span className="text-[10px] text-slate-400">Primary</span>
            </div>

            {(Object.keys(EDGE_POSITIONS) as Edge[]).map((edge) => {
              const pos = EDGE_POSITIONS[edge];
              const selected = status.edge === edge;
              return (
                <button
                  key={edge}
                  onClick={() => handleEdgeSelect(edge)}
                  style={{ gridColumn: pos.col, gridRow: pos.row }}
                  className={`flex flex-col items-center justify-center rounded-xl border border-dashed p-3 text-xs transition ${
                    selected
                      ? "border-emerald-400 bg-emerald-500/15 text-emerald-200"
                      : "border-slate-700 bg-surface-900/50 text-slate-400 hover:border-slate-500"
                  }`}
                >
                  <Monitor className="mb-1 h-4 w-4" />
                  <span>{selected ? "Remote" : pos.label}</span>
                </button>
              );
            })}
          </div>

          <label className="mt-4 flex cursor-pointer items-center justify-between rounded-xl bg-surface-950 px-4 py-3 text-xs">
            <span className="flex items-center gap-2 text-slate-300">
              <Clipboard className="h-4 w-4 text-sky-400" />
              Clipboard Sync
            </span>
            <input
              type="checkbox"
              checked={status.clipboard_sync}
              onChange={(e) => handleClipboardToggle(e.target.checked)}
              className="h-4 w-4 accent-sky-400"
            />
          </label>
        </section>

        {/* Right column: Pairing & LAN discovery */}
        <section className="flex flex-col gap-4 rounded-2xl border border-slate-800 bg-surface-900 p-5">
          <div>
            <div className="mb-2 flex items-center justify-between">
              <h2 className="flex items-center gap-2 text-sm font-semibold text-slate-200">
                <ShieldCheck className="h-4 w-4 text-emerald-400" />
                TLS 1.3 Pairing Fingerprint
              </h2>
              <button
                onClick={handleCopyFingerprint}
                className="inline-flex items-center gap-1 rounded-md bg-slate-800 px-2 py-1 text-[11px] text-slate-200 hover:bg-slate-700"
                title="Copy SHA-256 fingerprint"
              >
                {copiedFp ? <Check className="h-3 w-3 text-emerald-400" /> : <Copy className="h-3 w-3" />}
                {copiedFp ? "Copied" : "Copy"}
              </button>
            </div>
            <code className="block break-all rounded-xl bg-surface-950 p-3 font-mono text-[11px] text-sky-300">
              {status.fingerprint}
            </code>
          </div>

          {status.mode === "client" && (
            <div className="space-y-2.5">
              <input
                value={hostAddr}
                disabled={status.running}
                onChange={(e) => setHostAddr(e.target.value)}
                placeholder="Host IP:Port (e.g. 192.168.1.10:24800)"
                className="w-full rounded-lg border border-slate-700 bg-surface-950 px-3 py-2 text-xs text-slate-100 outline-none focus:border-sky-500 disabled:opacity-50"
              />
              <input
                value={pinInput}
                disabled={status.running}
                onChange={(e) => setPinInput(e.target.value)}
                placeholder="Host SHA-256 Fingerprint"
                className="w-full rounded-lg border border-slate-700 bg-surface-950 px-3 py-2 font-mono text-xs text-slate-100 outline-none focus:border-sky-500 disabled:opacity-50"
              />
            </div>
          )}

          <div className="flex-1">
            <div className="mb-2 flex items-center justify-between">
              <span className="flex items-center gap-1.5 text-xs font-semibold text-slate-300">
                <Wifi className="h-3.5 w-3.5 text-sky-400" />
                Nearby Hosts (mDNS)
              </span>
              <button
                onClick={handleDiscover}
                disabled={scanning}
                className="inline-flex items-center gap-1 rounded-md bg-slate-800 px-2.5 py-1 text-[11px] text-slate-200 hover:bg-slate-700 disabled:opacity-50"
              >
                <RefreshCw className={`h-3 w-3 ${scanning ? "animate-spin" : ""}`} />
                {scanning ? "Scanning..." : "Scan LAN"}
              </button>
            </div>

            <div className="space-y-2">
              {peers.length === 0 ? (
                <p className="rounded-xl bg-surface-950 p-3 text-xs text-slate-500">
                  Click Scan LAN to discover OpenKVM hosts automatically.
                </p>
              ) : (
                peers.map((p) => {
                  const formatted = formatHostAddr(p.address, p.port);
                  return (
                    <button
                      key={p.name}
                      disabled={status.running}
                      onClick={() => {
                        setStatus((s) => ({ ...s, mode: "client" }));
                        setHostAddr(formatted);
                        setPinInput(p.fingerprint);
                      }}
                      className="w-full rounded-xl border border-slate-800 bg-surface-950 p-3 text-left transition hover:border-sky-500/60 disabled:cursor-not-allowed disabled:opacity-50"
                    >
                      <div className="text-xs font-medium text-slate-100">{p.name}</div>
                      <div className="text-[11px] text-slate-400">{formatted}</div>
                    </button>
                  );
                })
              )}
            </div>
          </div>
        </section>
      </div>
    </div>
  );
}
