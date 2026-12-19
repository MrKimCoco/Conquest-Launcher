<p align="center">
  <img src="ui/assets/server-icon.png" alt="Conquest Launcher" width="96" />
</p>

<h1 align="center">Conquest Launcher</h1>

<p align="center">
  High performance Rust and Tauri 2 desktop launcher for Minecraft Java Edition and Horizon Rust Edition.
</p>

## Highlights

- **Dual Engine Support:** Launch vanilla, Fabric, Forge, NeoForge and Quilt Java profiles alongside native **Horizon Rust Edition** nightly builds with automatic Official `.minecraft` resource hooking.
- **High Speed Parallel Downloader:** 8 stream HTTP Range chunked downloads with HTTP/2 multiplexing, live throughput readouts and SHA verified integrity checks.
- **Unified Workshop:** Browse and install mods, modpacks, resource packs, shaders, data packs and worlds from Modrinth and CurseForge with live synchronized install state between the catalog and detail views.
- **Signature Play Stage:**
  - Magnetic vertical profile rail along the left edge with dynamic peak curvature on hover, wheel scrolling and configurable hold to launch.
  - Active Launch Profile card with emerald launch energy wave and 3D flip into a live session timer, real time mini console and instant controls.
  - Circular 7 day playtime radial chart with interactive day breakdown.
  - Auto hiding bottom navigation dock that springs upward on hover.
- **Custom Wallpapers and Parallax:** Built in Conquest static and animated GIF wallpaper presets, custom PNG, JPG, WebP and GIF upload up to 25 MB, automatic quality scaling, darkness and softness sliders, and GPU mouse tracking parallax.
- **Cloud Friends:** MongoDB Atlas backed friend requests, live online presence and one click server joining through the bundled Cloudflare Worker.
- **Automatic Updates:** Bottom left update card with hands free automatic background download and installer launch when automatic updates are enabled.

## Project Structure

- `src-tauri/` — Rust backend, process manager, parallel downloader, Horizon Rust runtime bridge, SQLite storage and Tauri IPC commands.
- `ui/` — Frontend stage, themes, 8 locale translations, custom icons and built in Conquest wallpaper presets.
- `social-worker/` — Cloudflare Worker bridging Conquest Launcher to MongoDB Atlas for cloud friends and presence.

## Local Development

```powershell
npm install
npx tauri dev
```

## Production Build

```powershell
cd src-tauri
cargo test --quiet
cd ..
npx tauri build
```

Built artifacts are emitted to `src-tauri/target/release/conquest-launcher.exe` and `src-tauri/target/release/bundle/nsis/`.

## Windows Compatibility

A single unified **`ConquestLauncher-<version>.exe`** (and `-setup.exe`) supports **Windows 7 SP1, Windows 8, Windows 10, and Windows 11 (x64)** — built with Rust `x86_64-win7-windows-msvc`, static CRT, `ole32.dll` COM bindings, and `YY-Thunks` so zero Windows 8+/10+/UCRT imports are required. `src-tauri/Cargo.toml` and `Cargo.lock` remain compatible with Rust stable for easy rollback.

- **WebView2 Runtime Requirement:** Windows 10 and 11 include WebView2. Windows 7 SP1 requires **Microsoft Edge WebView2 Runtime v109 (`109.0.1518.140`)**, the final release supporting Windows 7. Install the offline **WebView2 Evergreen Standalone Installer v109 (x64)** or extract the **WebView2 Fixed Version Runtime v109 (x64)** into a `WebView2` folder next to `ConquestLauncher-<version>.exe` (or set `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER`).
- **Horizon Rust on Windows 7:** On Windows 7 and 8, Conquest Launcher checks `MrKimCoco/horizon-win7` for a compatible Windows 7 build first. When only upstream Windows 10+ builds are available, it prevents cryptic `ProcessPrng` loader errors and guides users to `VxKex-NEXT` or standard Minecraft Java profiles with G1GC.
- **Local Unified Windows Build and PE Import Verification:**

```powershell
rustup toolchain install nightly-2026-12-17 --component rust-src
./scripts/build-win7.ps1 -NightlyToolchain nightly-2026-12-17
python scripts/verify_win7_pe.py dist-artifacts/ConquestLauncher-3.2.2.exe --verbose
```
