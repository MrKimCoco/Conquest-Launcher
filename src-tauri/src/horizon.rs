use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha1::{Digest as Sha1Digest, Sha1};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::downloader::{
    compute_sha256_file, download_batch_cancellable, download_file_verified_cancellable,
    download_file_with_progress, is_cancelled, safe_join_rel, ByteProgressSpec, DownloadTask,
    ProgressCallback,
};
use crate::error::{AppResult, LauncherError};
use crate::gpu::{apply_gpu_env_vars, apply_windows_gpu_preference, resolve_effective_gpu_mode};
use crate::java::{install_adoptium_java, scan_system_javas};
use crate::models::{
    AccountRecord, AppSettings, DownloadProgressEvent, GameLogEvent, HorizonReleaseInfo,
    HorizonStatus, Instance, InstanceStatusEvent,
};
use crate::mojang::{
    ensure_client_and_assets, ensure_server_jar, file_ready_fast, maven_coord_to_rel_path,
    rules_match_current_os, VersionJson,
};
use crate::process::{LaunchTarget, LogCallback, ProcessManager, StatusCallback};
use crate::social::DiscordRpcManager;
use crate::storage::Storage;

pub const HORIZON_REPO: &str = "horizon-rust/horizon";
pub const HORIZON_WIN7_REPO: &str = "MrKimCoco/horizon-win7";
pub const HORIZON_WIN7_ASSET: &str = "horizon-windows-x64-win7.zip";
pub const HORIZON_SUPPORTED_MC: &str = "26.3";
pub const HORIZON_REQUIRED_JAVA: u32 = 25;
const HORIZON_RELEASES_CACHE_KEY: &str = "horizon_releases_list_v5";
const HORIZON_WIN7_RELEASES_CACHE_KEY: &str = "horizon_releases_win7_list_v1";

#[cfg(windows)]
pub const HORIZON_PREPARE_EXE: &str = "horizon-prepare.exe";
#[cfg(not(windows))]
pub const HORIZON_PREPARE_EXE: &str = "horizon-prepare";

#[cfg(windows)]
pub const HORIZON_CLIENT_EXE: &str = "horizon-client.exe";
#[cfg(not(windows))]
pub const HORIZON_CLIENT_EXE: &str = "horizon-client";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HorizonBundlePaths {
    pub root_dir: PathBuf,
    pub prepare_bin: PathBuf,
    pub client_bin: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HorizonPrepareEvent {
    Fraction(f64),
    Message(String),
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct InstalledHorizonMeta {
    pub tag: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub published_at: String,
    #[serde(default)]
    pub asset_sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ResearchLockFile {
    minecraft: ResearchLockMinecraft,
}

#[derive(Debug, Clone, Deserialize)]
struct ResearchLockMinecraft {
    version: String,
    manifest_sha1: String,
    #[serde(default)]
    accepted_manifest_sha1: Vec<String>,
    #[serde(default)]
    client_sha1: String,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

pub fn platform_game_asset_name() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "horizon-windows-x64.zip"
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "horizon-windows-arm64.zip"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "horizon-macos-arm64.zip"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "horizon-macos-x64.zip"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "horizon-linux-x86_64.tar.gz"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
    )))]
    {
        "horizon-windows-x64.zip"
    }
}

pub fn is_horizon_game_tag(tag: &str) -> bool {
    let t = tag.trim();
    if t.is_empty()
        || t.starts_with("launcher@")
        || t.starts_with("launcher-v")
        || t.starts_with("sdk-")
        || t.starts_with("nightly-source/")
    {
        return false;
    }
    t == "nightly" || t.starts_with("nightly-") || t.starts_with('v')
}

pub fn parse_sha256sums_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name.eq_ignore_ascii_case(asset_name)
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn compute_sha1_file(path: &Path) -> AppResult<String> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn parse_prepare_progress_line(line: &str) -> Option<HorizonPrepareEvent> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
        return Some(HorizonPrepareEvent::Error(err.to_string()));
    }
    if let Some(frac) = val.get("fraction").and_then(|v| v.as_f64()) {
        return Some(HorizonPrepareEvent::Fraction(frac.clamp(0.0, 1.0)));
    }
    if let Some(msg) = val.get("message").and_then(|v| v.as_str()) {
        return Some(HorizonPrepareEvent::Message(msg.to_string()));
    }
    None
}

pub fn diagnose_horizon_failure(exit_code: Option<i32>, stderr_tail: &str) -> Option<String> {
    let lower = stderr_tail.to_ascii_lowercase();
    if lower.contains("nul device") || (lower.contains("os error 2") && lower.contains("stdin")) {
        return Some(
            "Windows NUL device service appears disabled. Run 'sc config null start= system' and 'sc start null' as Administrator, then launch again."
                .into(),
        );
    }
    if lower.contains("4551")
        || lower.contains("application control")
        || lower.contains("smart app control")
        || lower.contains("codeintegrity")
    {
        return Some(
            "Windows Smart App Control blocked unsigned Horizon Rust binaries. Allow horizon-client.exe and horizon-prepare.exe in Windows Security to run Horizon."
                .into(),
        );
    }
    if let Some(idx) = stderr_tail.find("Horizon: crash report saved to ") {
        let rest = stderr_tail[idx..].lines().next().unwrap_or("").trim();
        if !rest.is_empty() {
            return Some(rest.to_string());
        }
    }
    if exit_code == Some(2) {
        return Some(
            "Horizon rejected a Launch API option. Update to the latest Horizon Rust Nightly build."
                .into(),
        );
    }
    if exit_code == Some(-1073741511)
        || lower.contains("processprng")
        || lower.contains("entry point not found")
        || lower.contains("0xc0000139")
    {
        return Some(
            "[HORIZON_WIN7_INCOMPAT] This Horizon build calls Windows 10+ APIs (such as ProcessPrng or WaitOnAddress) missing on stock Windows 7 SP1. Install VxKex-NEXT, wait for the MrKimCoco/horizon-win7 compatibility build, or launch a standard Minecraft Java profile (G1GC)."
                .into(),
        );
    }
    if exit_code == Some(-1073741515) || lower.contains("0xc0000135") {
        return Some(
            "[HORIZON_WIN7_INCOMPAT] A required Windows system DLL was not found (0xC0000135). On Windows 7 SP1, install VxKex-NEXT, wait for the MrKimCoco/horizon-win7 build, or launch a standard Minecraft Java profile."
                .into(),
        );
    }
    if exit_code == Some(78) {
        return Some(
            "Another Horizon instance is holding the runtime lock. Close running Horizon windows and try again."
                .into(),
        );
    }
    None
}

pub fn is_horizon_update_available(
    installed_tag: Option<&str>,
    installed_meta: Option<&InstalledHorizonMeta>,
    latest: Option<&HorizonReleaseInfo>,
) -> bool {
    let Some(latest) = latest else {
        return false;
    };
    let Some(cur_tag) = installed_tag.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    if let Some(meta) = installed_meta {
        if !meta.published_at.trim().is_empty() && !latest.published_at.trim().is_empty() {
            return latest.published_at.trim() > meta.published_at.trim();
        }
        if !meta.name.trim().is_empty() && !latest.name.trim().is_empty() {
            return meta.name.trim() != latest.name.trim();
        }
    }
    cur_tag != latest.tag
}

/// Strip raw HTML tags and decode entities so GitHub release bodies never show raw `<h1>` or `<a>` markup.
pub fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !out.ends_with(' ') && !out.ends_with('\n') && !out.is_empty() {
                    out.push(' ');
                }
            }
            '>' => {
                in_tag = false;
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "and")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}

/// Extract real changelog highlights from Horizon GitHub release notes (preferring `### New` / `### Fixed` bullets),
/// stripping HTML boilerplate and source-tag housekeeping lines.
pub fn summarize_release_body(raw: Option<&str>) -> String {
    let cleaned = strip_html_tags(raw.unwrap_or(""));
    let mut bullets: Vec<String> = Vec::new();
    let mut fallback: Vec<String> = Vec::new();

    for line in cleaned.lines() {
        let trimmed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("want to play")
            || lower.contains("playhorizon.dev")
            || lower.contains("do not run the files below")
            || lower.contains("they will not work on their own")
            || lower.contains("the launcher installs")
            || lower.contains("you need your own copy of minecraft")
            || lower.starts_with("source: commit")
            || lower.starts_with("nightly ")
            || lower.starts_with("thanks to ")
            || lower.starts_with("not an official minecraft")
            || lower.starts_with("sha256")
            || lower.starts_with("<!--")
        {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            // Strip trailing GitHub PR references like " (#18678, fixes #18672)"
            let clean_item = rest
                .split(" (#")
                .next()
                .unwrap_or(rest)
                .trim()
                .trim_end_matches('.');
            if !clean_item.is_empty() {
                bullets.push(clean_item.to_string());
                if bullets.len() >= 2 {
                    break;
                }
            }
        } else if fallback.len() < 2 {
            fallback.push(trimmed);
        }
    }

    let picked = if !bullets.is_empty() { bullets } else { fallback };
    if picked.is_empty() {
        return format!("Native Rust client build for Minecraft {HORIZON_SUPPORTED_MC}");
    }
    let joined = picked.join(" · ");
    if joined.chars().count() > 200 {
        format!("{}...", joined.chars().take(197).collect::<String>())
    } else {
        joined
    }
}

