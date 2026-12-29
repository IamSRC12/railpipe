# RailPipe Repository Guidelines (`AGENT.md`)

- **Private GitHub Repository:** `https://github.com/IamSRC12/railpipe` (private).
- **Mandatory Sync Rule:** Whenever any code, config, doc, packaging, or screenshot change is made in this repo, commit with a clear conventional commit message and `git push` to `origin main` (use `scripts/sync-github.ps1` if desired).
- **Zero-Cloud & Hard Quality Rules:** Zero stubs, zero mock transports, zero `todo!()` placeholders. Never commit secrets, `*.jks`, `*.keystore`, `keystore.properties`, `local.properties`, `target/`, `node_modules/`, or `build/`.
- **Release Packaging:**
  - Windows installer: `packaging/windows/railpipe.iss` → `dist-releases/RailPipe-Setup-<ver>-x64.exe` (Inno Setup 6, `PrivilegesRequired=lowest`, zero UAC).
  - Android signed APK: `android/` → `dist-releases/RailPipe-<ver>-android.apk` (R8 minified, UniFFI/JNA keep rules, `arm64-v8a` + `armeabi-v7a`).
  - Upload packaged binaries to GitHub Releases (`gh release create` / `gh release upload`).
