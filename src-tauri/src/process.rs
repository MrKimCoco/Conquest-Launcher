use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::auth::refresh_msa_account;
use crate::downloader::{is_cancelled, ProgressCallback, TaskRegistry};
use crate::error::{AppResult, LauncherError};
use crate::gpu::{apply_gpu_env_vars, apply_windows_gpu_preference, resolve_effective_gpu_mode};
use crate::java::{probe_java_binary, required_java_major, scan_system_javas};
use crate::loaders::{resolve_and_prepare_loader, resolve_and_prepare_loader_with_vanilla};
use crate::models::{
    AccountRecord, AppSettings, DownloadProgressEvent, GameLogEvent, Instance,
    InstanceStatusEvent, QuickPlayUpdatedEvent,
};
use crate::mojang::{
    ensure_client_and_assets, ensure_client_and_assets_with_mode, rules_match_current_os,
    VersionJson,
};
use crate::social::DiscordRpcManager;
use crate::storage::Storage;
use crate::system::resolve_jvm_args;

pub type LogCallback = Arc<dyn Fn(GameLogEvent) + Send + Sync>;
pub type StatusCallback = Arc<dyn Fn(InstanceStatusEvent) + Send + Sync>;
pub type QuickPlayCallback = Arc<dyn Fn(QuickPlayUpdatedEvent) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchTarget {
    Normal,
    QuickPlayMultiplayer(String),
    QuickPlaySingleplayer(String),
}

const DISK_PREP_CACHE_SCHEMA: u32 = 1;

#[derive(Clone, Serialize, Deserialize)]
pub struct CachedLaunchPrep {
    #[serde(default)]
    pub schema_version: u32,
    pub profile: VersionJson,
    pub vanilla: VersionJson,
    pub resolved_loader_ver: Option<String>,
    pub classpath: Vec<PathBuf>,
    pub natives_dir: PathBuf,
    pub client_jar: PathBuf,
    #[serde(default)]
    pub asset_index_path: Option<PathBuf>,
}

fn fnv1a_64_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in input.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn disk_prep_cache_dir(meta_root: &Path) -> PathBuf {
    meta_root.join("prep_cache_v1")
}

fn disk_prep_cache_path(meta_root: &Path, key: &str) -> PathBuf {
    disk_prep_cache_dir(meta_root).join(format!("{}.json", fnv1a_64_hex(key)))
}

fn is_valid_cached_prep(c: &CachedLaunchPrep) -> bool {
    c.schema_version == DISK_PREP_CACHE_SCHEMA
        && c.client_jar.is_file()
        && c.natives_dir.is_dir()
        && c.asset_index_path.as_ref().is_none_or(|p| p.is_file())
        && !c.classpath.is_empty()
        && c.classpath.iter().all(|p| p.is_file())
}

pub fn load_disk_prep_cache(meta_root: &Path, key: &str) -> Option<CachedLaunchPrep> {
    let path = disk_prep_cache_path(meta_root, key);
    let raw = std::fs::read(&path).ok()?;
    let prep: CachedLaunchPrep = serde_json::from_slice(&raw).ok()?;
    if is_valid_cached_prep(&prep) {
        Some(prep)
    } else {
        let _ = std::fs::remove_file(&path);
        None
    }
}

pub fn save_disk_prep_cache(meta_root: &Path, key: &str, prep: &CachedLaunchPrep) {
    let dir = disk_prep_cache_dir(meta_root);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = disk_prep_cache_path(meta_root, key);
    if let Ok(bytes) = serde_json::to_vec(prep) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            if std::fs::rename(&tmp, &path).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
}

pub fn clear_disk_prep_cache(meta_root: &Path) {
    let _ = std::fs::remove_dir_all(disk_prep_cache_dir(meta_root));
}

pub fn resolve_launch_java_executable(java_path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if java_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("java.exe"))
        {
            let javaw = java_path.with_file_name("javaw.exe");
            if javaw.is_file() {
                return javaw;
            }
        }
    }
    java_path.to_path_buf()
}

pub const WINDOWS_LAUNCH_CREATION_FLAGS: u32 = 0x0800_0000 | 0x0000_8000;

pub fn should_fallback_zgc_for_low_memory(
    jvm_preset: &str,
    ram_mb: u32,
    available_ram_mb: u64,
) -> bool {
    jvm_preset.trim().eq_ignore_ascii_case("conquest_zgc")
        && available_ram_mb > 0
        && available_ram_mb < (ram_mb as u64).saturating_add(1536)
}

/// Non-blocking pre-warm called when an instance is selected on the Play deck:
/// hydrates the in-memory prep cache from disk so clicking Play spawns Java in < 10 ms.
pub fn warm_launch_prep_cache(
    storage: &Storage,
    procs: &ProcessManager,
    instance_id: &str,
) -> bool {
    let Ok(Some(inst)) = storage.get_instance(instance_id) else {
        return false;
    };
    if inst.engine.eq_ignore_ascii_case("horizon") {
        return false;
    }
    let meta_root = storage.meta_root();
    let key = format!(
        "{}|{}|{}|{}",
        meta_root.display(),
        inst.loader,
        inst.mc_version,
        inst.loader_version.as_deref().unwrap_or("")
    );
    if procs.get_prep_cache(&key).is_some_and(|c| is_valid_cached_prep(&c)) {
        return true;
    }
    if let Some(disk) = load_disk_prep_cache(&meta_root, &key) {
        procs.set_prep_cache(key, disk);
        return true;
    }
    false
}

pub struct ProcessManager {
    logs: Mutex<HashMap<String, VecDeque<GameLogEvent>>>,
    pids: Mutex<HashMap<String, u32>>,
    statuses: Mutex<HashMap<String, String>>,
    prep_cache: Mutex<HashMap<String, CachedLaunchPrep>>,
}

impl Default for ProcessManager {
    fn default() -> Self {
        Self {
            logs: Mutex::new(HashMap::new()),
            pids: Mutex::new(HashMap::new()),
            statuses: Mutex::new(HashMap::new()),
            prep_cache: Mutex::new(HashMap::new()),
        }
    }
}

impl ProcessManager {
    pub fn push_log(&self, ev: &GameLogEvent) {
        let mut guard = self.logs.lock().expect("logs lock");
        let buf = guard.entry(ev.instance_id.clone()).or_default();
        buf.push_back(ev.clone());
        while buf.len() > 1200 {
            buf.pop_front();
        }
    }