/// Auto-discover Official Minecraft (or major launcher) installation directories on this PC.
/// Returns `(discovered_dir, has_required_version_files)`.
pub fn discover_official_minecraft_dir(
    custom_dir: Option<&str>,
    required_mc: &str,
) -> (Option<PathBuf>, bool) {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(custom) = custom_dir.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push(PathBuf::from(custom));
    }
    if let Ok(env_dir) = std::env::var("HORIZON_MINECRAFT_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            candidates.push(PathBuf::from(trimmed));
        }
    }
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let official = PathBuf::from(&appdata).join(".minecraft");
            // Also read any custom gameDir from official launcher_profiles.json
            let lp_path = official.join("launcher_profiles.json");
            if let Ok(raw) = std::fs::read_to_string(&lp_path) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if let Some(profiles) = val.get("profiles").and_then(|v| v.as_object()) {
                        for p in profiles.values() {
                            if let Some(gd) = p.get("gameDir").and_then(|v| v.as_str()) {
                                let g = gd.trim();
                                if !g.is_empty() {
                                    candidates.push(PathBuf::from(g));
                                }
                            }
                        }
                    }
                }
            }
            candidates.push(official);
            candidates.push(PathBuf::from(&appdata).join("ModrinthApp").join("meta"));
            candidates.push(PathBuf::from(&appdata).join("ATLauncher"));
            candidates.push(PathBuf::from(&appdata).join(".sklauncher"));
        }
        if let Ok(profile) = std::env::var("USERPROFILE") {
            candidates.push(
                PathBuf::from(&profile)
                    .join("AppData")
                    .join("Roaming")
                    .join(".minecraft"),
            );
            candidates.push(
                PathBuf::from(&profile)
                    .join("curseforge")
                    .join("minecraft")
                    .join("Install"),
            );
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(&local)
                    .join("Packages")
                    .join("Microsoft.4297127D64EC6_8wekyb3d8bbwe")
                    .join("LocalCache")
                    .join("Roaming")
                    .join(".minecraft"),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        candidates.extend(official_minecraft_candidates_for_os("macos", home.as_deref(), None));
    }
    #[cfg(target_os = "linux")]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        candidates.extend(official_minecraft_candidates_for_os("linux", home.as_deref(), None));
    }

    let mut fallback_dir: Option<PathBuf> = None;
    for dir in candidates {
        if !dir.is_dir() {
            continue;
        }
        let v_dir = dir.join("versions").join(required_mc);
        let v_json = v_dir.join(format!("{required_mc}.json"));
        let v_jar = v_dir.join(format!("{required_mc}.jar"));
        if v_json.is_file() && v_jar.is_file() {
            return (Some(dir), true);
        }
        if fallback_dir.is_none() && (dir.join("versions").is_dir() || dir.join("assets").is_dir())
        {
            fallback_dir = Some(dir);
        }
    }
    (fallback_dir, false)
}

fn read_research_lock(bundle_root: &Path) -> Option<ResearchLockMinecraft> {
    let lock_path = bundle_root.join("research-lock.json");
    let raw = std::fs::read_to_string(lock_path).ok()?;
    let parsed: ResearchLockFile = serde_json::from_str(&raw).ok()?;
    Some(parsed.minecraft)
}

fn manifest_sha1_accepted(lock: &ResearchLockMinecraft, sha1_hex: &str) -> bool {
    let target = sha1_hex.trim();
    if lock.manifest_sha1.eq_ignore_ascii_case(target) {
        return true;
    }
    lock.accepted_manifest_sha1
        .iter()
        .any(|h| h.eq_ignore_ascii_case(target))
}

#[allow(clippy::too_many_arguments)]
pub fn build_horizon_client_args(
    resources_dir: &Path,
    instance_dir: &Path,
    width: u32,
    height: u32,
    fullscreen: bool,
    use_msa_session: bool,
    player_name: &str,
    quick_play_server: Option<&str>,
    quick_play_world: Option<&str>,
) -> Vec<String> {
    let mut args = vec![
        "--resources".into(),
        resources_dir.to_string_lossy().to_string(),
        "--game-dir".into(),
        instance_dir.to_string_lossy().to_string(),
        "--home".into(),
        instance_dir.to_string_lossy().to_string(),
        "--width".into(),
        width.clamp(640, 7680).to_string(),
        "--height".into(),
        height.clamp(480, 4320).to_string(),
    ];
    if fullscreen {
        args.push("--fullscreen".into());
    }
    if use_msa_session {
        args.push("--session-stdin".into());
    } else {
        // Use Horizon's native offline multiplayer name so offline accounts can join
        // singleplayer, LAN, and offline-mode (online-mode=false) servers.
        let clean_name = player_name.trim();
        args.push("--name".into());
        args.push(if clean_name.is_empty() {
            "Player".into()
        } else {
            clean_name.to_string()
        });
    }
    if let Some(world) = quick_play_world
        .map(str::trim)
        .filter(|w| !w.is_empty() && !w.contains('/') && !w.contains('\\') && *w != "." && *w != "..")
    {
        args.push("--quickPlaySingleplayer".into());
        args.push(world.to_string());
    } else if let Some(srv) = quick_play_server.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--quickPlayMultiplayer".into());
        args.push(srv.to_string());
    }
    args
}

fn horizon_root_dir(storage: &Storage) -> PathBuf {
    storage.runtimes_root().join("horizon")
}

fn sanitize_tag_dir(tag: &str) -> String {
    tag.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn horizon_version_dir(storage: &Storage, tag: &str) -> PathBuf {
    horizon_root_dir(storage).join(sanitize_tag_dir(tag))
}

/// Shared prepared resource cache for Minecraft 26.3 across Horizon Nightly builds.
/// Avoids duplicating 600–715 MB per nightly tag while `horizon-prepare --check` verifies schema parity.
pub fn horizon_prepared_dir(storage: &Storage, _tag: &str) -> PathBuf {
    horizon_root_dir(storage)
        .join("prepared")
        .join(HORIZON_SUPPORTED_MC)
}

/// Remove old unused Horizon tag folders and legacy per-tag prepared duplicates to keep disk footprint lean.
pub fn prune_old_horizon_builds(storage: &Storage, keep_tag: &str) {
    let root = horizon_root_dir(storage);
    let keep_dir = sanitize_tag_dir(keep_tag);
    if let Ok(rd) = std::fs::read_dir(&root) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name != "prepared" && name != keep_dir {
                let _ = std::fs::remove_dir_all(&p);
            }
        }
    }
    let prep_root = root.join("prepared");
    let shared_prep = prep_root.join(HORIZON_SUPPORTED_MC);
    if let Ok(rd) = std::fs::read_dir(&prep_root) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name == HORIZON_SUPPORTED_MC {
                continue;
            }
            // Migrate an existing legacy `<tag>-26.3` prepared dir to shared `26.3` once, then prune extras
            if !shared_prep.is_dir() && name.ends_with(&format!("-{HORIZON_SUPPORTED_MC}")) {
                if std::fs::rename(&p, &shared_prep).is_ok() {
                    continue;
                }
            }
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

fn installed_meta_path(storage: &Storage) -> PathBuf {
    horizon_root_dir(storage).join("installed_meta.json")
}

fn read_installed_meta(storage: &Storage) -> Option<InstalledHorizonMeta> {
    let raw = std::fs::read_to_string(installed_meta_path(storage)).ok()?;
    serde_json::from_str::<InstalledHorizonMeta>(&raw).ok()
}

fn write_installed_meta(storage: &Storage, meta: &InstalledHorizonMeta) -> AppResult<()> {
    let root = horizon_root_dir(storage);
    std::fs::create_dir_all(&root)?;
    let json = serde_json::to_string_pretty(meta)?;
    std::fs::write(installed_meta_path(storage), json)?;
    Ok(())
}

fn bundle_in_dir(dir: &Path) -> Option<HorizonBundlePaths> {
    let prepare_bin = dir.join(HORIZON_PREPARE_EXE);
    let client_bin = dir.join(HORIZON_CLIENT_EXE);
    if prepare_bin.is_file() && client_bin.is_file() {
        return Some(HorizonBundlePaths {
            root_dir: dir.to_path_buf(),
            prepare_bin,
            client_bin,
        });
    }
    None
}

pub fn find_horizon_bundle(dir: &Path) -> Option<HorizonBundlePaths> {
    if let Some(direct) = bundle_in_dir(dir) {
        return Some(direct);
    }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(nested) = bundle_in_dir(&p) {
                    return Some(nested);
                }
            }
        }
    }
    None
}

fn read_active_tag(storage: &Storage) -> Option<String> {
    if let Some(meta) = read_installed_meta(storage) {
        if !meta.tag.trim().is_empty()
            && find_horizon_bundle(&horizon_version_dir(storage, &meta.tag)).is_some()
        {
            return Some(meta.tag);
        }
    }
    let settings_tag = storage
        .get_settings()
        .ok()
        .map(|s| s.horizon_tag)
        .filter(|t| !t.trim().is_empty());
    if let Some(t) = settings_tag {
        if find_horizon_bundle(&horizon_version_dir(storage, &t)).is_some() {
            return Some(t);
        }
    }
    let marker = horizon_root_dir(storage).join("active_tag.txt");
    if let Ok(raw) = std::fs::read_to_string(&marker) {
        let t = raw.trim().to_string();
        if !t.is_empty() && find_horizon_bundle(&horizon_version_dir(storage, &t)).is_some() {
            return Some(t);
        }
    }
    if let Ok(rd) = std::fs::read_dir(horizon_root_dir(storage)) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name == "prepared" {
                    continue;
                }
                if find_horizon_bundle(&p).is_some() && !name.is_empty() {
                    return Some(name.to_string());
                }
            }
        }
    }
    None
}

pub fn select_horizon_release_source(
    is_legacy_win: bool,
    has_win7_release: bool,
) -> (&'static str, &'static str) {
    if is_legacy_win && has_win7_release {
        (HORIZON_WIN7_REPO, HORIZON_WIN7_ASSET)
    } else {
        (HORIZON_REPO, platform_game_asset_name())
    }
}

