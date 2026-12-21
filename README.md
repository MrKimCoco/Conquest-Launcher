<p align="center">
  <img src="ui/assets/conquest_title.png" alt="Conquest Launcher" width="320" />
</p>

<h1 align="center">Conquest Launcher</h1>

<p align="center">
  Fast Rust and Tauri 2 desktop launcher for Minecraft Java Edition and Horizon Rust Edition.
</p>

<p align="center">
  <a href="https://github.com/MrKimCoco/Conquest-Launcher/releases/latest">Latest Release</a> ·
  <a href="https://www.conquestmc.top">Website</a>
</p>

<p align="center">
  <img src="banners/conquest-launcher-banner-0-hero.png" alt="Conquest Launcher Overview" width="100%" />
</p>

## Showcase

<p align="center">
  <img src="banners/conquest-launcher-banner-1-wardrobe.png" alt="Conquest Launcher 3D Wardrobe" width="100%" />
</p>

<p align="center">
  <img src="banners/conquest-launcher-banner-2-workshop.png" alt="Conquest Launcher Workshop" width="100%" />
</p>

<p align="center">
  <img src="banners/conquest-launcher-banner-3-horizon.png" alt="Conquest Launcher Horizon Rust" width="100%" />
</p>

<p align="center">
  <img src="banners/conquest-launcher-banner-4-capes.png" alt="Conquest Launcher Official Capes" width="100%" />
</p>

## Downloads

Prebuilt binaries for every desktop platform are published on the [GitHub Releases](https://github.com/MrKimCoco/Conquest-Launcher/releases/latest) page alongside `SHA256SUMS.txt`:

| Platform | Package | Notes |
| --- | --- | --- |
| Windows 7 SP1 to Windows 11 x64 | `ConquestLauncher-3.2.8.exe` and `-setup.exe` | Single unified binary verified for Windows 7 through Windows 11 |
| macOS Apple Silicon and Intel | `ConquestLauncher-3.2.8-macos-universal.dmg` | Universal binary bundle |
| Linux x64 | `ConquestLauncher-3.2.8-linux-x64.AppImage` and `.deb` | Portable AppImage and Debian package |

## Features

- **Dual Engine Support:** Run Vanilla, Fabric, Forge, NeoForge and Quilt Java profiles alongside native **Horizon Rust Edition** nightly builds with automatic official `.minecraft` resource detection.
- **Parallel Download Engine:** Multi-stream HTTP Range chunked downloads with HTTP/2 multiplexing, live speed indicators and SHA integrity verification.
- **Unified Workshop:** Search, inspect and install mods, modpacks, resource packs, shaders, data packs and worlds from Modrinth and CurseForge with synchronized install state, full-screen gallery zoom, sliding pagination and animated grid to list switching.
- **Play Command Stage:**
  - Side-expanding profile panels with instant emerald launch wave and 3D flip into a live session timer, mini console and quick stop controls.
  - Magnetic vertical profile rail along the left edge with dynamic hover curvature, smooth wheel scrolling and configurable hold to launch.
  - Interactive 7 day playtime donut, playtime streak flame, unlockable badges and live hourly weather sky scrubber.
  - Direct **Recent Worlds** launch straight into saved worlds from the Play view.
  - **Minecraft Patch Notes** drill-down treemap with cover artwork.
  - Auto-hiding bottom navigation dock that springs upward on hover.
- **3D Voxel Lobby Wardrobe:** Full-bleed real-time 3D snowy night cabin clearing with falling snow, warm glowing lanterns, floating player nametag, smooth camera zoom on Capes, 360 degree rotation, non-destructive live preview and explicit Save for Minecraft skins and official capes.
- **Lightweight Utilities:**
  - Zero-RAM external Spotify hook that displays live track playback from Spotify Desktop or Web with quick titlebar media controls.
  - Ultra-light memory footprint with automatic WebGL disposal, lazy-loaded 3D Studio assets and hardware-tiered JVM tuning for faster modpack startup.
  - Global `Ctrl K` search across profiles, saved worlds, settings, Modrinth and CurseForge.
  - Fast account switcher supporting Microsoft and offline accounts.
- **Lightweight Backgrounds:** Crisp Obsidian-Prism ASCII matrix and minimalist grid stages plus custom PNG, JPG, WebP and GIF upload with darkness, softness and optional parallax controls.
- **Social and Rich Presence:** Built-in friend requests, live online status, quick server join and Discord Rich Presence.
- **Automatic In-Place Updates:** Built-in update card that downloads, verifies and applies new releases cleanly in place.

## Project Structure

- `src-tauri/`: Rust backend covering process management, parallel downloader, Horizon Rust bridge, Java runtime provisioning, SQLite storage and Tauri IPC commands.
- `ui/`: Frontend interface, themes, 8 locale translations, interactive animations and custom assets.
- `scripts/`: Build and verification helpers for unified Windows packaging.

## Local Development

```powershell
npm install
npx tauri dev
```

## Production Build

```powershell
cd src-tauri
cargo test --locked --quiet
cd ..
npx tauri build
```

Built binaries are written to `src-tauri/target/release/` and installer bundles to `src-tauri/target/release/bundle/`.

## Windows 7 to Windows 11 Compatibility

A single unified `ConquestLauncher-<version>.exe` and `-setup.exe` supports **Windows 7 SP1, Windows 8, Windows 10 and Windows 11 x64**. It is compiled with Rust `x86_64-win7-windows-msvc`, static CRT, `ole32.dll` COM bindings and `YY-Thunks` so no Windows 8 or Windows 10 exclusive API imports remain.

- **WebView2 Runtime:** Windows 10 and 11 include WebView2 out of the box. Windows 7 SP1 requires **Microsoft Edge WebView2 Runtime v109**, either via the offline Evergreen Standalone Installer v109 x64 or by extracting the Fixed Version Runtime v109 x64 into a `WebView2` folder beside the launcher executable.
- **Horizon Rust on Windows 7:** On Windows 7 and 8, Conquest Launcher automatically prioritizes Windows 7 compatible Horizon builds and guides users cleanly whenever an upstream build requires a newer OS.
- **Local Unified Windows Build and Verification:**

```powershell
rustup toolchain install nightly-2026-12-17 --component rust-src
./scripts/build-win7.ps1 -NightlyToolchain nightly-2026-12-17
python scripts/verify_win7_pe.py dist-artifacts/ConquestLauncher-3.2.8.exe --verbose
```