    pub fn get_logs(&self, instance_id: &str) -> Vec<GameLogEvent> {
        let guard = self.logs.lock().expect("logs lock");
        guard
            .get(instance_id)
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear_logs(&self, instance_id: &str) {
        let mut guard = self.logs.lock().expect("logs lock");
        guard.remove(instance_id);
    }

    pub fn set_status(&self, instance_id: &str, status: &str) {
        let mut guard = self.statuses.lock().expect("status lock");
        guard.insert(instance_id.to_string(), status.to_string());
    }

    /// Atomically claim launch ownership unless this instance is already preparing or running.
    pub fn try_begin_launch(&self, instance_id: &str) -> bool {
        let has_pid = self.pids.lock().expect("pids lock").contains_key(instance_id);
        let mut guard = self.statuses.lock().expect("status lock");
        let current = guard.get(instance_id).map(String::as_str);
        if has_pid || matches!(current, Some("preparing" | "running")) {
            return false;
        }
        guard.insert(instance_id.to_string(), "preparing".to_string());
        true
    }

    pub fn all_statuses(&self) -> HashMap<String, String> {
        self.statuses.lock().expect("status lock").clone()
    }

    pub fn register_pid(&self, instance_id: &str, pid: u32) {
        self.pids
            .lock()
            .expect("pid lock")
            .insert(instance_id.to_string(), pid);
    }

    pub fn unregister_pid(&self, instance_id: &str) {
        self.pids.lock().expect("pid lock").remove(instance_id);
    }

    pub fn get_prep_cache(&self, key: &str) -> Option<CachedLaunchPrep> {
        self.prep_cache
            .lock()
            .expect("prep_cache lock")
            .get(key)
            .cloned()
    }

    pub fn set_prep_cache(&self, key: String, val: CachedLaunchPrep) {
        let mut guard = self.prep_cache.lock().expect("prep_cache lock");
        if guard.len() >= 16 && !guard.contains_key(&key) {
            guard.clear();
        }
        guard.insert(key, val);
    }

    pub fn clear_prep_cache(&self) {
        self.prep_cache.lock().expect("prep_cache lock").clear();
    }

    pub fn stop_instance(&self, instance_id: &str) -> AppResult<()> {
        let pid = self
            .pids
            .lock()
            .expect("pid lock")
            .get(instance_id)
            .copied()
            .ok_or_else(|| LauncherError::NotFound("Instance is not currently running".into()))?;

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut cmd = std::process::Command::new("taskkill");
            cmd.args(["/PID", &pid.to_string(), "/T", "/F"]);
            cmd.creation_flags(0x0800_0000);
            cmd.status()?;
        }
        #[cfg(not(windows))]
        {
            let _ = std::process::Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status();
        }
        Ok(())
    }
}

pub fn classify_crash_hint(lines: &[GameLogEvent]) -> Option<String> {
    let mut joined = String::new();
    for l in lines.iter().rev().take(120) {
        joined.push_str(&l.line);
        joined.push('\n');
    }
    let lower = joined.to_ascii_lowercase();
    if lower.contains("outofmemoryerror") || lower.contains("java heap space") {
        Some("Crash cause: OutOfMemoryError — increase RAM allocation in Instance Settings.".into())
    } else if lower.contains("unsupportedclassversionerror") {
        Some("Crash cause: Wrong Java version for this mod/Minecraft build — switch Java runtime in Settings.".into())
    } else if lower.contains("missing or unsupported mandatory dependencies")
        || lower.contains("modresolutionexception")
        || lower.contains("could not find required mod")
    {
        Some("Crash cause: Missing required mod dependency — check the mod list in the console lines above.".into())
    } else if lower.contains("mixinapplyerror") || lower.contains("critical injection failure") {
        Some("Crash cause: Mod Mixin conflict — try disabling incompatible mods one by one.".into())
    } else if lower.contains("glfw error") || lower.contains("pixel format not accelerated") {
        Some("Crash cause: OpenGL / GPU driver failure — update graphics drivers.".into())
    } else {
        None
    }
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    if nb.is_empty() {
        return true;
    }
    if hb.len() < nb.len() {
        return false;
    }
    hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb))
}

pub fn classify_log_level(line: &str) -> &'static str {
    if contains_ascii_ci(line, "/ERROR]")
        || contains_ascii_ci(line, "/FATAL]")
        || contains_ascii_ci(line, "EXCEPTION IN THREAD")
        || contains_ascii_ci(line, "CAUSED BY:")
    {
        "error"
    } else if contains_ascii_ci(line, "/WARN]") {
        "warn"
    } else {
        "info"
    }
}

fn supports_modern_quick_play(mc_version: &str) -> bool {
    let trimmed = mc_version.trim().to_ascii_lowercase();
    if let Some((yr, rest)) = trimmed.split_once('w') {
        if let (Ok(y), Ok(w)) = (
            yr.parse::<u32>(),
            rest.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u32>(),
        ) {
            return y > 23 || (y == 23 && w >= 14);
        }
    }
    let parts: Vec<u32> = trimmed
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .take(3)
        .filter_map(|s| s.parse::<u32>().ok())
        .collect();
    if let Some(&major) = parts.first() {
        if major >= 26 {
            return true;
        }
        let minor = *parts.get(1).unwrap_or(&0);
        return major == 1 && minor >= 20;
    }
    true
}

/// Parses vanilla, Fabric, Forge, and NeoForge Minecraft connection log lines such as:
/// - `[12:00:00] [Render thread/INFO]: Connecting to play.example.net, 25565`
/// - `[12:00:00] [Connector #1/INFO]: Connecting to mc.conquestmc.top., 25570`
/// - `[12:00:00] [Render thread/INFO]: Connecting to play.example.net:25566`
pub fn parse_connecting_server_from_log_line(line: &str) -> Option<String> {
    let marker = "Connecting to ";
    let idx = line.find(marker)?;
    let rest = line[idx + marker.len()..].trim();
    if rest.is_empty() {
        return None;
    }

    let (raw_host, raw_port) = if let Some((h, p)) = rest.split_once(',') {
        (h.trim(), Some(p.trim()))
    } else if let Some((h, p)) = rest.rsplit_once(':') {
        // Distinguish IPv6 vs host:port
        if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() {
            (h.trim(), Some(p.trim()))
        } else {
            (rest, None)
        }
    } else {
        (rest, None)
    };

    let host = raw_host
        .trim_matches(|c: char| c.is_whitespace() || c == '\'' || c == '"' || c == '[' || c == ']')
        .trim_end_matches('.')
        .trim();
    if host.is_empty()
        || host.contains(' ')
        || host.contains('/')
        || host.starts_with('<')
        || host.eq_ignore_ascii_case("localhost") && raw_port.is_none()
    {
        return None;
    }

    let port = raw_port.and_then(|p| {
        let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<u16>().ok()
    });

    match port {
        Some(25565) | None => Some(host.to_string()),
        Some(p) => Some(format!("{host}:{p}")),
    }
}

pub fn scan_latest_log_for_server(instance_dir: &Path) -> Option<String> {
    let log_path = instance_dir.join("logs").join("latest.log");
    let raw = std::fs::read_to_string(log_path).ok()?;
    let mut found = None;
    for line in raw.lines().rev().take(600) {
        if let Some(srv) = parse_connecting_server_from_log_line(line) {
            found = Some(srv);
            break;
        }
    }
    found
}

pub fn build_launch_args(
    inst: &Instance,
    profile: &VersionJson,
    vanilla_json: &VersionJson,
    classpath: &[PathBuf],
    natives_dir: &Path,
    meta_root: &Path,
    account: &AccountRecord,
    java_major: u32,
    logical_cores: usize,
    settings: Option<&AppSettings>,
) -> (Vec<String>, Vec<String>) {
    let default_target = inst
        .quick_play_server
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| LaunchTarget::QuickPlayMultiplayer(s.to_string()))
        .unwrap_or(LaunchTarget::Normal);
    build_launch_args_with_target(
        inst,
        profile,
        vanilla_json,
        classpath,
        natives_dir,
        meta_root,
        account,
        java_major,
        logical_cores,
        16384,
        settings,
        &default_target,
    )
}

