# OpenKVM (v0.2.0)

Clean-room, cross-platform software KVM written in **Rust** over **QUIC (TLS 1.3)** with a **Tauri v2 + React + Tailwind** desktop UI and automated cross-platform CI/CD.

## Repository Structure

```text
openkvm/
├── crates/
│   ├── openkvm-proto/       # Compact binary protocol (9-byte mouse deltas, normalized edge coords)
│   ├── openkvm-net/         # QUIC (quinn + rustls), SHA-256 fingerprint pinning, mDNS discovery
│   ├── openkvm-input/       # Edge state machine, OS capture/injection, platform hook modules, clipboard
│   └── openkvm-cli/         # Headless daemon, auto-reconnecting client, and Wi-Fi latency benchmarker
├── apps/
│   └── desktop/             # Tauri v2 + React + TypeScript + Tailwind sleek desktop UI + system tray
├── .github/workflows/       # Cross-platform CI (ci.yml) and installer release builds (release.yml)
└── BUILD_SPEC.md            # Step-by-step milestone spec for Cursor / Claude Code
```

## Quick Start (CLI Core)

```bash
cargo test --workspace --exclude openkvm-desktop
cargo build --release -p openkvm-cli

# Machine A (Host)
./target/release/openkvm server --bind 0.0.0.0:24800 --edge right

# Machine B (Benchmark real Wi-Fi latency first)
./target/release/openkvm bench --connect <HOST_IP>:24800 --pin <FINGERPRINT>

# Machine B (Connect with auto-reconnect)
./target/release/openkvm client --connect <HOST_IP>:24800 --pin <FINGERPRINT>
```

## Quick Start (Desktop UI)

```bash
cd apps/desktop
npm install
npm run tauri dev
```

## License

Dual-licensed under **MIT** or **Apache-2.0** at your option.
