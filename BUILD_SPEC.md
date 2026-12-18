# OpenKVM — Local Coding Agent Build Specification (Cursor / Claude Code)

Use this specification directly inside **Cursor** or **Claude Code** after unzipping `openkvm-v0.2.0.zip`. Work strictly one milestone at a time, running the verification command before advancing.

---

## Prompt to Paste into Cursor / Claude Code

> You are the lead systems engineer building **OpenKVM**, a clean-room, open-core software KVM in Rust + Tauri v2 (dual-licensed MIT OR Apache-2.0 for core crates; proprietary crates in a separate private repo for Pro features). Never copy GPL code from Input Leap, Barrier, Synergy, or Lan Mouse. Execute the milestones in `BUILD_SPEC.md` sequentially. After every milestone, run all verification commands and report exact compiler/test output and measured latency numbers before moving on.

---

## Milestone 1: Compile, Test & Benchmark the Core Transport

**Goal:** Verify the Rust workspace compiles cleanly on your host OS and measure real Wi-Fi/LAN latency between two machines.

### Tasks
1. Fix any compiler warnings or crate version API mismatches in `crates/openkvm-proto`, `crates/openkvm-net`, `crates/openkvm-input`, and `crates/openkvm-cli`.
2. Add an end-to-end loopback integration test in `crates/openkvm-net/tests/quic_loopback.rs` that binds `QuicServer` on `127.0.0.1:0`, connects `QuicClient` with exact SHA-256 fingerprint pinning, verifies a mismatched pin is rejected, and verifies both datagram (`MouseDelta`) and stream (`KeyEvent`) round-trips.
3. Run `openkvm bench --count 500` across two real machines on Wi-Fi and record `min / p50 / p95 / p99 / max` RTT for QUIC datagrams vs. QUIC streams.

### Verification Commands
```bash
cargo test --workspace --exclude openkvm-desktop
cargo build --release -p openkvm-cli
```

---

## Milestone 2: True OS-Native Cursor Trapping & Screen-Edge Switching

**Goal:** Replace passive `rdev::listen` forwarding with true exclusive host input grabbing when focus switches to a remote machine, preventing local clicks/typing on the host while controlling the client.

### Tasks
1. **Windows (`crates/openkvm-input/src/platform/windows.rs`):**
   - Implement `NativeInputGrabber` using `windows-sys` (`SetWindowsHookExW` with `WH_MOUSE_LL` and `WH_KEYBOARD_LL`).
   - When `EdgeStateMachine::focus == FocusTarget::Remote`, swallow local events (return `1`), compute raw mouse deltas, warp cursor to center to avoid edge clamping, and send `MouseDelta` / `KeyEvent` over QUIC.
   - Add a panic/disconnect failsafe hotkey (`Ctrl+Alt+Backspace` or `ScrollLock`) that immediately releases the grab and sends `ReleaseAllModifiers`.
2. **macOS (`crates/openkvm-input/src/platform/macos.rs`):**
   - Implement `NativeInputGrabber` using `CGEventTapCreate` + `CGAssociateMouseAndMouseCursorPosition(false)` + `CGDisplayHideCursor`.
   - Detect missing Accessibility / Input Monitoring permissions on startup and surface an actionable error message to the UI.
3. **Linux (`crates/openkvm-input/src/platform/linux.rs`):**
   - Support X11 (`XGrabPointer` / `XGrabKeyboard`) first; add Wayland `ashpd` (`InputCapture` / `RemoteDesktop` portal) + `reis` (`libei`) in a dedicated `wayland.rs` module.
4. **Cross-OS Key Mapping (`crates/openkvm-proto`):**
   - Standardize on USB HID Usage IDs on the wire so Windows virtual keys, macOS virtual keycodes, and Linux evdev codes translate cleanly across mixed OS pairs (Windows ↔ macOS).

### Verification
- Crossing the configured monitor edge smoothly hides the host cursor, warps the client cursor to the matching normalized height/width, and blocks accidental clicks on the host.
- Disconnecting the client or pressing the failsafe hotkey restores local host control immediately with zero stuck modifier keys.

---

## Milestone 3: Wire the Tauri v2 Desktop App to Live Core Sessions

**Goal:** Connect the `apps/desktop` React/Tailwind UI to real running `openkvm-net` / `openkvm-input` background tasks with system tray minimization.

### Tasks
1. Wire `start_host`, `start_client`, and `stop_service` in `apps/desktop/src-tauri/src/lib.rs` to spawn and cancel real Tokio tasks (reusing shared library functions refactored out of `openkvm-cli`).
2. Emit live Tauri events (`openkvm://telemetry`) every 1s with current RTT (ms), active focus target (`Local` / `Remote`), and connected peer count.
3. Add a native system tray icon with **Show Window**, **Toggle Sharing**, and **Quit** menu items; hide the window on close so idle RAM stays minimal.
4. Persist user layout, paired SHA-256 fingerprints, and preferences in the OS app config directory (`directories` crate).

### Verification Commands
```bash
cd apps/desktop
npm install
npm run build
npm run tauri build
```

---

## Milestone 4: Commercial Readiness & Open-Core Pro Boundary

**Goal:** Prepare for signed distribution and clean monetization without violating open-source licenses.

### Tasks
1. **License Boundary:** Keep `openkvm-proto`, `openkvm-net`, `openkvm-input`, and `openkvm-cli` under **MIT OR Apache-2.0**. Define a clean Rust trait (`ProExtension`) so paid features (drag-and-drop QUIC file transfer, multi-desk profiles, clipboard history, encrypted relay) compile from a private repository/crate.
2. **Windows Elevated / Lock-Screen Support:** Package an optional Windows Service (`openkvm-svc`) running as `SYSTEM` that communicates with the user-session tray app over a secured Named Pipe so UAC prompts and the lock screen remain controllable.
3. **Code Signing & Notarization (GitHub Actions `release.yml`):**
   - **macOS:** Configure `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, and `APPLE_TEAM_ID` secrets for Developer ID signing + Apple notarization.
   - **Windows:** Configure Azure Trusted Signing or an EV Code Signing certificate for `.msi` / `.nsis` installers.
   - **Auto-updater:** Enable `tauri-plugin-updater` with signed release manifests.