pub fn pe_has_win8_imports(path: &Path) -> bool {
    use std::io::{Seek, SeekFrom};
    const FORBIDDEN_DLLS: &[&str] = &[
        "bcryptprimitives.dll",
        "api-ms-win-core-synch-l1-2-0.dll",
        "combase.dll",
        "api-ms-win-core-winrt-l1-1-0.dll",
        "api-ms-win-core-winrt-error-l1-1-0.dll",
    ];
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let read_at = |file: &mut std::fs::File, offset: u64, buf: &mut [u8]| -> bool {
        file.seek(SeekFrom::Start(offset)).is_ok() && file.read_exact(buf).is_ok()
    };
    let u16_le = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_le = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);

    let mut dos = [0u8; 0x40];
    if !read_at(&mut f, 0, &mut dos) || &dos[0..2] != b"MZ" {
        return false;
    }
    let pe_off = u32_le(&dos, 0x3C) as u64;
    let mut coff = [0u8; 24];
    if !read_at(&mut f, pe_off, &mut coff) || &coff[0..4] != b"PE\0\0" {
        return false;
    }
    let num_sections = u16_le(&coff, 6) as usize;
    let opt_size = u16_le(&coff, 20) as usize;
    if opt_size < 112 || num_sections == 0 || num_sections > 96 {
        return false;
    }
    let mut opt = vec![0u8; opt_size];
    if !read_at(&mut f, pe_off + 24, &mut opt) {
        return false;
    }
    let magic = u16_le(&opt, 0);
    let dd_off = match magic {
        0x20B if opt_size >= 112 => 112, // PE32+
        0x10B if opt_size >= 96 => 96,   // PE32
        _ => return false,
    };
    let num_rvas = u32_le(&opt, dd_off - 4) as usize;
    let image_base = if magic == 0x20B {
        u64::from_le_bytes(opt[24..32].try_into().unwrap_or([0; 8]))
    } else {
        u32_le(&opt, 28) as u64
    };
    let mut sec_buf = vec![0u8; num_sections * 40];
    if !read_at(&mut f, pe_off + 24 + opt_size as u64, &mut sec_buf) {
        return false;
    }
    let mut sections: Vec<(u32, u32, u32, u32)> = Vec::with_capacity(num_sections);
    for i in 0..num_sections {
        let s = &sec_buf[i * 40..(i + 1) * 40];
        sections.push((u32_le(s, 8), u32_le(s, 12), u32_le(s, 16), u32_le(s, 20)));
    }
    let rva_to_off = |rva: u32| -> Option<u64> {
        if rva == 0 {
            return None;
        }
        for &(vsize, vaddr, rsize, roff) in &sections {
            let span = vsize.max(rsize);
            if rva >= vaddr && rva < vaddr.saturating_add(span) {
                let delta = rva - vaddr;
                if delta < rsize {
                    return Some((roff + delta) as u64);
                }
            }
        }
        None
    };
    let read_cstr = |file: &mut std::fs::File, off: u64| -> Option<String> {
        let mut buf = [0u8; 128];
        if file.seek(SeekFrom::Start(off)).is_err() {
            return None;
        }
        let n = file.read(&mut buf).ok()?;
        let end = buf[..n].iter().position(|&b| b == 0).unwrap_or(n);
        Some(String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase())
    };
    let check_name_rva = |file: &mut std::fs::File, name_rva: u32| -> bool {
        if let Some(off) = rva_to_off(name_rva) {
            if let Some(dll) = read_cstr(file, off) {
                return FORBIDDEN_DLLS.contains(&dll.as_str());
            }
        }
        false
    };
    // Import Directory (DataDirectory[1])
    if num_rvas > 1 && dd_off + 16 <= opt_size {
        let imp_rva = u32_le(&opt, dd_off + 8);
        if let Some(mut pos) = rva_to_off(imp_rva) {
            let mut desc = [0u8; 20];
            for _ in 0..256 {
                if !read_at(&mut f, pos, &mut desc) || desc.iter().all(|&b| b == 0) {
                    break;
                }
                if check_name_rva(&mut f, u32_le(&desc, 12)) {
                    return true;
                }
                pos += 20;
            }
        }
    }
    // Delay-Load Import Directory (DataDirectory[13])
    if num_rvas > 13 && dd_off + 14 * 8 <= opt_size {
        let dimp_rva = u32_le(&opt, dd_off + 13 * 8);
        if let Some(mut pos) = rva_to_off(dimp_rva) {
            let mut desc = [0u8; 32];
            for _ in 0..256 {
                if !read_at(&mut f, pos, &mut desc) {
                    break;
                }
                let attrs = u32_le(&desc, 0);
                let name_ptr = u32_le(&desc, 4);
                if name_ptr == 0 {
                    break;
                }
                let name_rva = if (attrs & 1) != 0 {
                    name_ptr
                } else {
                    (name_ptr as u64).saturating_sub(image_base) as u32
                };
                if check_name_rva(&mut f, name_rva) {
                    return true;
                }
                pos += 32;
            }
        }
    }
    false
}

fn has_vxkex_installed() -> bool {
    #[cfg(windows)]
    {
        for hive in [winreg::enums::HKEY_CURRENT_USER, winreg::enums::HKEY_LOCAL_MACHINE] {
            let root = winreg::RegKey::predef(hive);
            if root.open_subkey(r"SOFTWARE\VXsoft\VxKexLdr").is_ok() {
                return true;
            }
        }
        false
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn ensure_horizon_binary_win7_compatible(bin: &Path, bundle_root: &Path) -> AppResult<()> {
    if crate::system::is_legacy_windows() && !has_vxkex_installed() && pe_has_win8_imports(bin) {
        let name = bin
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("horizon binary");
        return Err(LauncherError::Other(format!(
            "[HORIZON_WIN7_INCOMPAT] {name} requires Windows 10+ APIs (ProcessPrng / WaitOnAddress / combase.dll) absent on stock Windows 7 SP1. Folder: {}. Install VxKex-NEXT, wait for the MrKimCoco/horizon-win7 build, or create a standard Minecraft Java profile (G1GC).",
            bundle_root.display()
        )));
    }
    Ok(())
}

async fn fetch_horizon_releases_from_repo(
    client: &reqwest::Client,
    repo: &str,
    asset_target: &str,
) -> AppResult<Vec<HorizonReleaseInfo>> {
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=35");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(12))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(LauncherError::Other(format!(
            "GitHub Releases returned HTTP {} for {repo}",
            resp.status()
        )));
    }
    let releases: Vec<GhRelease> = resp.json().await?;
    let mut out: Vec<HorizonReleaseInfo> = Vec::new();

    for rel in releases {
        if rel.draft || !is_horizon_game_tag(&rel.tag_name) {
            continue;
        }
        let Some(asset) = rel
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(asset_target))
        else {
            continue;
        };
        out.push(HorizonReleaseInfo {
            tag: rel.tag_name.clone(),
            name: if rel.name.trim().is_empty() {
                rel.tag_name.clone()
            } else {
                rel.name.clone()
            },
            asset_name: asset.name.clone(),
            download_url: asset.browser_download_url.clone(),
            size_bytes: asset.size,
            published_at: rel.published_at.clone(),
            prerelease: rel.prerelease,
            body: summarize_release_body(rel.body.as_deref()),
            html_url: rel.html_url.clone(),
            is_installed: false,
        });
    }

    out.sort_by(|a, b| {
        let rank = |r: &HorizonReleaseInfo| -> u8 {
            if !r.prerelease && r.tag.starts_with('v') {
                0
            } else if r.tag == "nightly" {
                1
            } else {
                2
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| b.published_at.cmp(&a.published_at))
    });
    Ok(out)
}

pub async fn fetch_horizon_releases(
    client: &reqwest::Client,
    storage: &Storage,
    force_refresh: bool,
) -> AppResult<Vec<HorizonReleaseInfo>> {
    let want_win7 = cfg!(all(target_os = "windows", target_arch = "x86_64"))
        && crate::system::is_legacy_windows();
    let cache_key = if want_win7 {
        HORIZON_WIN7_RELEASES_CACHE_KEY
    } else {
        HORIZON_RELEASES_CACHE_KEY
    };
    if !force_refresh {
        if let Some(cached) = storage.cache_get::<Vec<HorizonReleaseInfo>>(cache_key) {
            if !cached.is_empty() {
                return Ok(cached);
            }
        }
    }

    if want_win7 {
        if let Ok(win7_out) =
            fetch_horizon_releases_from_repo(client, HORIZON_WIN7_REPO, HORIZON_WIN7_ASSET).await
        {
            if !win7_out.is_empty() {
                storage.cache_set(cache_key, &win7_out, 600);
                return Ok(win7_out);
            }
        }
    }

    let (repo, asset_target) = select_horizon_release_source(false, false);
    let out = fetch_horizon_releases_from_repo(client, repo, asset_target).await?;
    if !out.is_empty() {
        storage.cache_set(cache_key, &out, 600);
    }
    Ok(out)
}

async fn check_resources_ready(bundle: &HorizonBundlePaths, prepared_dir: &Path) -> bool {
    if !prepared_dir.is_dir() {
        return false;
    }
    if crate::system::is_legacy_windows()
        && !has_vxkex_installed()
        && pe_has_win8_imports(&bundle.prepare_bin)
    {
        return false;
    }
    let mut cmd = Command::new(&bundle.prepare_bin);
    cmd.current_dir(&bundle.root_dir)
        .arg("--check")
        .arg("--root")
        .arg(&bundle.root_dir)
        .arg("--output")
        .arg(prepared_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000);
    }
    cmd.status().await.map(|s| s.success()).unwrap_or(false)
}