pub(crate) fn apply_platform_jvm_flags(jvm_args: &mut Vec<String>, target_os: &str) {
    if target_os == "macos" {
        jvm_args.retain(|a| a != "-XstartOnFirstThread");
        jvm_args.insert(0, "-XstartOnFirstThread".to_string());
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_launch_args_with_target(
    inst: &Instance,
    profile: &VersionJson,
    vanilla_json: &VersionJson,
    classpath: &[PathBuf],
    natives_dir: &Path,
    meta_root: &Path,
    account: &AccountRecord,
    java_major: u32,
    logical_cores: usize,
    _available_ram_mb: u64,
    settings: Option<&AppSettings>,
    target: &LaunchTarget,
) -> (Vec<String>, Vec<String>) {
    let cp_sep = if cfg!(windows) { ";" } else { ":" };
    let cp_str = classpath
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(cp_sep);

    let extra_custom = match settings {
        Some(s) if !s.default_jvm_args.trim().is_empty() && !inst.jvm_args.trim().is_empty() => {
            format!("{} {}", s.default_jvm_args.trim(), inst.jvm_args.trim())
        }
        Some(s) if !s.default_jvm_args.trim().is_empty() => s.default_jvm_args.trim().to_string(),
        _ => inst.jvm_args.clone(),
    };

    let effective_preset = if should_fallback_zgc_for_low_memory(
        &inst.jvm_preset,
        inst.ram_mb,
        _available_ram_mb,
    ) {
        "modpack_g1gc"
    } else {
        &inst.jvm_preset
    };

    let mut jvm_args = resolve_jvm_args(
        effective_preset,
        java_major,
        inst.ram_mb,
        logical_cores,
        &extra_custom,
    );

    let asset_index_id = vanilla_json
        .asset_index
        .as_ref()
        .map(|a| a.id.clone())
        .or_else(|| vanilla_json.assets.clone())
        .unwrap_or_else(|| "legacy".into());

    let win_w = inst
        .window_width
        .or_else(|| settings.map(|s| s.window_width))
        .unwrap_or(1280)
        .clamp(640, 7680);
    let win_h = inst
        .window_height
        .or_else(|| settings.map(|s| s.window_height))
        .unwrap_or(720)
        .clamp(480, 4320);

    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("${auth_player_name}", account.public.username.clone());
    vars.insert("${version_name}", profile.id.clone());
    vars.insert("${game_directory}", inst.dir_path.clone());
    vars.insert(
        "${assets_root}",
        meta_root.join("assets").to_string_lossy().to_string(),
    );
    vars.insert("${assets_index_name}", asset_index_id.clone());
    vars.insert("${auth_uuid}", account.public.uuid.clone());
    vars.insert(
        "${auth_access_token}",
        account
            .access_token
            .clone()
            .unwrap_or_else(|| "0".to_string()),
    );
    vars.insert("${clientid}", account.public.id.clone());
    vars.insert(
        "${auth_xuid}",
        if account.public.kind == "msa" {
            account.public.uuid.clone()
        } else {
            "0".to_string()
        },
    );
    vars.insert("${resolution_width}", win_w.to_string());
    vars.insert("${resolution_height}", win_h.to_string());
    vars.insert(
        "${user_type}",
        if account.public.kind == "msa" {
            "msa".to_string()
        } else {
            "legacy".to_string()
        },
    );
    vars.insert("${version_type}", "Conquest Launcher".to_string());
    vars.insert("${natives_directory}", natives_dir.to_string_lossy().to_string());
    vars.insert("${launcher_name}", "ConquestLauncher".to_string());
    vars.insert("${launcher_version}", "2.0.0".to_string());
    vars.insert("${classpath}", cp_str.clone());
    vars.insert(
        "${library_directory}",
        meta_root.join("libraries").to_string_lossy().to_string(),
    );
    vars.insert("${classpath_separator}", cp_sep.to_string());

    // Process loader/vanilla JVM args (e.g. NeoForge module-path/add-opens!)
    let mut has_cp_flag = false;
    if let Some(args_obj) = &profile.arguments {
        for raw_item in &args_obj.jvm {
            for token in expand_arg_item(raw_item, &[]) {
                let mut val = token;
                for (k, v) in &vars {
                    val = val.replace(k, v);
                }
                if val.starts_with("-DignoreList=") && crate::mojang::uses_bootstrap_client_loader(profile) {
                    let vanilla_jar_name = format!("{}.jar", vanilla_json.id);
                    let already_listed = val
                        .trim_start_matches("-DignoreList=")
                        .split(',')
                        .any(|entry| entry.trim() == vanilla_jar_name);
                    if !already_listed {
                        if !val.ends_with(',') && val != "-DignoreList=" {
                            val.push(',');
                        }
                        val.push_str(&vanilla_jar_name);
                    }
                }
                if val == "-cp" || val == "-classpath" {
                    has_cp_flag = true;
                }
                // Avoid forcing duplicate tiny memory flags if preset already sets -Xmx/-Xms
                if val.starts_with("-Xmx") || val.starts_with("-Xms") {
                    continue;
                }
                jvm_args.push(val);
            }
        }
    }
    if !has_cp_flag {
        jvm_args.push(format!("-Djava.library.path={}", natives_dir.to_string_lossy()));
        jvm_args.push("-cp".into());
        jvm_args.push(cp_str);
    }

    let mut game_args = Vec::new();
    if let Some(args_obj) = &profile.arguments {
        for raw_item in &args_obj.game {
            for token in expand_arg_item(raw_item, &[]) {
                let mut val = token;
                for (k, v) in &vars {
                    val = val.replace(k, v);
                }
                game_args.push(val);
            }
        }
    } else if let Some(legacy_line) = &profile.minecraft_arguments {
        for token in legacy_line.split_whitespace() {
            let mut val = token.to_string();
            for (k, v) in &vars {
                val = val.replace(k, v);
            }
            game_args.push(val);
        }
        game_args.push("--userProperties".into());
        game_args.push("{}".into());
    }

    match target {
        LaunchTarget::QuickPlayMultiplayer(raw_server) => {
            let server = raw_server.trim();
            if !server.is_empty() {
                if supports_modern_quick_play(&inst.mc_version) {
                    game_args.push("--quickPlayMultiplayer".into());
                    game_args.push(server.to_string());
                } else {
                    let (host, port) = server.split_once(':').unwrap_or((server, "25565"));
                    game_args.push("--server".into());
                    game_args.push(host.to_string());
                    game_args.push("--port".into());
                    game_args.push(port.to_string());
                }
            }
        }
        LaunchTarget::QuickPlaySingleplayer(raw_world) => {
            let world = raw_world.trim();
            if !world.is_empty()
                && supports_modern_quick_play(&inst.mc_version)
                && !game_args.iter().any(|a| a == "--quickPlaySingleplayer")
            {
                game_args.push("--quickPlaySingleplayer".into());
                game_args.push(world.to_string());
            }
        }
        LaunchTarget::Normal => {}
    }

    if !game_args.iter().any(|a| a == "--width") {
        game_args.push("--width".into());
        game_args.push(win_w.to_string());
    }
    if !game_args.iter().any(|a| a == "--height") {
        game_args.push("--height".into());
        game_args.push(win_h.to_string());
    }
    let use_fs = inst.fullscreen || settings.map(|s| s.fullscreen).unwrap_or(false);
    if use_fs && !game_args.iter().any(|a| a == "--fullscreen") {
        game_args.push("--fullscreen".into());
    }

    // Apply & deduplicate platform JVM flags after both custom args and manifest rules expand.
    apply_platform_jvm_flags(&mut jvm_args, std::env::consts::OS);

    (jvm_args, game_args)
}

fn expand_arg_item(item: &serde_json::Value, features: &[&str]) -> Vec<String> {
    if let Some(s) = item.as_str() {
        return vec![s.to_string()];
    }
    if let Some(obj) = item.as_object() {
        if let Some(rules_val) = obj.get("rules") {
            if let Ok(rules) = serde_json::from_value::<Vec<crate::mojang::RuleEntry>>(rules_val.clone()) {
                if !rules_match_current_os(&rules, features) {
                    return vec![];
                }
            }
        }
        if let Some(v) = obj.get("value") {
            if let Some(s) = v.as_str() {
                return vec![s.to_string()];
            }
            if let Some(arr) = v.as_array() {
                return arr
                    .iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect();
            }
        }
    }
    vec![]
}

pub fn is_java_major_compatible(installed: u32, required: u32) -> bool {
    if required <= 21 {
        installed == required
    } else {
        installed >= required
    }
}

pub async fn resolve_java_for_instance(
    client: &reqwest::Client,
    storage: &Storage,
    inst: &Instance,
    settings: &AppSettings,
    req_java: u32,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
    emit_log: &(dyn Fn(String) + Send + Sync),
) -> AppResult<crate::models::JavaRuntime> {
    let explicit_inst = inst
        .java_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty() && Path::new(p).is_file())
        .and_then(|p| probe_java_binary(Path::new(p), false));
    if let Some(rt) = explicit_inst {
        if !is_java_major_compatible(rt.major_version, req_java) {
            emit_log(format!(
                "Warning: Profile Java override is Java {}, but Minecraft {} requires Java {}.",
                rt.major_version, inst.mc_version, req_java
            ));
        }
        return Ok(rt);
    }

    let explicit_global = Some(settings.default_java_path.trim())
        .filter(|p| !p.is_empty() && Path::new(p).is_file())
        .and_then(|p| probe_java_binary(Path::new(p), false));
    if let Some(rt) = explicit_global {
        if is_java_major_compatible(rt.major_version, req_java) {
            return Ok(rt);
        }
        emit_log(format!(
            "Skipping incompatible global Java {} (Minecraft {} requires Java {}).",
            rt.major_version, inst.mc_version, req_java
        ));
    }

    // Fast path: pick an already-known compatible Java runtime from SQLite without spawning processes.
    let cached = storage.list_java_runtimes()?;
    if let Some(matched) = cached
        .iter()
        .filter(|r| Path::new(&r.path).is_file())
        .find(|r| r.managed && is_java_major_compatible(r.major_version, req_java))
        .or_else(|| {
            cached
                .iter()
                .filter(|r| Path::new(&r.path).is_file())
                .find(|r| is_java_major_compatible(r.major_version, req_java))
        })
        .cloned()
    {
        return Ok(matched);
    }

    let runtimes_root = storage.runtimes_root();
    let root_clone = runtimes_root.clone();
    let mut runtimes = tokio::task::spawn_blocking(move || scan_system_javas(&root_clone))
        .await
        .map_err(|e| LauncherError::Other(format!("Java scan task failed: {e}")))?;
    storage.replace_java_runtimes(&runtimes)?;

    if let Some(matched) = runtimes
        .iter()
        .find(|r| r.managed && is_java_major_compatible(r.major_version, req_java))
        .or_else(|| {
            runtimes
                .iter()
                .find(|r| is_java_major_compatible(r.major_version, req_java))
        })
        .cloned()
    {
        return Ok(matched);
    }

    emit_log(format!(
        "Java {req_java} not found on PC — downloading Java {req_java} ({})...",
        settings.java_source
    ));
    let installed_rt = crate::java::install_java_from_source(
        client,
        req_java,
        &settings.java_source,
        &runtimes_root,
        task_id,
        progress,
        cancel,
    )
    .await?;
    runtimes.push(installed_rt.clone());
    storage.replace_java_runtimes(&runtimes)?;
    Ok(installed_rt)
}

pub async fn repair_instance_files(
    client: &reqwest::Client,
    storage: Arc<Storage>,
    tasks: Arc<TaskRegistry>,
    instance_id: String,
    task_id: String,
    progress: Option<ProgressCallback>,
) -> AppResult<()> {
    let mut inst = storage
        .get_instance(&instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let settings = storage.get_settings()?;
    let cancel = tasks.register(&task_id);

    let res: AppResult<()> = async {
        let meta_root = storage.meta_root();
        clear_disk_prep_cache(&meta_root);
        let vanilla_json =
            crate::mojang::fetch_vanilla_version_json(client, &meta_root, &inst.mc_version).await?;
        let req_java = required_java_major(
            &inst.mc_version,
            vanilla_json.java_version.as_ref().map(|j| j.major_version),
        );
        let noop_log = |_: String| {};
        let java_rt = resolve_java_for_instance(
            client,
            &storage,
            &inst,
            &settings,
            req_java,
            &task_id,
            progress.clone(),
            Some(cancel.clone()),
            &noop_log,
        )
        .await?;

        let (profile, vanilla, resolved_loader_ver) = resolve_and_prepare_loader(
            client,
            &meta_root,
            &inst.loader,
            &inst.mc_version,
            inst.loader_version.as_deref(),
            Some(Path::new(&java_rt.path)),
            settings.max_concurrent_downloads,
            &task_id,
            progress.clone(),
            Some(cancel.clone()),
        )
        .await?;

        if resolved_loader_ver.is_some() && inst.loader_version != resolved_loader_ver {
            inst.loader_version = resolved_loader_ver;
            storage.update_instance(&inst)?;
        }

        let _ = ensure_client_and_assets_with_mode(
            client,
            &meta_root,
            &profile,
            &vanilla,
            settings.max_concurrent_downloads,
            &task_id,
            progress.clone(),
            Some(cancel.clone()),
            true,
        )
        .await?;
        Ok(())
    }
    .await;

    tasks.finish(&task_id);
    if matches!(res, Err(LauncherError::Cancelled)) {
        if let Some(cb) = &progress {
            cb(DownloadProgressEvent {
                task_id,
                stage: "cancelled".into(),
                completed: 0,
                total: 1,
                current_file: String::new(),
                percent: 0.0,
            });
        }
    }
    res
}

#[allow(clippy::too_many_arguments)]
pub async fn launch_instance(
    client: &reqwest::Client,
    storage: Arc<Storage>,
    procs: Arc<ProcessManager>,
    tasks: Arc<TaskRegistry>,
    instance_id: String,
    task_id: String,
    progress: Option<ProgressCallback>,
    log_cb: LogCallback,
    status_cb: StatusCallback,
) -> AppResult<()> {
    launch_instance_with_options(
        client,
        storage,
        procs,
        tasks,
        instance_id,
        task_id,
        None,
        LaunchTarget::Normal,
        None,
        progress,
        log_cb,
        status_cb,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn launch_instance_with_options(
    client: &reqwest::Client,
    storage: Arc<Storage>,
    procs: Arc<ProcessManager>,
    tasks: Arc<TaskRegistry>,
    instance_id: String,
    task_id: String,
    account_id: Option<String>,
    target: LaunchTarget,
    discord_rpc: Option<Arc<DiscordRpcManager>>,
    progress: Option<ProgressCallback>,
    log_cb: LogCallback,
    status_cb: StatusCallback,
    quickplay_cb: Option<QuickPlayCallback>,
) -> AppResult<()> {
    let mut inst = storage
        .get_instance(&instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;

    let emit_launcher_log = |msg: String| {
        let ev = GameLogEvent {
            instance_id: instance_id.clone(),
            line: msg,
            level: "launcher".into(),
        };
        procs.push_log(&ev);
        log_cb(ev);
    };

    if !procs.try_begin_launch(&instance_id) {
        return Err(LauncherError::Validation(
            "This instance is already launching or running.".into(),
        ));
    }

    let cancel = tasks.register(&task_id);
    procs.clear_logs(&instance_id);
    status_cb(InstanceStatusEvent {
        instance_id: instance_id.clone(),
        status: "preparing".into(),
        exit_code: None,
        crash_hint: None,
    });

    let res: AppResult<()> = async {
        // 1. Ensure chosen or active account (and refresh MSA token if needed)
        let mut account = if let Some(aid) = account_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            storage
                .get_account_record(aid)?
                .ok_or_else(|| LauncherError::NotFound("Selected account not found".into()))?
        } else {
            storage.get_active_account_record()?.ok_or_else(|| {
                LauncherError::Validation(
                    "No active account selected. Add an Offline or Microsoft account first.".into(),
                )
            })?
        };
        let settings = storage.get_settings()?;

        if account.public.kind == "msa" {
            let now = Utc::now().timestamp();
            let needs_refresh = account
                .public
                .expires_at
                .map(|exp| exp - now < 300)
                .unwrap_or(true);
            if needs_refresh && account.refresh_token.is_some() {
                emit_launcher_log("Refreshing Microsoft session token...".into());
                let refreshed = refresh_msa_account(client, &settings.msa_client_id, &account).await?;
                storage.upsert_account(&refreshed)?;
                account = refreshed;
            }
        }

        if is_cancelled(Some(&cancel)) {
            return Err(LauncherError::Cancelled);
        }

        if inst.engine.eq_ignore_ascii_case("horizon") {
            let _pid = crate::horizon::launch_horizon_instance(
                client,
                &storage,
                procs.clone(),
                discord_rpc.clone(),
                &inst,
                &settings,
                &account,
                target.clone(),
                log_cb.clone(),
                status_cb.clone(),
                progress.clone(),
                Some(cancel.clone()),
            )
            .await?;
            return Ok(());
        }

        // 2. Ensure Vanilla JSON, Java Runtime & Mod Loader profile (in-memory + disk launch prep cache)
        let meta_root = storage.meta_root();
        let initial_cache_key = format!(
            "{}|{}|{}|{}",
            meta_root.display(),
            inst.loader,
            inst.mc_version,
            inst.loader_version.as_deref().unwrap_or("")
        );
        let cached_prep = procs
            .get_prep_cache(&initial_cache_key)
            .filter(is_valid_cached_prep)
            .or_else(|| {
                let disk = load_disk_prep_cache(&meta_root, &initial_cache_key)?;
                procs.set_prep_cache(initial_cache_key.clone(), disk.clone());
                Some(disk)
            });

        let (vanilla, profile, resolved_loader_ver, classpath, natives_dir, java_rt, effective_gpu) =
            if let Some(cached) = cached_prep {
                let req_java = required_java_major(
                    &inst.mc_version,
                    cached.vanilla.java_version.as_ref().map(|j| j.major_version),
                );
                let java_rt = resolve_java_for_instance(
                    client,
                    &storage,
                    &inst,
                    &settings,
                    req_java,
                    &task_id,
                    progress.clone(),
                    Some(cancel.clone()),
                    &emit_launcher_log,
                )
                .await?;
                let effective_gpu =
                    resolve_effective_gpu_mode(inst.gpu_preference.as_deref(), &settings);
                let gpu_java = resolve_launch_java_executable(Path::new(&java_rt.path));
                let gpu_mode = effective_gpu.to_string();
                tokio::task::spawn_blocking(move || {
                    let _ = apply_windows_gpu_preference(&gpu_java, &gpu_mode);
                });
                emit_launcher_log(format!(
                    "Preparing Minecraft {} ({}) with Java {} (fast cache)...",
                    inst.mc_version, inst.loader, java_rt.major_version
                ));
                (
                    cached.vanilla,
                    cached.profile,
                    cached.resolved_loader_ver,
                    cached.classpath,
                    cached.natives_dir,
                    java_rt,
                    effective_gpu,
                )
            } else {
                let vanilla_json =
                    crate::mojang::fetch_vanilla_version_json(client, &meta_root, &inst.mc_version)
                        .await?;
                let req_java = required_java_major(
                    &inst.mc_version,
                    vanilla_json.java_version.as_ref().map(|j| j.major_version),
                );
                let java_rt = resolve_java_for_instance(
                    client,
                    &storage,
                    &inst,
                    &settings,
                    req_java,
                    &task_id,
                    progress.clone(),
                    Some(cancel.clone()),
                    &emit_launcher_log,
                )
                .await?;

                let effective_gpu =
                    resolve_effective_gpu_mode(inst.gpu_preference.as_deref(), &settings);
                let gpu_java = resolve_launch_java_executable(Path::new(&java_rt.path));
                let gpu_mode = effective_gpu.to_string();
                tokio::task::spawn_blocking(move || {
                    let _ = apply_windows_gpu_preference(&gpu_java, &gpu_mode);
                });

                emit_launcher_log(format!(
                    "Preparing Minecraft {} ({}) with Java {}...",
                    inst.mc_version, inst.loader, java_rt.major_version
                ));

                let (profile, vanilla, resolved_loader_ver) =
                    resolve_and_prepare_loader_with_vanilla(
                        client,
                        &meta_root,
                        &inst.loader,
                        &inst.mc_version,
                        vanilla_json,
                        inst.loader_version.as_deref(),
                        Some(Path::new(&java_rt.path)),
                        settings.max_concurrent_downloads,
                        &task_id,
                        progress.clone(),
                        Some(cancel.clone()),
                    )
                    .await?;

                if resolved_loader_ver.is_some() && inst.loader_version != resolved_loader_ver {
                    inst.loader_version = resolved_loader_ver.clone();
                    storage.update_instance(&inst)?;
                }

                let (classpath, natives_dir) = ensure_client_and_assets(
                    client,
                    &meta_root,
                    &profile,
                    &vanilla,
                    settings.max_concurrent_downloads,
                    &task_id,
                    progress.clone(),
                    Some(cancel.clone()),
                )
                .await?;

                let client_jar = meta_root
                    .join("versions")
                    .join(&vanilla.id)
                    .join(format!("{}.jar", vanilla.id));
                let asset_index_path = vanilla
                    .asset_index
                    .as_ref()
                    .map(|a| meta_root.join("assets").join("indexes").join(format!("{}.json", a.id)));
                let prep = CachedLaunchPrep {
                    schema_version: DISK_PREP_CACHE_SCHEMA,
                    profile: profile.clone(),
                    vanilla: vanilla.clone(),
                    resolved_loader_ver: resolved_loader_ver.clone(),
                    classpath: classpath.clone(),
                    natives_dir: natives_dir.clone(),
                    client_jar,
                    asset_index_path,
                };
                let resolved_cache_key = format!(
                    "{}|{}|{}|{}",
                    meta_root.display(),
                    inst.loader,
                    inst.mc_version,
                    inst.loader_version.as_deref().unwrap_or("")
                );
                procs.set_prep_cache(resolved_cache_key.clone(), prep.clone());
                save_disk_prep_cache(&meta_root, &resolved_cache_key, &prep);
                if resolved_cache_key != initial_cache_key {
                    procs.set_prep_cache(initial_cache_key.clone(), prep.clone());
                    save_disk_prep_cache(&meta_root, &initial_cache_key, &prep);
                }
                (
                    vanilla,
                    profile,
                    resolved_loader_ver,
                    classpath,
                    natives_dir,
                    java_rt,
                    effective_gpu,
                )
            };
        let _ = &resolved_loader_ver;

        let main_class = profile
            .main_class
            .clone()
            .unwrap_or_else(|| "net.minecraft.client.main.Main".into());
        let logical_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let available_ram_mb = crate::system::current_available_ram_mb();
        if should_fallback_zgc_for_low_memory(&inst.jvm_preset, inst.ram_mb, available_ram_mb) {
            emit_launcher_log(format!(
                "Low free RAM detected ({available_ram_mb} MB free) — switching from ZGC to fast-boot G1GC to prevent pagefile slowdown."
            ));
        }
        let (jvm_args, game_args) = build_launch_args_with_target(
            &inst,
            &profile,
            &vanilla,
            &classpath,
            &natives_dir,
            &meta_root,
            &account,
            java_rt.major_version,
            logical_cores,
            available_ram_mb,
            Some(&settings),
            &target,
        );

        emit_launcher_log(format!(
            "Launching {} ({}) as {} [GPU: {}]...",
            inst.name,
            main_class,
            account.public.username,
            effective_gpu,
        ));

        let launch_java = resolve_launch_java_executable(Path::new(&java_rt.path));
        let mut cmd = Command::new(&launch_java);
        cmd.current_dir(&inst.dir_path)
            .args(&jvm_args)
            .arg(&main_class)
            .args(&game_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        apply_gpu_env_vars(&mut cmd, effective_gpu);

        #[cfg(windows)]
        {
            cmd.creation_flags(WINDOWS_LAUNCH_CREATION_FLAGS);
        }

        let mut child = cmd.spawn()?;
        if let Some(pid) = child.id() {
            procs.register_pid(&instance_id, pid);
        }
        procs.set_status(&instance_id, "running");
        status_cb(InstanceStatusEvent {
            instance_id: instance_id.clone(),
            status: "running".into(),
            exit_code: None,
            crash_hint: None,
        });

        // Initial Discord Rich Presence update (non-blocking)
        let initial_server = match &target {
            LaunchTarget::QuickPlayMultiplayer(s) if !s.trim().is_empty() => Some(s.clone()),
            _ => None,
        };
        if let Some(rpc) = discord_rpc.clone() {
            let iid = instance_id.clone();
            let iname = inst.name.clone();
            let imcv = inst.mc_version.clone();
            let iloader = inst.loader.clone();
            let isrv = initial_server.clone();
            let share_srv = settings.privacy_share_server;
            let rpc_en = settings.discord_rpc_enabled;
            tokio::task::spawn_blocking(move || {
                rpc.set_playing(iid, iname, imcv, iloader, isrv, share_srv, rpc_en);
            });
        }

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let p_clone = procs.clone();
        let s_clone = storage.clone();
        let log_out_cb = log_cb.clone();
        let log_err_cb = log_cb.clone();
        let status_done_cb = status_cb.clone();
        let id_task = instance_id.clone();
        let inst_dir_path = PathBuf::from(&inst.dir_path);
        let track_playtime = !settings.disable_playtime_tracking;
        let auto_track_server = settings.auto_track_last_server;
        let last_detected_server = Arc::new(Mutex::new(initial_server));

        tokio::spawn(async move {
            let started = Instant::now();

            let handle_server_line = {
                let s_ref = s_clone.clone();
                let qp_cb = quickplay_cb.clone();
                let rpc_ref = discord_rpc.clone();
                let last_srv = last_detected_server.clone();
                let iid = id_task.clone();
                Arc::new(move |line: &str| {
                    if !auto_track_server {
                        return;
                    }
                    let Some(srv) = parse_connecting_server_from_log_line(line) else {
                        return;
                    };
                    let changed = {
                        let mut guard = last_srv.lock().expect("last_srv lock");
                        if guard.as_deref() == Some(srv.as_str()) {
                            false
                        } else {
                            *guard = Some(srv.clone());
                            true
                        }
                    };
                    if changed {
                        let _ = s_ref.update_instance_quick_play_server(&iid, Some(&srv));
                        if let Some(cb) = &qp_cb {
                            cb(QuickPlayUpdatedEvent {
                                instance_id: iid.clone(),
                                quick_play_server: srv.clone(),
                            });
                        }
                        if let Some(rpc) = rpc_ref.clone() {
                            let st_live = s_ref.get_settings().ok();
                            let rpc_en = st_live.as_ref().map(|x| x.discord_rpc_enabled).unwrap_or(true);
                            let share_srv = st_live.as_ref().map(|x| x.privacy_share_server).unwrap_or(true);
                            let iid2 = iid.clone();
                            let srv2 = srv.clone();
                            tokio::task::spawn_blocking(move || {
                                rpc.update_server(&iid2, Some(srv2), share_srv, rpc_en);
                            });
                        }
                    }
                })
            };

            let p_out = p_clone.clone();
            let id_out = id_task.clone();
            let srv_out = handle_server_line.clone();
            let out_task = tokio::spawn(async move {
                if let Some(out) = stdout {
                    let mut lines = BufReader::with_capacity(64 * 1024, out).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        srv_out(&line);
                        let ev = GameLogEvent {
                            instance_id: id_out.clone(),
                            level: classify_log_level(&line).into(),
                            line,
                        };
                        p_out.push_log(&ev);
                        log_out_cb(ev);
                    }
                }
            });

            let p_err = p_clone.clone();
            let id_err = id_task.clone();
            let srv_err = handle_server_line.clone();
            let err_task = tokio::spawn(async move {
                if let Some(err) = stderr {
                    let mut lines = BufReader::with_capacity(64 * 1024, err).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        srv_err(&line);
                        let ev = GameLogEvent {
                            instance_id: id_err.clone(),
                            level: "error".into(),
                            line,
                        };
                        p_err.push_log(&ev);
                        log_err_cb(ev);
                    }
                }
            });

            let exit_code = child
                .wait()
                .await
                .ok()
                .and_then(|s| s.code())
                .unwrap_or(-1);
            let _ = out_task.await;
            let _ = err_task.await;

            // Fallback scan of logs/latest.log on exit in case log4j bypassed stdout
            if auto_track_server {
                if let Some(srv) = scan_latest_log_for_server(&inst_dir_path) {
                    let should_update = {
                        let guard = last_detected_server.lock().expect("last_srv lock");
                        guard.as_deref() != Some(srv.as_str())
                    };
                    if should_update {
                        let _ = s_clone.update_instance_quick_play_server(&id_task, Some(&srv));
                        if let Some(cb) = &quickplay_cb {
                            cb(QuickPlayUpdatedEvent {
                                instance_id: id_task.clone(),
                                quick_play_server: srv,
                            });
                        }
                    }
                }
            }

            if let Some(rpc) = discord_rpc {
                let iid = id_task.clone();
                tokio::task::spawn_blocking(move || {
                    rpc.clear_for_instance(&iid);
                });
            }

            p_clone.unregister_pid(&id_task);
            let elapsed = started.elapsed().as_secs() as i64;
            let _ = s_clone.record_play_session(&id_task, elapsed, track_playtime);

            let crashed = exit_code != 0;
            let hint = if crashed {
                let logs = p_clone.get_logs(&id_task);
                classify_crash_hint(&logs)
            } else {
                None
            };
            let final_status = if crashed { "crashed" } else { "idle" };
            p_clone.set_status(&id_task, final_status);
            status_done_cb(InstanceStatusEvent {
                instance_id: id_task,
                status: final_status.into(),
                exit_code: Some(exit_code),
                crash_hint: hint,
            });
        });

        Ok(())
    }
    .await;

    tasks.finish(&task_id);

    match &res {
        Err(LauncherError::Cancelled) => {
            procs.set_status(&instance_id, "idle");
            emit_launcher_log("Launch cancelled by user.".into());
            if let Some(cb) = &progress {
                cb(DownloadProgressEvent {
                    task_id,
                    stage: "cancelled".into(),
                    completed: 0,
                    total: 1,
                    current_file: String::new(),
                    percent: 0.0,
                });
            }
            status_cb(InstanceStatusEvent {
                instance_id: instance_id.clone(),
                status: "idle".into(),
                exit_code: None,
                crash_hint: None,
            });
        }
        Err(err) => {
            procs.set_status(&instance_id, "crashed");
            emit_launcher_log(format!("Launch error: {err}"));
            if let Some(cb) = &progress {
                cb(DownloadProgressEvent {
                    task_id,
                    stage: "error".into(),
                    completed: 0,
                    total: 1,
                    current_file: err.to_string(),
                    percent: 0.0,
                });
            }
            status_cb(InstanceStatusEvent {
                instance_id: instance_id.clone(),
                status: "crashed".into(),
                exit_code: Some(-1),
                crash_hint: Some(err.to_string()),
            });
        }
        Ok(()) => {
            if let Some(cb) = &progress {
                cb(DownloadProgressEvent {
                    task_id,
                    stage: "done".into(),
                    completed: 1,
                    total: 1,
                    current_file: String::new(),
                    percent: 100.0,
                });
            }
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AccountPublic, AccountRecord};
    use crate::mojang::{AssetIndexMeta, VersionArguments};

    #[test]
    fn builds_valid_classpath_and_quickplay_launch_args() {
        let inst = Instance {
            id: "inst1".into(),
            name: "Conquest".into(),
            mc_version: "26.3".into(),
            loader: "fabric".into(),
            loader_version: Some("0.16.10".into()),
            java_path: None,
            ram_mb: 6144,
            jvm_preset: "conquest_zgc".into(),
            jvm_args: String::new(),
            quick_play_server: Some("play.conquestmc.top".into()),
            dir_path: r"C:\Games\Conquest".into(),
            icon: None,
            playtime_seconds: 0,
            last_played: None,
            created_at: "2026-01-01".into(),
            gpu_preference: None,
            window_width: None,
            window_height: None,
            fullscreen: false,
            pinned: false,
            pack_icon: None,
            engine: "java".into(),
        };
        let profile = VersionJson {
            id: "fabric-26.3".into(),
            inherits_from: Some("26.3".into()),
            main_class: Some("net.fabricmc.loader.impl.launch.knot.KnotClient".into()),
            minecraft_arguments: None,
            arguments: Some(VersionArguments {
                game: vec![
                    serde_json::json!("--username"),
                    serde_json::json!("${auth_player_name}"),
                    serde_json::json!("--uuid"),
                    serde_json::json!("${auth_uuid}"),
                ],
                jvm: vec![],
            }),
            asset_index: Some(AssetIndexMeta {
                id: "26".into(),
                sha1: "0000".into(),
                size: None,
                total_size: None,
                url: String::new(),
            }),
            assets: Some("26".into()),
            downloads: None,
            java_version: None,
            libraries: vec![],
            logging: None,
        };
        let acc = AccountRecord {
            public: AccountPublic {
                id: "off".into(),
                kind: "offline".into(),
                auth_flow: "offline".into(),
                username: "MrKimReal".into(),
                uuid: "11112222333344445555666677778888".into(),
                active: true,
                expires_at: None,
                created_at: "2026-01-01".into(),
                skin_url: None,
                skin_variant: "classic".into(),
                cape_id: None,
                local_skin_id: None,
            },
            access_token: None,
            refresh_token: None,
        };

        let cp = vec![PathBuf::from(r"C:\meta\client.jar")];
        let (jvm, game) = build_launch_args(
            &inst,
            &profile,
            &profile,
            &cp,
            Path::new(r"C:\meta\natives"),
            Path::new(r"C:\meta"),
            &acc,
            25,
            12,
            None,
        );
        assert!(jvm.contains(&"-XX:+UseZGC".to_string()));
        assert!(jvm.contains(&"-cp".to_string()));
        assert!(game.contains(&"MrKimReal".to_string()));
        assert!(game.contains(&"--quickPlayMultiplayer".to_string()));
        assert!(game.contains(&"play.conquestmc.top".to_string()));

        // QuickPlaySingleplayer launches straight into world folder
        let (_, sp_game) = build_launch_args_with_target(
            &inst,
            &profile,
            &profile,
            &cp,
            Path::new(r"C:\meta\natives"),
            Path::new(r"C:\meta"),
            &acc,
            25,
            12,
            16384,
            None,
            &LaunchTarget::QuickPlaySingleplayer("SurvivalWorld".into()),
        );
        assert!(sp_game.contains(&"--quickPlaySingleplayer".to_string()));
        assert!(sp_game.contains(&"SurvivalWorld".to_string()));

        // Legacy MC 1.19.4 falls back to --server / --port
        let mut legacy_inst = inst.clone();
        legacy_inst.mc_version = "1.19.4".into();
        let (_, leg_game) = build_launch_args_with_target(
            &legacy_inst,
            &profile,
            &profile,
            &cp,
            Path::new(r"C:\meta\natives"),
            Path::new(r"C:\meta"),
            &acc,
            17,
            8,
            16384,
            None,
            &LaunchTarget::QuickPlayMultiplayer("play.example.net:25570".into()),
        );
        assert!(leg_game.contains(&"--server".to_string()));
        assert!(leg_game.contains(&"play.example.net".to_string()));
        assert!(leg_game.contains(&"--port".to_string()));
        assert!(leg_game.contains(&"25570".to_string()));
    }

    #[test]
    fn parses_connecting_server_from_various_minecraft_log_formats() {
        assert_eq!(
            parse_connecting_server_from_log_line(
                "[12:34:56] [Render thread/INFO]: Connecting to play.hypixel.net, 25565"
            ),
            Some("play.hypixel.net".into())
        );
        assert_eq!(
            parse_connecting_server_from_log_line(
                "[12:34:56] [Connector #1/INFO]: Connecting to mc.conquestmc.top., 25566"
            ),
            Some("mc.conquestmc.top:25566".into())
        );
        assert_eq!(
            parse_connecting_server_from_log_line(
                "[12:34:56] [Netty Client IO #0/INFO] [minecraft/ConnectScreen]: Connecting to 192.168.1.50:25570"
            ),
            Some("192.168.1.50:25570".into())
        );
        assert_eq!(
            parse_connecting_server_from_log_line("[12:34:56] [Render thread/INFO]: Loaded 42 mods"),
            None
        );
    }

    #[test]
    fn java_major_compatibility_enforces_exact_match_for_legacy_and_120_eras() {
        assert!(!is_java_major_compatible(25, 17));
        assert!(!is_java_major_compatible(21, 17));
        assert!(is_java_major_compatible(17, 17));
        assert!(!is_java_major_compatible(25, 21));
        assert!(is_java_major_compatible(21, 21));
        assert!(!is_java_major_compatible(17, 8));
        assert!(is_java_major_compatible(8, 8));
        assert!(is_java_major_compatible(25, 25));
        assert!(is_java_major_compatible(26, 25));
        assert!(!is_java_major_compatible(21, 25));
    }

    #[test]
    fn try_begin_launch_rejects_concurrent_or_running_launches() {
        let pm = ProcessManager::default();
        assert!(pm.try_begin_launch("inst-a"));
        assert!(!pm.try_begin_launch("inst-a"));
        pm.set_status("inst-a", "running");
        assert!(!pm.try_begin_launch("inst-a"));
        pm.set_status("inst-a", "idle");
        pm.register_pid("inst-a", 12345);
        assert!(!pm.try_begin_launch("inst-a"));
        pm.unregister_pid("inst-a");
        assert!(pm.try_begin_launch("inst-a"));
    }

    #[test]
    fn substitutes_forge_tokens_and_appends_vanilla_jar_to_ignore_list() {
        let inst = Instance {
            id: "inst-forge".into(),
            name: "The World Of Chaos".into(),
            mc_version: "1.20.1".into(),
            loader: "forge".into(),
            loader_version: Some("47.4.28".into()),
            java_path: None,
            ram_mb: 4096,
            jvm_preset: "balanced".into(),
            jvm_args: String::new(),
            quick_play_server: None,
            dir_path: r"C:\Games\Chaos".into(),
            icon: None,
            playtime_seconds: 0,
            last_played: None,
            created_at: "2026-01-01".into(),
            gpu_preference: None,
            window_width: None,
            window_height: None,
            fullscreen: false,
            pinned: false,
            pack_icon: None,
            engine: "java".into(),
        };
        let vanilla = VersionJson {
            id: "1.20.1".into(),
            inherits_from: None,
            main_class: Some("net.minecraft.client.main.Main".into()),
            minecraft_arguments: None,
            arguments: None,
            asset_index: None,
            assets: Some("5".into()),
            downloads: None,
            java_version: None,
            libraries: vec![],
            logging: None,
        };
        let forge = VersionJson {
            id: "forge-1.20.1-47.4.28".into(),
            inherits_from: Some("1.20.1".into()),
            main_class: Some("cpw.mods.bootstraplauncher.BootstrapLauncher".into()),
            minecraft_arguments: None,
            arguments: Some(VersionArguments {
                game: vec![
                    serde_json::json!("--clientId"),
                    serde_json::json!("${clientid}"),
                    serde_json::json!("--xuid"),
                    serde_json::json!("${auth_xuid}"),
                ],
                jvm: vec![
                    serde_json::json!("-DignoreList=bootstraplauncher,${version_name}.jar"),
                ],
            }),
            asset_index: None,
            assets: Some("5".into()),
            downloads: None,
            java_version: None,
            libraries: vec![],
            logging: None,
        };
        let acc = AccountRecord {
            public: AccountPublic {
                id: "acc-id".into(),
                kind: "offline".into(),
                auth_flow: "offline".into(),
                username: "PlayerOne".into(),
                uuid: "11112222333344445555666677778888".into(),
                active: true,
                expires_at: None,
                created_at: "2026-01-01".into(),
                skin_url: None,
                skin_variant: "classic".into(),
                cape_id: None,
                local_skin_id: None,
            },
            access_token: None,
            refresh_token: None,
        };

        let (jvm, game) = build_launch_args(
            &inst,
            &forge,
            &vanilla,
            &[],
            Path::new(r"C:\meta\natives"),
            Path::new(r"C:\meta"),
            &acc,
            17,
            8,
            None,
        );
        assert!(jvm.iter().any(|a| a == "-DignoreList=bootstraplauncher,forge-1.20.1-47.4.28.jar,1.20.1.jar"));
        assert!(!game.iter().any(|a| a.contains("${clientid}") || a.contains("${auth_xuid}")));
        assert!(game.contains(&"acc-id".to_string()));
        assert!(game.contains(&"0".to_string()));
    }

    #[test]
    fn classify_log_level_detects_errors_and_warnings_without_alloc() {
        assert_eq!(classify_log_level("[12:00:00] [Render thread/error]: boom"), "error");
        assert_eq!(classify_log_level("[main/FATAL]: crashed"), "error");
        assert_eq!(classify_log_level("Exception in thread \"main\" java.lang.RuntimeException"), "error");
        assert_eq!(classify_log_level("Caused by: java.lang.NullPointerException"), "error");
        assert_eq!(classify_log_level("[12:00:00] [main/warn]: config notice"), "warn");
        assert_eq!(classify_log_level("[12:00:00] [Render thread/INFO]: Sound engine started"), "info");
    }

    #[test]
    fn ensures_macos_first_thread_flag_without_duplicates() {
        let mut mac_args = vec!["-Xmx4096M".to_string()];
        apply_platform_jvm_flags(&mut mac_args, "macos");
        assert_eq!(mac_args.first().map(String::as_str), Some("-XstartOnFirstThread"));

        apply_platform_jvm_flags(&mut mac_args, "macos");
        let count = mac_args.iter().filter(|a| a.as_str() == "-XstartOnFirstThread").count();
        assert_eq!(count, 1);

        let mut win_args = vec!["-Xmx4096M".to_string()];
        apply_platform_jvm_flags(&mut win_args, "windows");
        assert!(!win_args.iter().any(|a| a == "-XstartOnFirstThread"));

        let mut lin_args = vec!["-Xmx4096M".to_string()];
        apply_platform_jvm_flags(&mut lin_args, "linux");
        assert!(!lin_args.iter().any(|a| a == "-XstartOnFirstThread"));
    }

    #[test]
    fn deduplicates_macos_first_thread_after_manifest_expansion() {
        let mut args = vec![
            "-XstartOnFirstThread".to_string(),
            "-Xmx4096M".to_string(),
            "-XstartOnFirstThread".to_string(),
        ];
        apply_platform_jvm_flags(&mut args, "macos");
        assert_eq!(
            args.iter().filter(|a| a.as_str() == "-XstartOnFirstThread").count(),
            1
        );
        assert_eq!(args.first().map(String::as_str), Some("-XstartOnFirstThread"));
    }

    #[test]
    fn low_available_ram_switches_zgc_to_fast_boot_g1gc() {
        assert!(should_fallback_zgc_for_low_memory("conquest_zgc", 6144, 2700));
        assert!(should_fallback_zgc_for_low_memory("conquest_zgc", 4096, 4500));
        assert!(!should_fallback_zgc_for_low_memory("conquest_zgc", 6144, 10000));
        assert!(!should_fallback_zgc_for_low_memory("conquest_zgc", 6144, 0));
        assert!(!should_fallback_zgc_for_low_memory("modpack_g1gc", 6144, 1000));
    }

    #[test]
    fn disk_prep_cache_roundtrips_and_invalidates_missing_files() {
        let dir = std::env::temp_dir().join(format!("conquest-prep-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let natives = dir.join("natives");
        std::fs::create_dir_all(&natives).unwrap();
        let jar = dir.join("client.jar");
        let lib = dir.join("lib.jar");
        let idx = dir.join("26.json");
        std::fs::write(&jar, b"jar").unwrap();
        std::fs::write(&lib, b"lib").unwrap();
        std::fs::write(&idx, b"{}").unwrap();

        let dummy_json = VersionJson {
            id: "1.21.1".into(),
            inherits_from: None,
            main_class: Some("net.minecraft.client.main.Main".into()),
            minecraft_arguments: None,
            arguments: None,
            asset_index: None,
            assets: Some("26".into()),
            downloads: None,
            java_version: None,
            libraries: vec![],
            logging: None,
        };
        let prep = CachedLaunchPrep {
            schema_version: DISK_PREP_CACHE_SCHEMA,
            profile: dummy_json.clone(),
            vanilla: dummy_json,
            resolved_loader_ver: Some("0.16.10".into()),
            classpath: vec![lib.clone(), jar.clone()],
            natives_dir: natives.clone(),
            client_jar: jar.clone(),
            asset_index_path: Some(idx.clone()),
        };
        let key = "test|fabric|1.21.1|0.16.10";
        save_disk_prep_cache(&dir, key, &prep);
        let loaded = load_disk_prep_cache(&dir, key).expect("should load valid disk prep cache");
        assert_eq!(loaded.classpath.len(), 2);

        // Removing any classpath file must invalidate the cache automatically
        std::fs::remove_file(&lib).unwrap();
        assert!(load_disk_prep_cache(&dir, key).is_none());

        clear_disk_prep_cache(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_launch_flags_enable_no_window_and_above_normal_priority() {
        assert_ne!(WINDOWS_LAUNCH_CREATION_FLAGS & 0x0800_0000, 0);
        assert_ne!(WINDOWS_LAUNCH_CREATION_FLAGS & 0x0000_8000, 0);
    }
}
