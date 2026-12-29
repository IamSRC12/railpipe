# Changelog

All notable changes to **RailPipe** are documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/).

## [0.2.0] - 2026-12-29

### Added
- Tag-triggered GitHub Actions release workflow publishing Windows Inno Setup installer, standalone `railpipe-desktop.exe`, Android APK, and `SHA256SUMS.txt`.
- Expanded Rust unit test suite (`26 passed`: framing edge cases, LZ4/Zstd incompressible/corrupt/batch round-trips, ring-buffer capacity & ordering).
- Weekly Dependabot updates across Cargo, npm, Gradle, and GitHub Actions.

### Changed
- Honesty & hardening pass: lazy bounded-RAM streaming (`~15.2 MB` peak working set under `24 MiB` budget), real Zstd/LZ4 compression selection, and refreshed v2/v3 UI.
- Moved `start.bat` to `scripts/start.bat` and untracked local scratch notes (`code.txt`, `AGENT.md`).

## [0.1.0] - 2026-12-29

### Added
- Initial release of RailPipe cross-platform multi-path file transfer (`Windows ↔ Android` Wi-Fi/LAN + USB ADB bonding).
- Wire protocol spec (`docs/PROTOCOL.md`), 34-byte BLAKE3-framed binary format, `.part.meta` resume sidecars, and UniFFI Kotlin bindings.
- Inno Setup Windows installer (`RailPipe-Setup-0.1.0-x64.exe`) and Android APK (`RailPipe-0.1.0-android.apk`).