pub async fn get_horizon_status(
    client: &reqwest::Client,
    storage: &Storage,
    force_refresh: bool,
) -> AppResult<HorizonStatus> {
    let settings = storage.get_settings().ok();
    let custom_mc = settings
        .as_ref()
        .map(|s| s.official_minecraft_dir.as_str())
        .filter(|s| !s.trim().is_empty());
    let (official_dir, official_mc_found) =
        discover_official_minecraft_dir(custom_mc, HORIZON_SUPPORTED_MC);

    let installed_tag = read_active_tag(storage);
    if let Some(ref tag) = installed_tag {
        prune_old_horizon_builds(storage, tag);
    }
    let installed_meta = read_installed_meta(storage);
    let (binary_path, resources_ready) = if let Some(ref tag) = installed_tag {
        let vdir = horizon_version_dir(storage, tag);
        if let Some(bundle) = find_horizon_bundle(&vdir) {
            let prep_dir = horizon_prepared_dir(storage, tag);
            let ready = check_resources_ready(&bundle, &prep_dir).await;
            (Some(bundle.client_bin.to_string_lossy().to_string()), ready)
        } else {
            (None, false)
        }
    } else {
        (None, false)
    };

    let mut releases = fetch_horizon_releases(client, storage, force_refresh)
        .await
        .unwrap_or_default();

    for rel in &mut releases {
        let same_tag = installed_tag.as_deref() == Some(rel.tag.as_str());
        let same_pub = installed_meta
            .as_ref()
            .map(|m| m.published_at.is_empty() || m.published_at == rel.published_at)
            .unwrap_or(true);
        rel.is_installed = binary_path.is_some() && same_tag && same_pub;
    }

    let latest_release = releases.first().cloned();
    let update_available = is_horizon_update_available(
        installed_tag.as_deref(),
        installed_meta.as_ref(),
        latest_release.as_ref(),
    );

    Ok(HorizonStatus {
        installed: binary_path.is_some(),
        installed_tag: installed_tag.clone(),
        installed_name: installed_meta
            .as_ref()
            .map(|m| m.name.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| installed_tag.clone()),
        installed_published_at: installed_meta
            .as_ref()
            .map(|m| m.published_at.clone())
            .filter(|s| !s.is_empty()),
        binary_path,
        resources_ready,
        supported_mc_version: HORIZON_SUPPORTED_MC.to_string(),
        update_available,
        official_minecraft_dir: official_dir.map(|p| p.to_string_lossy().to_string()),
        official_mc_found,
        latest_release,
        releases,
    })
}

fn extract_zip_archive(zip_path: &Path, dest_dir: &Path) -> AppResult<()> {
    std::fs::create_dir_all(dest_dir)?;
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let raw_name = entry.name().replace('\\', "/");
        let clean = raw_name.trim_start_matches('/');
        if clean.is_empty() || clean.ends_with('/') {
            continue;
        }
        let out_path = safe_join_rel(dest_dir, clean)?;
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out_f = std::fs::File::create(&out_path)?;
        std::io::copy(&mut entry, &mut out_f)?;
    }
    Ok(())
}

pub async fn install_horizon_runtime(
    client: &reqwest::Client,
    storage: &Storage,
    target_tag: Option<&str>,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<HorizonStatus> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: "Fetching Horizon Rust Nightly releases".into(),
            completed: 5,
            total: 100,
            current_file: HORIZON_REPO.into(),
            percent: 5.0,
        });
    }

    let releases = fetch_horizon_releases(client, storage, true).await?;
    let release = match target_tag.map(str::trim).filter(|s| !s.is_empty()) {
        Some(wanted) => releases
            .into_iter()
            .find(|r| r.tag.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| {
                LauncherError::NotFound(format!(
                    "Horizon release '{wanted}' was not found for {}",
                    platform_game_asset_name()
                ))
            })?,
        None => releases.into_iter().next().ok_or_else(|| {
            LauncherError::NotFound(format!(
                "No Horizon Rust binary found for {}",
                platform_game_asset_name()
            ))
        })?,
    };

    let sums_repo = if release.download_url.contains(HORIZON_WIN7_REPO) {
        HORIZON_WIN7_REPO
    } else {
        HORIZON_REPO
    };
    let sums_url = format!(
        "https://github.com/{sums_repo}/releases/download/{}/SHA256SUMS",
        urlencoding::encode(&release.tag)
    );
    let expected_sha256 = match client
        .get(&sums_url)
        .timeout(Duration::from_secs(10))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r
            .text()
            .await
            .ok()
            .and_then(|txt| parse_sha256sums_for_asset(&txt, &release.asset_name)),
        _ => None,
    };

    let archive_ext = if release.asset_name.ends_with(".tar.gz") || release.asset_name.ends_with(".tgz") {
        ".tar.gz"
    } else {
        ".zip"
    };
    let tmp_archive = storage
        .meta_root()
        .join(format!("horizon-{}{archive_ext}", sanitize_tag_dir(&release.tag)));

    if let Some(cb) = progress.clone() {
        download_file_with_progress(
            client,
            &release.download_url,
            &tmp_archive,
            None,
            None,
            expected_sha256.as_deref(),
            ByteProgressSpec {
                task_id: task_id.to_string(),
                stage: format!("Downloading Horizon {}", release.name),
                display_name: release.asset_name.clone(),
                percent_start: 10.0,
                percent_end: 78.0,
                callback: cb,
            },
            cancel.as_ref(),
        )
        .await?;
    } else {
        download_file_verified_cancellable(
            client,
            &release.download_url,
            &tmp_archive,
            None,
            None,
            expected_sha256.as_deref(),
            cancel.as_ref(),
        )
        .await?;
    }

    let actual_sha256 = compute_sha256_file(&tmp_archive)?;
    if let Some(expected) = expected_sha256.as_deref() {
        if !actual_sha256.eq_ignore_ascii_case(expected) {
            let _ = std::fs::remove_file(&tmp_archive);
            return Err(LauncherError::HashMismatch {
                file: release.asset_name,
                expected: expected.to_string(),
                actual: actual_sha256,
            });
        }
    }

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Extracting Horizon {}", release.name),
            completed: 85,
            total: 100,
            current_file: release.asset_name.clone(),
            percent: 85.0,
        });
    }

    let version_dir = horizon_version_dir(storage, &release.tag);
    if version_dir.exists() {
        let _ = std::fs::remove_dir_all(&version_dir);
    }
    let tmp_clone = tmp_archive.clone();
    let vdir_clone = version_dir.clone();
    let cancel_clone = cancel.clone();
    let is_tgz = archive_ext == ".tar.gz";
    tokio::task::spawn_blocking(move || {
        if is_tgz {
            crate::java::extract_tar_gz_safe(&tmp_clone, &vdir_clone, false, cancel_clone.as_ref())
        } else {
            extract_zip_archive(&tmp_clone, &vdir_clone)
        }
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))??;
    let _ = std::fs::remove_file(&tmp_archive);

    let Some(bundle) = find_horizon_bundle(&version_dir) else {
        return Err(LauncherError::NotFound(
            "Horizon archive did not contain horizon-client and horizon-prepare executables".into(),
        ));
    };
    crate::java::set_unix_executable(&bundle.prepare_bin);
    crate::java::set_unix_executable(&bundle.client_bin);

    let root = horizon_root_dir(storage);
    std::fs::create_dir_all(&root)?;
    std::fs::write(root.join("active_tag.txt"), &release.tag)?;
    write_installed_meta(
        storage,
        &InstalledHorizonMeta {
            tag: release.tag.clone(),
            name: release.name.clone(),
            published_at: release.published_at.clone(),
            asset_sha256: actual_sha256,
        },
    )?;
    if let Ok(mut settings) = storage.get_settings() {
        settings.horizon_tag = release.tag.clone();
        let _ = storage.save_settings(&settings);
    }

    // Reclaim disk space by pruning superseded nightly folders and legacy per-tag prepared copies
    prune_old_horizon_builds(storage, &release.tag);

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Horizon {} ready", release.name),
            completed: 100,
            total: 100,
            current_file: release.name.clone(),
            percent: 100.0,
        });
    }

    get_horizon_status(client, storage, false).await
}

fn java_home_from_exe(java_exe: &Path) -> Option<PathBuf> {
    java_exe.parent()?.parent().map(Path::to_path_buf)
}

#[cfg_attr(windows, allow(dead_code))]
fn official_minecraft_candidates_for_os(
    target_os: &str,
    home: Option<&Path>,
    appdata: Option<&Path>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    match target_os {
        "windows" => {
            if let Some(a) = appdata {
                out.push(a.join(".minecraft"));
            }
        }
        "macos" => {
            if let Some(h) = home {
                out.push(h.join("Library/Application Support/minecraft"));
                out.push(h.join("Library/Application Support/PrismLauncher"));
            }
        }
        _ => {
            if let Some(h) = home {
                out.push(h.join(".minecraft"));
                out.push(h.join(".var/app/com.mojang.Minecraft/.minecraft"));
                out.push(h.join(".local/share/PrismLauncher"));
            }
        }
    }
    out
}

