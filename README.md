# RailPipe

[![CI](https://github.com/IamSRC12/railpipe/actions/workflows/ci.yml/badge.svg)](https://github.com/IamSRC12/railpipe/actions/workflows/ci.yml)
[![Latest Release](https://img.shields.io/github/v/release/IamSRC12/railpipe?style=flat-square)](https://github.com/IamSRC12/railpipe/releases/latest)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square)](LICENSE-MIT)

Open-source, zero-cloud, multi-path local file transfer protocol and cross-platform app (`Android ↔ Windows`, `Android ↔ Android`) that bonds **Direct Wi-Fi / LAN** and **USB (ADB multi-stream)** simultaneously.

- **[Download Latest Release (`v0.2.0`)](https://github.com/IamSRC12/railpipe/releases/latest)** · [Protocol Spec](docs/PROTOCOL.md) · [Changelog](CHANGELOG.md) · Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE)

## Screenshots

| Windows Desktop v3 (live capture) | Android Transfer v3 (UI preview) |
| :---: | :---: |
| ![RailPipe Windows Desktop v3](docs/screenshots/windows-desktop-v3.png) | ![RailPipe Android v3 Preview](docs/screenshots/android-send-preview.png) |

*Windows screenshot is a live DPI-aware capture of `railpipe-desktop.exe` (warm linen & forest-emerald default theme). Android image is a UI preview mirroring the v3 Compose theme with sample Phase 1 benchmark figures until real-device captures are added.*

## Installers (GitHub Releases)

- **Windows (Inno Setup, zero-UAC per-user install):** `RailPipe-Setup-0.2.0-x64.exe` — built from [packaging/windows/railpipe.iss](packaging/windows/railpipe.iss) (`PrivilegesRequired=lowest`, Start Menu & optional Desktop shortcut, optional `railpipe-bench.exe`, clean uninstaller, WebView2 check).
- **Android (APK, `arm64-v8a` + `armeabi-v7a`):** `RailPipe-0.2.0-android.apk`.

## Architecture (Zero-Firewall-Popup Rule)

Windows Firewall silently drops unsolicited inbound connections from unfamiliar networks. RailPipe avoids admin elevation and firewall prompts entirely by making **Android always host** the TCP listener and **Windows always connect outbound** across both links:

```mermaid
flowchart LR
  subgraph Win["Windows Desktop (Tauri v2 + railpipe-core)"]
    Q["Shared Work Queue\n& Adaptive Scheduler"]
    LA["Lane A (< 4 MiB / Low Entropy)\nSuperBlock + Zstd / LZ4"]
    LB["Lane B (≥ 4 MiB High Entropy)\nLazy 1 MiB Reader (24 MiB Cap)"]
    Q --> LA
    Q --> LB
  end

  subgraph And["Android Device (Compose + railpipe-ffi)"]
    HOST["TcpListenerHost :47200\nUDP Beacon :47201"]
    RING["Decoupled Storage Ring\n(24 MiB Byte Budget)"]
    META[".part.meta Resume Bitset\n(~1.25 KB / 10 GiB)"]
    HOST --> RING --> META
  end

  LA -- "Direct Wi-Fi / LAN TCP\n(outbound only)" --> HOST
  LB -- "USB ADB forward\nATTACH_PIPE HMAC" --> HOST
```

**v0.2.0 Direction Support:** `Windows → Android` and `Android → Android` are fully implemented. `Android → Windows` receiving remains on the roadmap (Windows desktop stays outbound-only to avoid inbound firewall popups).

### Core Protocol Highlights
- **34-byte exact binary framing overhead:** `18 B` header (`"RPIP"` magic, type, flags, file ID, chunk index, payload len) + `16 B` truncated BLAKE3 integrity tag.
- **Bounded memory streaming:** Lane B chunks (`1 MiB`) are read lazily from disk / detached `RawFd` under a `24 MiB` in-flight byte budget — sending 5–10 GB videos does not load the file into RAM.
- **Two-lane payload engine:**
  - **Lane A** (`< 4 MiB` or 3-point Shannon entropy `< 7.2` bits/byte): packed into `4 MiB` virtual super-blocks and compressed in parallel (`LZ4` on fast Wi-Fi 5 / USB links ≥ 20 MB/s, `Zstd` level 1–3 on slower 2.4 GHz links, auto-derived from active pipe kinds or recent Speed Test).
  - **Lane B** (`≥ 4 MiB` incompressible): bypasses compression, uniform `1 MiB` lazy chunks.
  - **Zero-byte dedup:** identical full-file BLAKE3 matches are skipped with `0` payload bytes.
  - **FastCDC wire delta (v0.2 roadmap):** rolling-hash module is implemented and unit-benchmarked offline; over-the-wire `DeltaRequest`/`DeltaResponse` negotiation is planned for v0.2.
- **Built-in Speed Test (`0x14`–`0x16`):** zero-disk `512 KiB` reused RAM bursts measuring per-pipe and concurrent bonded throughput with 1/5/10 GB ETA estimates.
- **Compact resume sidecar:** `.part.meta` bitset uses **~1.25 KB per 10 GiB file** (`10,240` chunks at `1 MiB`), flushed atomically every `32 MiB`, on pause/disconnect, and in Android 15+ `Service.onTimeout()`.
- **Security modes:** Direct AP defaults to encryption OFF (WPA2/WPA3 + 256-bit QR secret for `ATTACH_PIPE` HMAC-SHA256, toggleable); Shared LAN defaults to ON (`X25519 + HKDF-SHA256 + ChaCha20-Poly1305`).

## Honest, Physics-Grounded Performance Model

Raw wire throughput is bounded by physical link limits (radio contention, USB 2.0 half-duplex 480 Mbps signaling, ADB framing, and flash I/O). Compression and delta reuse only increase **Effective MB/s** on compressible or partially modified data — never on already-compressed media (`.mp4`, `.zip`, `.jpg`).

| Link / Transport | Physical Signaling | Realistic Raw Wire Ceiling | Typical Effective MB/s (Incompressible Media) | Typical Effective MB/s (Code / Logs / Delta) |
| :--- | :--- | :--- | :--- | :--- |
| **2.4 GHz Wi-Fi (802.11n/ax)** | 72–286 Mbps PHY | ~8–22 MB/s | ~8–22 MB/s | ~18–80+ MB/s |
| **5 GHz Wi-Fi (802.11ac/ax)** | 433–1200 Mbps PHY | ~30–85 MB/s | ~30–85 MB/s | ~65–250+ MB/s |
| **USB 2.0 (ADB forward)** | 480 Mbps half-duplex | ~28–38 MB/s | ~28–36 MB/s | ~60–140+ MB/s |
| **USB 3.x (ADB / TCP)** | 5–10 Gbps PHY | ~120–350+ MB/s (flash/ADB bound) | ~120–300 MB/s | ~200–500+ MB/s |
| **Bonded 2.4 GHz + USB 2.0** | Combined real links | ~36–58 MB/s | **~34–50 MB/s** | ~80–200+ MB/s |

*Values above are real-world expectations, not PHY-rate marketing numbers. Run `scripts/bench-real-device.ps1` with `iperf3` to measure your exact hardware ceiling.*

## Verified Benchmark Results (`railpipe-bench` v0.2.0)

Run locally on Windows (release build, real loopback kernel TCP sockets, shaped to 2.4 GHz Wi-Fi 6 + USB 2.0 ADB caps):

```powershell
cargo run --release -p railpipe-bench -- all --large-mb 96 --small-count 5000
cargo run --release -p railpipe-bench -- mem-check --size-mb 1024
```

| Benchmark | Workload | Measured Result | Integrity |
| :--- | :--- | :--- | :---: |
| **`[1]` Large Stream** | 96 MiB dual real TCP (`wifi-2.4ghz` + `usb-2.0-adb`) | **`wire=35.30 MB/s` · `eff=34.93 MB/s`** (`2748 ms`, `usb` 57 MiB `win=16` + `wifi` 40 MiB `win=4`, `tail_wins=1`, `dup_discard=1`) | `BLAKE3=true` |
| **`[2]` Small-File Storm** | 5,000 tiny code files | `raw=4,747,964 B` → `wire=1,133,286 B` (**`4.19x` compression ratio**), `dedup_skipped=5000/5000`, offline FastCDC delta reuse `88.0%` (`11816 ms`) | `fidelity=true` |
| **`[3]` Failover** | 48 MiB, pipe #2 severed mid-transfer | `requeued=1`, `eff=15.97 MB/s` (`3005 ms`, `zero_restart=true`) | `BLAKE3=true` |
| **`[4]` Hot-Plug** | 48 MiB, `ATTACH_PIPE` HMAC mid-transfer | `pipe_id=2`, `eff=28.54 MB/s` (`1682 ms`) | `BLAKE3=true` |
| **`[5]` 1 GiB Bounded-RAM** | 1024 MiB single-process sender + receiver | **`173.1 MB/s`** (`5914 ms`, `~15.2 MB` peak working set) | `BLAKE3=true` |

- **Rust Workspace Tests:** `26 passed, 0 failed` (`railpipe-proto`: 9, `railpipe-core`: 17) + `3 passed` desktop WLAN tests
- **Protocol Overhead:** `34 B` exact frame overhead (`18 B` header + `16 B` BLAKE3 tag); `.part.meta` bitset `~1.25 KB` per `10 GiB` file.

## Quick Start

### Interactive Launcher (Windows)
Double-click `scripts\start.bat` or run it from a terminal:
```bat
scripts\start.bat
```
Menu options: `[1] Preflight Check`, `[2] Run Core Benchmarks`, `[3] Launch Windows App (Dev)`, `[4] Build & ADB-Install Android APK (Rebuilds Rust .so)`, `[5] Run Full Test Suite`, `[6] Install iperf3 (WinGet)`, `[7] Build Windows Release App`, `[Q] Quit`.

### Manual Commands

**1. Preflight environment audit**
```powershell
powershell -ExecutionPolicy Bypass -File scripts\preflight.ps1
```

**2. Run Rust tests & benchmarks**
```powershell
cargo test -p railpipe-proto -p railpipe-core
cargo run --release -p railpipe-bench -- all --large-mb 96 --small-count 5000
```

**3. Windows Desktop App (Tauri v2)**
```powershell
cd desktop
npm install
npx tauri dev
```

**4. Android Native Libraries & Debug APK**
```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-android-libs.ps1
cd android
.\gradlew.bat assembleDebug
adb install -r app\build\outputs\apk\debug\app-debug.apk
```

**5. Real-Device Benchmark Comparison**
```powershell
powershell -ExecutionPolicy Bypass -File scripts\bench-real-device.ps1 -SizeMb 64 -WifiHostIp <phone-ip>
```

## Real-Device Smoke-Test Checklist (2.4 GHz Wi-Fi 6 + USB 2.0)

- [ ] **Preflight green:** `scripts\preflight.ps1` reports Rust, Android targets, `cargo-ndk`, MSVC, WebView2, Node, JDK 17+, SDK/NDK, and `adb` as `OK`.
- [ ] **ADB connection:** `adb devices` lists target phone as `device` (not `unauthorized` or `offline`).
- [ ] **Direct AP host:** Android starts TCP `:47200` and Wi-Fi Direct AP (attempts 5 GHz, cleanly falls back to 2.4 GHz if unsupported) and renders QR pairing URI.
- [ ] **Zero-firewall popup:** Windows connects outbound to Android over Wi-Fi and `adb forward` with **no** UAC prompt and **no** Windows Firewall dialog.
- [ ] **Dual-pipe bonding:** Send a `100+ MiB` incompressible video; verify both Wi-Fi (`win=2..4`) and USB 2.0 ADB (`win=8..16`) carry bytes simultaneously and output matches BLAKE3.
- [ ] **Mid-transfer hot-plug:** Start transfer on Wi-Fi only, plug in USB 2.0 cable mid-flight, trigger **Attach USB Mid-Transfer**, verify `ATTACH_PIPE` attaches without dropping the session.
- [ ] **Mid-transfer failover:** Unplug USB cable during a transfer; confirm surviving Wi-Fi pipe requeues unconfirmed chunks and finishes with zero restart of committed chunks.
- [ ] **Small-file storm & dedup:** Send a code folder with thousands of small files; re-send the same folder and confirm zero-byte dedup skips all unchanged files.
- [ ] **Pause / Resume & Android 15 timeout:** Pause mid-transfer (or kill/timeout FGS); verify `.part.meta` flushes cleanly and resume finishes without re-sending committed chunks.
- [ ] **Split-APK install:** Transfer a `.apk` or `.apks`/`.xapk` bundle and trigger Android's streaming `PackageInstaller` flow.
- [ ] **Real-device baseline:** Record `railpipe-bench` vs `adb push`/`adb pull` (and `iperf3` if available) via `scripts\bench-real-device.ps1`.

## Repository Layout

- `crates/railpipe-proto` — Wire frame format, constants, messages, pairing URI, `.part.meta` sidecar
- `crates/railpipe-core` — Scheduler, two-lane engine, FastCDC delta, compression, crypto, TCP/ADB transports
- `crates/railpipe-ffi` — UniFFI bindings (`cdylib`) for Android Kotlin
- `crates/railpipe-bench` — Real-TCP benchmark & fault-injection harness
- `desktop/` — Windows Tauri v2 + React + TypeScript desktop app
- `android/` — Kotlin Jetpack Compose Android app
- `scripts/` — Preflight, Android NDK build, real-device benchmark, and code snapshot scripts
- `docs/PROTOCOL.md` — Wire protocol specification (v1)

## License

Dual-licensed under either of:
- [Apache License, Version 2.0](LICENSE-APACHE)
- [MIT License](LICENSE-MIT)

at your option.
