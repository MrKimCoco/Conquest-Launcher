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