fn find_official_launcher_java_25() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let mut bases: Vec<PathBuf> = Vec::new();
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            bases.push(
                PathBuf::from(local)
                    .join("Packages")
                    .join("Microsoft.4297127D64EC6_8wekyb3d8bbwe")
                    .join("LocalCache")
                    .join("Local")
                    .join("runtime")
                    .join("java-runtime-epsilon")
                    .join("windows-x64")
                    .join("java-runtime-epsilon"),
            );
        }
        bases.push(
            PathBuf::from(r"C:\Program Files (x86)\Minecraft Launcher\runtime")
                .join("java-runtime-epsilon")
                .join("windows-x64")
                .join("java-runtime-epsilon"),
        );
        for home in bases {
            if home.join("bin").join("java.exe").is_file() {
                return Some(home);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            let rt = home.join("Library/Application Support/minecraft/runtime/java-runtime-epsilon");
            for arch_dir in ["mac-os-arm64", "mac-os"] {
                let candidate = rt.join(arch_dir).join("java-runtime-epsilon/jre.bundle/Contents/Home");
                if candidate.join("bin/java").is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(home) = dirs::home_dir() {
            let candidate = home.join(".minecraft/runtime/java-runtime-epsilon/linux/java-runtime-epsilon");
            if candidate.join("bin/java").is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

async fn ensure_java_25_home(
    client: &reqwest::Client,
    storage: &Storage,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<PathBuf> {
    let mut runtimes = storage.list_java_runtimes().unwrap_or_default();
    if let Some(rt) = runtimes
        .iter()
        .find(|r| r.major_version == HORIZON_REQUIRED_JAVA && Path::new(&r.path).is_file())
    {
        if let Some(home) = java_home_from_exe(Path::new(&rt.path)) {
            return Ok(home);
        }
    }

    if let Some(official_j25) = find_official_launcher_java_25() {
        return Ok(official_j25);
    }

    let scanned = scan_system_javas(&storage.runtimes_root());
    for rt in &scanned {
        let _ = storage.upsert_java_runtime(rt);
    }
    runtimes = scanned;
    if let Some(rt) = runtimes
        .iter()
        .find(|r| r.major_version == HORIZON_REQUIRED_JAVA && Path::new(&r.path).is_file())
    {
        if let Some(home) = java_home_from_exe(Path::new(&rt.path)) {
            return Ok(home);
        }
    }

    let installed = install_adoptium_java(
        client,
        HORIZON_REQUIRED_JAVA,
        &storage.runtimes_root(),
        task_id,
        progress,
        cancel,
    )
    .await?;
    let _ = storage.upsert_java_runtime(&installed);
    java_home_from_exe(Path::new(&installed.path)).ok_or_else(|| {
        LauncherError::NotFound("Could not resolve JAVA_HOME for installed Java 25 runtime".into())
    })
}

async fn ensure_pinned_manifest_for_bundle(
    client: &reqwest::Client,
    bundle: &HorizonBundlePaths,
    cancel: Option<&Arc<AtomicBool>>,
) -> AppResult<Option<PathBuf>> {
    let Some(lock) = read_research_lock(&bundle.root_dir) else {
        return Ok(None);
    };
    let dest = bundle
        .root_dir
        .join(".local")
        .join("minecraft")
        .join(&lock.version)
        .join("manifest.json");
    if dest.is_file() {
        if let Ok(actual) = compute_sha1_file(&dest) {
            if manifest_sha1_accepted(&lock, &actual) {
                return Ok(Some(dest));
            }
        }
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let pinned_url = format!(
        "https://piston-meta.mojang.com/v1/packages/{}/{}.json",
        lock.manifest_sha1, lock.version
    );
    download_file_verified_cancellable(
        client,
        &pinned_url,
        &dest,
        Some(&lock.manifest_sha1),
        None,
        None,
        cancel,
    )
    .await?;
    Ok(Some(dest))
}

/// Ensure all libraries listed in a specific pinned `VersionJson` exist in `dest_lib_root`.
/// Reuses matching libraries already present in `official_lib_root` via instant local copy,
/// downloading ONLY missing delta jars (e.g. `lwjgl-freetype-3.4.3.jar` when Mojang bumped versions).
#[allow(clippy::too_many_arguments)]
async fn ensure_pinned_libraries_reusing_official(
    client: &reqwest::Client,
    pinned: &VersionJson,
    dest_lib_root: &Path,
    official_lib_root: Option<&Path>,
    concurrency: usize,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<()> {
    std::fs::create_dir_all(dest_lib_root)?;
    let libs = pinned.libraries.clone();
    let dst_root = dest_lib_root.to_path_buf();
    let off_root = official_lib_root.map(Path::to_path_buf);

    let tasks = tokio::task::spawn_blocking(move || -> AppResult<Vec<DownloadTask>> {
        let mut dl_tasks = Vec::new();
        for lib in &libs {
            if !rules_match_current_os(&lib.rules, &[]) {
                continue;
            }
            let default_rel = maven_coord_to_rel_path(&lib.name)?;
            let artifact = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref());
            let rel_path = artifact
                .and_then(|a| a.path.clone())
                .unwrap_or(default_rel);
            let dest = safe_join_rel(&dst_root, &rel_path)?;
            let expected_sz = artifact.and_then(|a| a.size);
            if file_ready_fast(&dest, expected_sz) {
                continue;
            }
            // Instant local copy from Official .minecraft/libraries when available
            if let Some(ref off) = off_root {
                if let Ok(off_src) = safe_join_rel(off, &rel_path) {
                    if file_ready_fast(&off_src, expected_sz) {
                        if let Some(parent) = dest.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        if std::fs::copy(&off_src, &dest).is_ok() {
                            continue;
                        }
                    }
                }
            }
            let url_opt = artifact
                .map(|a| a.url.clone())
                .filter(|u| !u.is_empty())
                .or_else(|| {
                    lib.url
                        .as_ref()
                        .map(|base| format!("{}/{}", base.trim_end_matches('/'), rel_path))
                });
            if let Some(url) = url_opt {
                dl_tasks.push(DownloadTask {
                    url,
                    dest,
                    sha1: artifact.and_then(|a| a.sha1.clone()),
                    sha512: None,
                    sha256: None,
                    display_name: rel_path,
                });
            }
        }
        Ok(dl_tasks)
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))??;

    if !tasks.is_empty() {
        download_batch_cancellable(
            client,
            tasks,
            concurrency.clamp(4, 32),
            task_id,
            "Syncing Horizon libraries",
            progress,
            cancel,
        )
        .await?;
    }
    Ok(())
}

/// Prepare Horizon Rust native resources, auto-hooking Official `.minecraft` on this PC first.
/// Even when Mojang republishes `26.3.json`, reuses Official `.minecraft`'s `26.3.jar`, `assets/` (380 MB),
/// and matching `libraries/`, downloading only the tiny pinned manifest + any missing delta libraries.
#[allow(clippy::too_many_arguments)]
pub async fn prepare_horizon_resources_with_logs(
    client: &reqwest::Client,
    storage: &Storage,
    settings: &AppSettings,
    tag: &str,
    bundle: &HorizonBundlePaths,
    prepared_dir: &Path,
    task_id: &str,
    progress_cb: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
    mut emit_log: impl FnMut(&str, String),
) -> AppResult<()> {
    emit_log(
        "info",
        format!("Preparing Horizon Rust resources for Minecraft {HORIZON_SUPPORTED_MC}..."),
    );

    let java25_home = ensure_java_25_home(
        client,
        storage,
        task_id,
        progress_cb.clone(),
        cancel.clone(),
    )
    .await?;

    let meta_root = storage.meta_root();
    let lock = read_research_lock(&bundle.root_dir);
    let custom_mc = (!settings.official_minecraft_dir.trim().is_empty())
        .then_some(settings.official_minecraft_dir.as_str());
    let (official_dir, official_has_mc) =
        discover_official_minecraft_dir(custom_mc, HORIZON_SUPPORTED_MC);

    let official_manifest_accepted = if let (Some(ref dir), true) = (&official_dir, official_has_mc)
    {
        let off_json = dir
            .join("versions")
            .join(HORIZON_SUPPORTED_MC)
            .join(format!("{HORIZON_SUPPORTED_MC}.json"));
        match (lock.as_ref(), compute_sha1_file(&off_json).ok()) {
            (Some(l), Some(h)) => manifest_sha1_accepted(l, &h),
            (None, Some(_)) => true,
            _ => false,
        }
    } else {
        false
    };

    // Always resolve server.jar from pinned manifest (or vanilla fallback)
    let pinned_manifest_path = if official_manifest_accepted {
        None
    } else {
        ensure_pinned_manifest_for_bundle(client, bundle, cancel.as_ref()).await?
    };

    let version_for_downloads: VersionJson = if let Some(ref pinned_path) = pinned_manifest_path {
        let raw = std::fs::read_to_string(pinned_path)?;
        serde_json::from_str(&raw)?
    } else {
        crate::mojang::fetch_vanilla_version_json(client, &meta_root, HORIZON_SUPPORTED_MC).await?
    };

    let server_jar = ensure_server_jar(
        client,
        &meta_root,
        &version_for_downloads,
        task_id,
        progress_cb.clone(),
        cancel.clone(),
    )
    .await?;

    std::fs::create_dir_all(prepared_dir)?;
    let mut prep_cmd = Command::new(&bundle.prepare_bin);
    prep_cmd
        .current_dir(&bundle.root_dir)
        .arg("--prepare")
        .arg("--complete")
        .arg("--progress")
        .arg("json")
        .arg("--root")
        .arg(&bundle.root_dir)
        .arg("--output")
        .arg(prepared_dir)
        .arg("--server-jar")
        .arg(&server_jar)
        .arg("--java-home")
        .arg(&java25_home);

    if official_manifest_accepted {
        // Case 1: Official .minecraft has an exact accepted 26.3.json -> 100% direct hook, zero redownload!
        let dir = official_dir.as_ref().expect("official dir checked");
        emit_log(
            "info",
            format!(
                "Linked official Minecraft 26.3 at {} for Horizon {tag}.",
                dir.display()
            ),
        );
        prep_cmd.arg("--minecraft-dir").arg(dir);
    } else if let (Some(ref dir), true, Some(ref pinned_path)) =
        (&official_dir, official_has_mc, &pinned_manifest_path)
    {
        // Case 2: Official .minecraft has 26.3 installed (with republished Mojang 26.3.json).
        // Reuse official 26.3.jar + official assets (380 MB!) + local-copy matching libraries,
        // downloading ONLY tiny missing pinned delta jars (e.g. lwjgl-freetype-3.4.3.jar).
        emit_log(
            "info",
            format!(
                "Reusing Official Minecraft 26.3 files from {} with pinned Horizon manifest.",
                dir.display()
            ),
        );
        let off_jar = dir
            .join("versions")
            .join(HORIZON_SUPPORTED_MC)
            .join(format!("{HORIZON_SUPPORTED_MC}.jar"));
        let off_assets = dir.join("assets");
        let off_libs = dir.join("libraries");

        let client_jar_valid = match (lock.as_ref(), compute_sha1_file(&off_jar).ok()) {
            (Some(l), Some(h)) if !l.client_sha1.is_empty() => l.client_sha1.eq_ignore_ascii_case(&h),
            (_, Some(_)) => true,
            _ => false,
        };
        let client_jar_path = if client_jar_valid {
            off_jar
        } else {
            let meta_jar = meta_root
                .join("versions")
                .join(&version_for_downloads.id)
                .join(format!("{}.jar", version_for_downloads.id));
            if let Some(dl) = version_for_downloads
                .downloads
                .as_ref()
                .and_then(|d| d.client.as_ref())
            {
                download_file_verified_cancellable(
                    client,
                    &dl.url,
                    &meta_jar,
                    dl.sha1.as_deref(),
                    None,
                    None,
                    cancel.as_ref(),
                )
                .await?;
            }
            meta_jar
        };

        let libraries_dir = meta_root.join("libraries");
        ensure_pinned_libraries_reusing_official(
            client,
            &version_for_downloads,
            &libraries_dir,
            off_libs.is_dir().then_some(off_libs.as_path()),
            settings.max_concurrent_downloads.clamp(8, 32),
            task_id,
            progress_cb.clone(),
            cancel.clone(),
        )
        .await?;

        let assets_dir = if off_assets.join("indexes").is_dir() && off_assets.join("objects").is_dir() {
            off_assets
        } else {
            let _ = ensure_client_and_assets(
                client,
                &meta_root,
                &version_for_downloads,
                &version_for_downloads,
                settings.max_concurrent_downloads.clamp(8, 32),
                task_id,
                progress_cb.clone(),
                cancel.clone(),
            )
            .await?;
            meta_root.join("assets")
        };

        prep_cmd
            .arg("--minecraft-dir")
            .arg(dir)
            .arg("--version-json")
            .arg(pinned_path)
            .arg("--client-jar")
            .arg(&client_jar_path)
            .arg("--libraries-dir")
            .arg(&libraries_dir)
            .arg("--assets-dir")
            .arg(&assets_dir);
    } else {
        // Case 3: Official 26.3 not found locally -> download exact pinned VersionJson libraries + client + assets
        emit_log(
            "info",
            "Official Minecraft 26.3 was not found locally; downloading exact Horizon pinned 26.3 assets and libraries."
                .into(),
        );
        let _assets = ensure_client_and_assets(
            client,
            &meta_root,
            &version_for_downloads,
            &version_for_downloads,
            settings.max_concurrent_downloads.clamp(8, 32),
            task_id,
            progress_cb.clone(),
            cancel.clone(),
        )
        .await?;

        let ver_dir = meta_root.join("versions").join(&version_for_downloads.id);
        let version_json_path = pinned_manifest_path
            .unwrap_or_else(|| ver_dir.join(format!("{}.json", version_for_downloads.id)));
        let client_jar_path = ver_dir.join(format!("{}.jar", version_for_downloads.id));
        let libraries_dir = meta_root.join("libraries");
        let assets_dir = meta_root.join("assets");

        if let Some(ref dir) = official_dir {
            prep_cmd.arg("--minecraft-dir").arg(dir);
        }
        prep_cmd
            .arg("--version-json")
            .arg(&version_json_path)
            .arg("--client-jar")
            .arg(&client_jar_path)
            .arg("--libraries-dir")
            .arg(&libraries_dir)
            .arg("--assets-dir")
            .arg(&assets_dir);
    }

    ensure_horizon_binary_win7_compatible(&bundle.prepare_bin, &bundle.root_dir)?;
    prep_cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !crate::system::windows_supports_zgc() {
        let existing = std::env::var("JAVA_TOOL_OPTIONS").unwrap_or_default();
        if !existing.contains("-XX:+Use") {
            let next = format!("{existing} -XX:+UseG1GC").trim().to_string();
            prep_cmd.env("JAVA_TOOL_OPTIONS", next);
        }
    }
    #[cfg(windows)]
    {
        prep_cmd.creation_flags(0x08000000);
    }

    let mut prep_child = prep_cmd.spawn().map_err(|e| {
        let hint = diagnose_horizon_failure(None, &e.to_string()).unwrap_or_default();
        LauncherError::Other(format!("Failed to start horizon-prepare: {e}. {hint}"))
    })?;
    drop(prep_child.stdin.take());

    let prep_stderr_lines = Arc::new(Mutex::new(VecDeque::<String>::with_capacity(24)));
    let prep_err_tail = prep_stderr_lines.clone();
    if let Some(err_stream) = prep_child.stderr.take() {
        tokio::spawn(async move {
            let mut lines = BufReader::new(err_stream).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let mut guard = prep_err_tail.lock().expect("stderr tail lock");
                if guard.len() >= 24 {
                    guard.pop_front();
                }
                guard.push_back(line);
            }
        });
    }

    let mut last_prepare_error: Option<String> = None;
    if let Some(out_stream) = prep_child.stdout.take() {
        let mut lines = BufReader::new(out_stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(ev) = parse_prepare_progress_line(&line) {
                match ev {
                    HorizonPrepareEvent::Fraction(frac) => {
                        let pct = 45.0 + frac * 53.0;
                        if let Some(cb) = &progress_cb {
                            cb(DownloadProgressEvent {
                                task_id: task_id.to_string(),
                                stage: "Preparing Horizon Rust resources".into(),
                                completed: (pct.round() as usize).min(100),
                                total: 100,
                                current_file: format!("Minecraft {HORIZON_SUPPORTED_MC}"),
                                percent: pct.clamp(0.0, 99.0),
                            });
                        }
                    }
                    HorizonPrepareEvent::Message(msg) => {
                        emit_log("info", format!("[horizon-prepare] {msg}"));
                    }
                    HorizonPrepareEvent::Error(err) => {
                        last_prepare_error = Some(err.clone());
                        emit_log("error", format!("[horizon-prepare] {err}"));
                    }
                }
            } else if !line.trim().is_empty() {
                emit_log("info", format!("[horizon-prepare] {}", line.trim()));
            }
        }
    }

    let prep_status = prep_child.wait().await?;
    if !prep_status.success() {
        let tail = prep_stderr_lines
            .lock()
            .expect("stderr tail lock")
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        let combined = format!("{}\n{}", last_prepare_error.unwrap_or_default(), tail);
        let hint = diagnose_horizon_failure(prep_status.code(), &combined)
            .unwrap_or_else(|| combined.trim().to_string());
        return Err(LauncherError::Other(format!(
            "Horizon resource preparation failed: {hint}"
        )));
    }
    if let Some(cb) = &progress_cb {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: "Horizon Rust resources ready".into(),
            completed: 100,
            total: 100,
            current_file: format!("Minecraft {HORIZON_SUPPORTED_MC}"),
            percent: 100.0,
        });
    }
    Ok(())
}

pub async fn prepare_horizon_resources_standalone(
    client: &reqwest::Client,
    storage: &Storage,
    task_id: &str,
    progress_cb: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<HorizonStatus> {
    let settings = storage.get_settings()?;
    let tag = match read_active_tag(storage) {
        Some(t) => t,
        None => {
            let st = install_horizon_runtime(
                client,
                storage,
                None,
                task_id,
                progress_cb.clone(),
                cancel.clone(),
            )
            .await?;
            st.installed_tag.ok_or_else(|| {
                LauncherError::Other("Horizon Rust installation completed without active tag".into())
            })?
        }
    };
    let version_dir = horizon_version_dir(storage, &tag);
    let bundle = find_horizon_bundle(&version_dir).ok_or_else(|| {
        LauncherError::NotFound("Horizon binaries missing. Install Horizon Rust first.".into())
    })?;
    let prepared_dir = horizon_prepared_dir(storage, &tag);
    prepare_horizon_resources_with_logs(
        client,
        storage,
        &settings,
        &tag,
        &bundle,
        &prepared_dir,
        task_id,
        progress_cb,
        cancel,
        |_, _| {},
    )
    .await?;
    get_horizon_status(client, storage, false).await
}

#[allow(clippy::too_many_arguments)]
pub async fn launch_horizon_instance(
    client: &reqwest::Client,
    storage: &Storage,
    proc_mgr: Arc<ProcessManager>,
    discord_rpc: Option<Arc<DiscordRpcManager>>,
    inst: &Instance,
    settings: &AppSettings,
    account: &AccountRecord,
    target: LaunchTarget,
    log_cb: LogCallback,
    status_cb: StatusCallback,
    progress_cb: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<u32> {
    if !inst.mc_version.starts_with(HORIZON_SUPPORTED_MC) {
        return Err(LauncherError::Validation(format!(
            "Horizon Rust currently runs Minecraft {HORIZON_SUPPORTED_MC}, not {}",
            inst.mc_version
        )));
    }

    let task_id = format!("horizon-launch-{}", inst.id);
    let emit_log = |level: &str, line: String| {
        let ev = GameLogEvent {
            instance_id: inst.id.clone(),
            line,
            level: level.to_string(),
        };
        proc_mgr.push_log(&ev);
        log_cb(ev);
    };

    let tag = match read_active_tag(storage) {
        Some(t) => t,
        None => {
            emit_log(
                "info",
                "Downloading Horizon Rust engine from horizon-rust/horizon Releases...".into(),
            );
            let st = install_horizon_runtime(
                client,
                storage,
                None,
                &task_id,
                progress_cb.clone(),
                cancel.clone(),
            )
            .await?;
            st.installed_tag.ok_or_else(|| {
                LauncherError::Other("Horizon Rust installation completed without active tag".into())
            })?
        }
    };

    let version_dir = horizon_version_dir(storage, &tag);
    let bundle = find_horizon_bundle(&version_dir).ok_or_else(|| {
        LauncherError::NotFound(
            "Horizon binaries missing. Reinstall Horizon Rust in Nightly Builds.".into(),
        )
    })?;

    let prepared_dir = horizon_prepared_dir(storage, &tag);
    if !check_resources_ready(&bundle, &prepared_dir).await {
        prepare_horizon_resources_with_logs(
            client,
            storage,
            settings,
            &tag,
            &bundle,
            &prepared_dir,
            &task_id,
            progress_cb.clone(),
            cancel.clone(),
            |lvl, msg| emit_log(lvl, msg),
        )
        .await?;
    }

    let inst_dir = PathBuf::from(&inst.dir_path);
    std::fs::create_dir_all(&inst_dir)?;

    let gpu_mode = resolve_effective_gpu_mode(inst.gpu_preference.as_deref(), settings);
    let _ = apply_windows_gpu_preference(&bundle.client_bin, gpu_mode);

    let active_world = match &target {
        LaunchTarget::QuickPlaySingleplayer(w) if !w.trim().is_empty() => Some(w.trim().to_string()),
        _ => None,
    };
    let active_server = if active_world.is_some() {
        None
    } else {
        match &target {
            LaunchTarget::QuickPlayMultiplayer(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            _ => inst
                .quick_play_server
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from),
        }
    };

    let msa_token = account
        .access_token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty() && account.public.kind == "msa");
    let use_msa = msa_token.is_some();

    let width = inst.window_width.unwrap_or(settings.window_width);
    let height = inst.window_height.unwrap_or(settings.window_height);
    let args = build_horizon_client_args(
        &prepared_dir,
        &inst_dir,
        width,
        height,
        settings.fullscreen,
        use_msa,
        &account.public.username,
        active_server.as_deref(),
        active_world.as_deref(),
    );

    ensure_horizon_binary_win7_compatible(&bundle.client_bin, &bundle.root_dir)?;
    let mut cmd = Command::new(&bundle.client_bin);
    cmd.current_dir(&inst_dir)
        .env("HORIZON_HOME", &inst_dir)
        .env("HORIZON_PLAYER_NAME", &account.public.username)
        .args(&args)
        .stdin(if use_msa { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !use_msa {
        cmd.env_remove("HORIZON_SESSION_FILE");
    }
    apply_gpu_env_vars(&mut cmd, gpu_mode);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }

    emit_log(
        "info",
        format!(
            "Launching {} via Horizon Rust {tag} as {}. First cold start can take up to 20 seconds while world shaders warm up.",
            inst.name, account.public.username
        ),
    );

    let mut child = cmd.spawn().map_err(|e| {
        let hint = diagnose_horizon_failure(None, &e.to_string()).unwrap_or_default();
        LauncherError::Other(format!(
            "Failed to start horizon-client executable: {e}. {hint}"
        ))
    })?;

    if let (Some(token), Some(mut stdin)) = (msa_token, child.stdin.take()) {
        let session_json = serde_json::json!({
            "name": account.public.username,
            "uuid": account.public.uuid.replace('-', ""),
            "access_token": token,
            "user_type": "msa",
        })
        .to_string();
        let _ = stdin.write_all(session_json.as_bytes()).await;
        let _ = stdin.shutdown().await;
    }

    let pid = child.id().unwrap_or(0);
    proc_mgr.register_pid(&inst.id, pid);
    proc_mgr.set_status(&inst.id, "running");
    status_cb(InstanceStatusEvent {
        instance_id: inst.id.clone(),
        status: "running".into(),
        exit_code: None,
        crash_hint: None,
    });
    if let Some(ref rpc) = discord_rpc {
        rpc.set_playing(
            inst.id.clone(),
            inst.name.clone(),
            inst.mc_version.clone(),
            "Horizon Rust".into(),
            active_server.clone(),
            settings.privacy_share_server,
            settings.discord_rpc_enabled,
        );
    }

    let stderr_tail = Arc::new(Mutex::new(VecDeque::<String>::with_capacity(24)));
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let inst_id_out = inst.id.clone();
    let pm_out = proc_mgr.clone();
    let cb_out = log_cb.clone();
    if let Some(out) = stdout {
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let ev = GameLogEvent {
                    instance_id: inst_id_out.clone(),
                    line,
                    level: "info".into(),
                };
                pm_out.push_log(&ev);
                cb_out(ev);
            }
        });
    }
    let inst_id_err = inst.id.clone();
    let pm_err = proc_mgr.clone();
    let cb_err = log_cb.clone();
    let err_tail_writer = stderr_tail.clone();
    if let Some(err) = stderr {
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                {
                    let mut guard = err_tail_writer.lock().expect("stderr tail lock");
                    if guard.len() >= 24 {
                        guard.pop_front();
                    }
                    guard.push_back(line.clone());
                }
                let ev = GameLogEvent {
                    instance_id: inst_id_err.clone(),
                    line,
                    level: "error".into(),
                };
                pm_err.push_log(&ev);
                cb_err(ev);
            }
        });
    }

    let started = Instant::now();
    let inst_id_wait = inst.id.clone();
    let storage_base = storage.base_dir();
    let ram_default = settings.default_ram_mb;
    let preset_default = settings.default_jvm_preset.clone();
    let disable_playtime = settings.disable_playtime_tracking;

    tokio::spawn(async move {
        let exit_code = child.wait().await.ok().and_then(|s| s.code());
        let elapsed = started.elapsed().as_secs() as i64;
        if elapsed > 0 {
            if let Ok(db) = Storage::open(storage_base, ram_default, &preset_default) {
                let _ = db.record_play_session(&inst_id_wait, elapsed, !disable_playtime);
            }
        }
        proc_mgr.unregister_pid(&inst_id_wait);
        proc_mgr.set_status(&inst_id_wait, "stopped");
        if let Some(ref rpc) = discord_rpc {
            rpc.clear_for_instance(&inst_id_wait);
        }
        let tail_joined = stderr_tail
            .lock()
            .expect("stderr tail lock")
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        let crash_hint = if exit_code.unwrap_or(0) != 0 {
            diagnose_horizon_failure(exit_code, &tail_joined)
        } else {
            None
        };
        status_cb(InstanceStatusEvent {
            instance_id: inst_id_wait,
            status: "stopped".into(),
            exit_code,
            crash_hint,
        });
    });

    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_html_boilerplate_from_horizon_release_notes() {
        let raw = r#"<h1>Want to play? Download the <a href="https://playhorizon.dev">Horizon launcher</a>.</h1>
<h1>Do NOT run the files below. They will not work on their own.</h1>
<p>The launcher installs this version and keeps it up to date. You need your own copy of Minecraft.</p>"#;
        let clean = summarize_release_body(Some(raw));
        assert!(!clean.contains('<'));
        assert!(!clean.contains("Do NOT run"));
        assert!(clean.contains("Native Rust client build"));

        let with_note = "<h1>Want to play?</h1>\n<p>Improved Vulkan chunk meshing and faster audio loading.</p>";
        let clean2 = summarize_release_body(Some(with_note));
        assert_eq!(clean2, "Improved Vulkan chunk meshing and faster audio loading.");
    }

    #[test]
    fn filters_horizon_game_tags_and_parses_sha256sums() {
        assert!(is_horizon_game_tag("v0.3.0"));
        assert!(is_horizon_game_tag("nightly"));
        assert!(is_horizon_game_tag("nightly-2026-11-22"));
        assert!(!is_horizon_game_tag("launcher@0.2.109"));
        assert!(!is_horizon_game_tag("launcher-v0.16.0"));
        assert!(!is_horizon_game_tag("sdk-f1bb66f"));
        assert!(!is_horizon_game_tag("nightly-source/2026-11-22-f1bb66f"));

        let sums = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  horizon-linux-x86_64.tar.gz\n\
                    0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *horizon-windows-x64.zip\n";
        assert_eq!(
            parse_sha256sums_for_asset(sums, "horizon-windows-x64.zip").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(parse_sha256sums_for_asset(sums, "missing.zip"), None);
    }

    #[test]
    fn detects_rolling_nightly_updates_by_timestamp_and_name() {
        let latest = HorizonReleaseInfo {
            tag: "nightly".into(),
            name: "Nightly 2026-12-13 · abcdef0".into(),
            asset_name: "horizon-windows-x64.zip".into(),
            download_url: "https://example.invalid/a.zip".into(),
            size_bytes: 123,
            published_at: "2026-12-13T10:00:00Z".into(),
            prerelease: true,
            body: String::new(),
            html_url: String::new(),
            is_installed: false,
        };
        let older_meta = InstalledHorizonMeta {
            tag: "nightly".into(),
            name: "Nightly 2026-11-22 · f1bb66f".into(),
            published_at: "2026-11-22T21:01:10Z".into(),
            asset_sha256: String::new(),
        };
        assert!(is_horizon_update_available(
            Some("nightly"),
            Some(&older_meta),
            Some(&latest)
        ));

        let current_meta = InstalledHorizonMeta {
            tag: "nightly".into(),
            name: "Nightly 2026-12-13 · abcdef0".into(),
            published_at: "2026-12-13T10:00:00Z".into(),
            asset_sha256: String::new(),
        };
        assert!(!is_horizon_update_available(
            Some("nightly"),
            Some(&current_meta),
            Some(&latest)
        ));
    }

    #[test]
    fn discovers_official_minecraft_dir_with_version_files() {
        let base = std::env::temp_dir().join(format!("conq_mc_off_{}", uuid::Uuid::new_v4()));
        let vdir = base.join("versions").join("26.3");
        std::fs::create_dir_all(&vdir).unwrap();
        std::fs::write(vdir.join("26.3.json"), b"{}").unwrap();
        std::fs::write(vdir.join("26.3.jar"), b"jar").unwrap();

        let (found_dir, has_mc) =
            discover_official_minecraft_dir(Some(base.to_str().unwrap()), "26.3");
        assert_eq!(found_dir.as_deref(), Some(base.as_path()));
        assert!(has_mc);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn finds_horizon_bundle_flat_and_nested() {
        let base = std::env::temp_dir().join(format!("conq_hb_{}", uuid::Uuid::new_v4()));
        let flat = base.join("flat");
        std::fs::create_dir_all(&flat).unwrap();
        std::fs::write(flat.join(HORIZON_PREPARE_EXE), b"p").unwrap();
        std::fs::write(flat.join(HORIZON_CLIENT_EXE), b"c").unwrap();
        std::fs::write(flat.join("research-lock.json"), b"{}").unwrap();

        let b1 = find_horizon_bundle(&flat).expect("flat bundle");
        assert_eq!(b1.root_dir, flat);
        assert_eq!(b1.prepare_bin, flat.join(HORIZON_PREPARE_EXE));
        assert_eq!(b1.client_bin, flat.join(HORIZON_CLIENT_EXE));

        let nested_outer = base.join("nested");
        let nested_inner = nested_outer.join("horizon-windows-x64");
        std::fs::create_dir_all(&nested_inner).unwrap();
        std::fs::write(nested_inner.join(HORIZON_PREPARE_EXE), b"p").unwrap();
        std::fs::write(nested_inner.join(HORIZON_CLIENT_EXE), b"c").unwrap();
        std::fs::write(nested_inner.join("research-lock.json"), b"{}").unwrap();

        let b2 = find_horizon_bundle(&nested_outer).expect("nested bundle");
        assert_eq!(b2.root_dir, nested_inner);
        assert_eq!(b2.client_bin, nested_inner.join(HORIZON_CLIENT_EXE));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn parses_prepare_progress_json_lines() {
        assert_eq!(
            parse_prepare_progress_line(r#"{"fraction":0.42}"#),
            Some(HorizonPrepareEvent::Fraction(0.42))
        );
        assert_eq!(
            parse_prepare_progress_line(r#"{"message":"Exporting blocks"}"#),
            Some(HorizonPrepareEvent::Message("Exporting blocks".into()))
        );
        assert_eq!(
            parse_prepare_progress_line(r#"{"error":"Java 25 needed"}"#),
            Some(HorizonPrepareEvent::Error("Java 25 needed".into()))
        );
        assert_eq!(parse_prepare_progress_line("plain non-json text"), None);
    }

    #[test]
    fn builds_horizon_client_args_without_leaking_tokens() {
        let res = PathBuf::from("C:/prepared");
        let game = PathBuf::from("C:/inst");
        let msa_args = build_horizon_client_args(
            &res,
            &game,
            1280,
            720,
            false,
            true,
            "PlayerOne",
            Some("play.conquestmc.top"),
            None,
        );
        assert!(msa_args.iter().any(|a| a == "--session-stdin"));
        assert!(msa_args.iter().any(|a| a == "--quickPlayMultiplayer"));
        assert!(!msa_args.iter().any(|a| a.contains("SECRET_TOKEN")));

        let off_sp = build_horizon_client_args(
            &res,
            &game,
            1280,
            720,
            true,
            false,
            "OfflineHero",
            None,
            None,
        );
        assert!(off_sp.iter().any(|a| a == "--fullscreen"));
        assert!(off_sp.iter().any(|a| a == "--name"));
        assert!(off_sp.iter().any(|a| a == "OfflineHero"));
        assert!(!off_sp.iter().any(|a| a == "--developer-single-player"));
        assert!(!off_sp.iter().any(|a| a == "--session-stdin"));

        let off_mp = build_horizon_client_args(
            &res,
            &game,
            1280,
            720,
            false,
            false,
            "OfflineHero",
            Some("play.conquestmc.top"),
            None,
        );
        assert!(off_mp.iter().any(|a| a == "--name"));
        assert!(off_mp.iter().any(|a| a == "OfflineHero"));
        assert!(!off_mp.iter().any(|a| a == "--developer-single-player"));

        let world_args = build_horizon_client_args(
            &res,
            &game,
            1280,
            720,
            false,
            false,
            "OfflineHero",
            Some("play.conquestmc.top"),
            Some("New World"),
        );
        assert!(world_args.iter().any(|a| a == "--quickPlaySingleplayer"));
        assert!(world_args.iter().any(|a| a == "New World"));
        assert!(!world_args.iter().any(|a| a == "--quickPlayMultiplayer"));
    }

    #[test]
    fn diagnoses_windows_smart_app_control_and_null_device() {
        let nul_hint = diagnose_horizon_failure(
            Some(1),
            "failed to open NUL device for child stdin: The system cannot find the file specified. (os error 2)",
        );
        assert!(nul_hint.as_deref().unwrap_or("").contains("null"));

        let sac_hint = diagnose_horizon_failure(
            Some(1),
            "Application Control policy has blocked this file (os error 4551)",
        );
        assert!(sac_hint.as_deref().unwrap_or("").contains("Smart App Control"));

        let bad_arg = diagnose_horizon_failure(Some(2), "Horizon: --unknown: unexpected option");
        assert!(bad_arg.as_deref().unwrap_or("").contains("Launch API"));
    }

    #[test]
    fn resolves_official_minecraft_dirs_per_os() {
        let mac = official_minecraft_candidates_for_os("macos", Some(Path::new("/Users/alex")), None);
        assert!(mac
            .iter()
            .any(|p| p.ends_with("Library/Application Support/minecraft")));

        let lin = official_minecraft_candidates_for_os("linux", Some(Path::new("/home/alex")), None);
        assert!(lin.iter().any(|p| p == Path::new("/home/alex/.minecraft")));
        assert!(lin
            .iter()
            .any(|p| p.ends_with(".var/app/com.mojang.Minecraft/.minecraft")));

        let win_appdata = Path::new(r"C:\Users\alex\AppData\Roaming");
        let win = official_minecraft_candidates_for_os("windows", None, Some(win_appdata));
        assert!(win.iter().any(|p| p == &win_appdata.join(".minecraft")));
    }

    #[test]
    fn diagnoses_win7_entry_point_and_selects_win7_repo() {
        let ep = diagnose_horizon_failure(Some(-1073741511), "");
        let ep_msg = ep.as_deref().unwrap_or("");
        assert!(ep_msg.contains("[HORIZON_WIN7_INCOMPAT]"));
        assert!(ep_msg.contains("VxKex-NEXT"));

        let dll = diagnose_horizon_failure(Some(-1073741515), "");
        assert!(dll.as_deref().unwrap_or("").contains("[HORIZON_WIN7_INCOMPAT]"));

        assert_eq!(
            select_horizon_release_source(true, true),
            (HORIZON_WIN7_REPO, HORIZON_WIN7_ASSET)
        );
        assert_eq!(
            select_horizon_release_source(true, false),
            (HORIZON_REPO, platform_game_asset_name())
        );
    }

    #[test]
    fn detects_win8_imports_in_synthetic_pe32_plus() {
        let make_pe = |dll: &str| -> Vec<u8> {
            let mut buf = vec![0u8; 0x600];
            buf[0..2].copy_from_slice(b"MZ");
            buf[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
            buf[0x80..0x84].copy_from_slice(b"PE\0\0");
            buf[0x84 + 2..0x84 + 4].copy_from_slice(&1u16.to_le_bytes()); // 1 section
            buf[0x84 + 16..0x84 + 18].copy_from_slice(&240u16.to_le_bytes()); // opt_size
            let opt = 0x80 + 24;
            buf[opt..opt + 2].copy_from_slice(&0x20Bu16.to_le_bytes()); // PE32+
            buf[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes()); // num_rvas
            // DataDirectory[1] = RVA 0x1000, size 40
            buf[opt + 112 + 8..opt + 112 + 12].copy_from_slice(&0x1000u32.to_le_bytes());
            buf[opt + 112 + 12..opt + 112 + 16].copy_from_slice(&40u32.to_le_bytes());
            // Section header .rdata -> VA 0x1000, raw 0x200, size 0x400
            let sec = opt + 240;
            buf[sec + 8..sec + 12].copy_from_slice(&0x400u32.to_le_bytes());
            buf[sec + 12..sec + 16].copy_from_slice(&0x1000u32.to_le_bytes());
            buf[sec + 16..sec + 20].copy_from_slice(&0x400u32.to_le_bytes());
            buf[sec + 20..sec + 24].copy_from_slice(&0x200u32.to_le_bytes());
            // Import descriptor at raw 0x200: name RVA 0x1040 (raw 0x240)
            buf[0x200 + 12..0x200 + 16].copy_from_slice(&0x1040u32.to_le_bytes());
            let name_bytes = dll.as_bytes();
            buf[0x240..0x240 + name_bytes.len()].copy_from_slice(name_bytes);
            buf[0x240 + name_bytes.len()] = 0;
            buf
        };
        let base = std::env::temp_dir().join(format!("conq_pe_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&base).unwrap();
        let bad = base.join("bad.exe");
        let ok = base.join("ok.exe");
        std::fs::write(&bad, make_pe("bcryptprimitives.dll")).unwrap();
        std::fs::write(&ok, make_pe("KERNEL32.dll")).unwrap();
        assert!(pe_has_win8_imports(&bad));
        assert!(!pe_has_win8_imports(&ok));
        let _ = std::fs::remove_dir_all(base);
    }
}
