use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use chrono::{Duration, Local, NaiveDate, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{AppResult, LauncherError};
use crate::models::{
    AccountPublic, AccountRecord, AppSettings, DriveInfo, FriendEntry, Instance, JavaRuntime,
    PlaytimeDayPoint, PlaytimeSummary, SkinEntry, StorageItemEntry, StorageLocationResult,
    StorageStats, TrackedFileRecord,
};

pub const SUPPORTED_LANGUAGES: [&str; 8] = [
    "en", "vi", "zh-CN", "es", "ru", "ja", "ko", "pt-BR",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StorageRootPointer {
    data_root: String,
}

pub fn default_bootstrap_dir() -> AppResult<PathBuf> {
    let root = dirs::data_dir()
        .or_else(dirs::home_dir)
        .ok_or_else(|| {
            LauncherError::Other("Unable to determine OS application data directory".into())
        })?;
    Ok(root.join("ConquestLauncher"))
}

pub fn storage_root_pointer_path() -> AppResult<PathBuf> {
    Ok(default_bootstrap_dir()?.join("storage_root.json"))
}

pub fn read_storage_root_pointer_from(pointer_path: &Path) -> Option<PathBuf> {
    let raw = std::fs::read_to_string(pointer_path).ok()?;
    let parsed: StorageRootPointer = serde_json::from_str(&raw).ok()?;
    let trimmed = parsed.data_root.trim();
    if trimmed.is_empty() {
        return None;
    }
    let pb = PathBuf::from(trimmed);
    if !pb.is_absolute() {
        return None;
    }
    Some(pb)
}

pub fn write_storage_root_pointer_to(pointer_path: &Path, data_root: &Path) -> AppResult<()> {
    if let Some(parent) = pointer_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let payload = StorageRootPointer {
        data_root: data_root.to_string_lossy().to_string(),
    };
    let json = serde_json::to_string_pretty(&payload)?;
    let tmp = pointer_path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    if pointer_path.exists() {
        let _ = std::fs::remove_file(pointer_path);
    }
    std::fs::rename(&tmp, pointer_path)?;
    Ok(())
}

pub fn resolve_effective_data_dir() -> AppResult<PathBuf> {
    if let Ok(override_dir) = std::env::var("CONQUEST_LAUNCHER_DIR") {
        let p = override_dir.trim();
        if !p.is_empty() {
            return Ok(PathBuf::from(p));
        }
    }
    if let Ok(ptr_path) = storage_root_pointer_path() {
        if let Some(custom_root) = read_storage_root_pointer_from(&ptr_path) {
            if std::fs::create_dir_all(&custom_root).is_ok() {
                return Ok(custom_root);
            }
        }
    }
    default_bootstrap_dir()
}

pub struct Storage {
    conn: Mutex<Connection>,
    base_dir: RwLock<PathBuf>,
    default_ram_mb: u32,
    default_preset: String,
}

fn ensure_column(conn: &Connection, table: &str, column: &str, col_def: &str) -> AppResult<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    let mut existing = HashSet::new();
    while let Some(r) = rows.next()? {
        let name: String = r.get(1)?;
        existing.insert(name);
    }
    if !existing.contains(column) {
        conn.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {col_def}"),
            [],
        )?;
    }
    Ok(())
}

fn ensure_storage_dirs(base_dir: &Path) -> AppResult<()> {
    std::fs::create_dir_all(base_dir)?;
    std::fs::create_dir_all(base_dir.join("instances"))?;
    std::fs::create_dir_all(base_dir.join("meta"))?;
    std::fs::create_dir_all(base_dir.join("meta").join("icons"))?;
    std::fs::create_dir_all(base_dir.join("meta").join("skins"))?;
    std::fs::create_dir_all(base_dir.join("runtimes"))?;
    std::fs::create_dir_all(base_dir.join("skins"))?;
    Ok(())
}

fn open_and_migrate_conn(
    base_dir: &Path,
    default_ram_mb: u32,
    default_preset: &str,
) -> AppResult<Connection> {
    ensure_storage_dirs(base_dir)?;
    let db_path = base_dir.join("conquest.db");
    let conn = Connection::open(db_path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;",
    )?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS accounts (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            auth_flow TEXT NOT NULL DEFAULT 'offline',
            username TEXT NOT NULL,
            uuid TEXT NOT NULL,
            access_token TEXT,
            refresh_token TEXT,
            expires_at INTEGER,
            active INTEGER NOT NULL DEFAULT 0,
            skin_url TEXT,
            skin_variant TEXT NOT NULL DEFAULT 'classic',
            cape_id TEXT,
            local_skin_id TEXT,
            created_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS instances (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            mc_version TEXT NOT NULL,
            loader TEXT NOT NULL,
            loader_version TEXT,
            java_path TEXT,
            ram_mb INTEGER NOT NULL,
            jvm_preset TEXT NOT NULL,
            jvm_args TEXT NOT NULL DEFAULT '',
            quick_play_server TEXT,
            dir_path TEXT NOT NULL,
            icon TEXT,
            playtime_seconds INTEGER NOT NULL DEFAULT 0,
            last_played TEXT,
            created_at TEXT NOT NULL,
            gpu_preference TEXT DEFAULT 'inherit',
            window_width INTEGER,
            window_height INTEGER,
            fullscreen INTEGER NOT NULL DEFAULT 0,
            pinned INTEGER NOT NULL DEFAULT 0,
            pack_icon TEXT,
            engine TEXT NOT NULL DEFAULT 'java'
        );
        CREATE TABLE IF NOT EXISTS java_runtimes (
            id TEXT PRIMARY KEY,
            path TEXT NOT NULL UNIQUE,
            major_version INTEGER NOT NULL,
            full_version TEXT NOT NULL,
            vendor TEXT NOT NULL,
            arch TEXT NOT NULL,
            managed INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS tracked_files (
            instance_id TEXT NOT NULL,
            rel_path TEXT NOT NULL,
            sha1 TEXT,
            sha512 TEXT,
            file_size INTEGER NOT NULL DEFAULT 0,
            source_platform TEXT,
            project_id TEXT,
            version_id TEXT,
            download_url TEXT,
            PRIMARY KEY (instance_id, rel_path),
            FOREIGN KEY (instance_id) REFERENCES instances(id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS play_sessions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            instance_id TEXT NOT NULL,
            started_at TEXT NOT NULL,
            duration_seconds INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS skins (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            variant TEXT NOT NULL DEFAULT 'classic',
            file_path TEXT NOT NULL,
            source_username TEXT,
            created_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS friends (
            id TEXT PRIMARY KEY,
            owner_account_id TEXT NOT NULL,
            username TEXT NOT NULL,
            uuid TEXT NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            last_server TEXT,
            source TEXT NOT NULL DEFAULT 'manual',
            added_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_friends_owner ON friends(owner_account_id);
        CREATE TABLE IF NOT EXISTS api_cache (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            expires_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS file_hashes (
            full_path TEXT PRIMARY KEY,
            mtime INTEGER NOT NULL,
            size_bytes INTEGER NOT NULL,
            sha1 TEXT NOT NULL
        );",
    )?;

    // Idempotent column migrations for upgrades from older DBs
    ensure_column(&conn, "accounts", "auth_flow", "TEXT NOT NULL DEFAULT 'offline'")?;
    ensure_column(&conn, "accounts", "skin_url", "TEXT")?;
    ensure_column(&conn, "accounts", "skin_variant", "TEXT NOT NULL DEFAULT 'classic'")?;
    ensure_column(&conn, "accounts", "cape_id", "TEXT")?;
    ensure_column(&conn, "accounts", "local_skin_id", "TEXT")?;

    ensure_column(&conn, "instances", "gpu_preference", "TEXT DEFAULT 'inherit'")?;
    ensure_column(&conn, "instances", "window_width", "INTEGER")?;
    ensure_column(&conn, "instances", "window_height", "INTEGER")?;
    ensure_column(&conn, "instances", "fullscreen", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(&conn, "instances", "pinned", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(&conn, "instances", "pack_icon", "TEXT")?;
    ensure_column(&conn, "instances", "engine", "TEXT NOT NULL DEFAULT 'java'")?;

    // Prune expired cache rows on startup to keep SQLite small and fast
    let now_ts = Utc::now().timestamp();
    let _ = conn.execute("DELETE FROM api_cache WHERE expires_at <= ?1", params![now_ts]);

    seed_default_settings(&conn, default_ram_mb, default_preset)?;
    conn.execute(
        "DELETE FROM settings WHERE key IN ('game_boost_enabled', 'game_boost_mode', 'apply_fps_video_options')",
        [],
    )?;

    let migrated_ui_v2: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'ui_defaults_v2'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if migrated_ui_v2.is_none() {
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('ui_defaults_v2', '1')",
            [],
        )?;
        conn.execute(
            "UPDATE settings SET value = 'ascii' WHERE key = 'bg_effect' AND value IN ('', 'pixel')",
            [],
        )?;
        conn.execute(
            "UPDATE settings SET value = 'true' WHERE key = 'sidebar_auto_collapse' AND value = 'false' AND COALESCE((SELECT value FROM settings WHERE key = 'sidebar_collapsed'), 'false') = 'false'",
            [],
        )?;
    }

    let migrated_ui_v3: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'ui_defaults_v3'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if migrated_ui_v3.is_none() {
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('ui_defaults_v3', '1')",
            [],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('accent_color', '#dc2626')",
            [],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('bg_effect', 'none')",
            [],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('quick_play_enabled', 'false')",
            [],
        )?;
    }

    Ok(conn)
}

fn seed_default_settings(conn: &Connection, default_ram_mb: u32, default_preset: &str) -> AppResult<()> {
    let ram_str = default_ram_mb.to_string();
    let defaults = [
        ("language", "en"),
        ("default_ram_mb", ram_str.as_str()),
        ("default_jvm_preset", default_preset),
        ("default_jvm_args", ""),
        ("default_java_path", ""),
        ("gpu_preference", "auto"),
        ("gpu_adapter_name", ""),
        ("use_dedicated_gpu", "true"),
        ("window_width", "1280"),
        ("window_height", "720"),
        ("fullscreen", "false"),
        ("max_concurrent_downloads", "12"),
        ("curseforge_api_key", ""),
        ("msa_client_id", ""),
        ("close_launcher_on_play", "false"),
        ("minimize_to_tray", "false"),
        ("minimize_on_launch", "false"),
        ("double_click_to_launch", "true"),
        ("always_open_console", "false"),
        ("disable_playtime_tracking", "false"),
        ("skip_delete_confirmation", "false"),
        ("launch_after_install", "false"),
        ("pixel_bg_enabled", "true"),
        ("open_on_startup", "false"),
        ("theme_mode", "dark"),
        ("accent_color", "#dc2626"),
        ("sidebar_collapsed", "false"),
        ("sidebar_auto_collapse", "true"),
        ("glass_effects", "false"),
        ("java_source", "temurin"),
        ("bg_effect", "none"),
        ("card_animation_style", "both"),
        ("startup_animation_enabled", "true"),
        ("quick_play_enabled", "false"),
        ("auto_track_last_server", "true"),
        ("discord_rpc_enabled", "true"),
        ("friends_enabled", "true"),
        ("privacy_share_server", "true"),
        ("telemetry_license_key", ""),
    ];
    for (k, v) in defaults {
        conn.execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
            params![k, v],
        )?;
    }
    Ok(())
}

impl Storage {
    pub fn open(base_dir: PathBuf, default_ram_mb: u32, default_preset: &str) -> AppResult<Self> {
        let conn = open_and_migrate_conn(&base_dir, default_ram_mb, default_preset)?;
        Ok(Self {
            conn: Mutex::new(conn),
            base_dir: RwLock::new(base_dir),
            default_ram_mb,
            default_preset: default_preset.to_string(),
        })
    }

    pub fn base_dir(&self) -> PathBuf {
        self.base_dir.read().expect("base_dir lock").clone()
    }

    pub fn instances_root(&self) -> PathBuf {
        self.base_dir().join("instances")
    }

    pub fn meta_root(&self) -> PathBuf {
        self.base_dir().join("meta")
    }

    pub fn runtimes_root(&self) -> PathBuf {
        self.base_dir().join("runtimes")
    }

    pub fn skins_root(&self) -> PathBuf {
        self.base_dir().join("skins")
    }

    pub fn icons_meta_root(&self) -> PathBuf {
        self.base_dir().join("meta").join("icons")
    }

    pub fn skins_meta_root(&self) -> PathBuf {
        self.base_dir().join("meta").join("skins")
    }

    pub fn get_settings(&self) -> AppResult<AppSettings> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
        let mut rows = stmt.query([])?;
        let mut map = std::collections::HashMap::<String, String>::new();
        while let Some(row) = rows.next()? {
            map.insert(row.get(0)?, row.get(1)?);
        }

        let cf_env = option_env!("CONQUEST_CF_API_KEY").unwrap_or("").to_string();
        let msa_env = option_env!("CONQUEST_MSA_CLIENT_ID").unwrap_or("").to_string();

        let curseforge_api_key = map
            .get("curseforge_api_key")
            .filter(|v| !v.trim().is_empty())
            .cloned()
            .unwrap_or(cf_env);
        let msa_client_id = map
            .get("msa_client_id")
            .filter(|v| !v.trim().is_empty())
            .cloned()
            .unwrap_or(msa_env);

        let raw_lang = map.get("language").map(|s| s.as_str()).unwrap_or("en");
        let language = if SUPPORTED_LANGUAGES.contains(&raw_lang) {
            raw_lang.to_string()
        } else {
            "en".to_string()
        };
        let get_bool = |key: &str, default: bool| -> bool {
            map.get(key)
                .map(|v| v == "true")
                .unwrap_or(default)
        };

        let raw_theme = map.get("theme_mode").map(|s| s.as_str()).unwrap_or("dark");
        let theme_mode = match raw_theme {
            "system" | "light" | "dark" | "oled" => raw_theme.to_string(),
            _ => "dark".to_string(),
        };
        let accent_color = map
            .get("accent_color")
            .filter(|c| is_valid_hex_color(c))
            .cloned()
            .unwrap_or_else(|| "#dc2626".to_string());
        let java_source = match map.get("java_source").map(|s| s.as_str()).unwrap_or("temurin") {
            "mojang" | "temurin" | "zulu" => map.get("java_source").cloned().unwrap_or_default(),
            _ => "temurin".to_string(),
        };
        let bg_color = map
            .get("bg_color")
            .filter(|c| is_valid_hex_color(c))
            .cloned()
            .unwrap_or_default();
        let pixel_wave_color = map
            .get("pixel_wave_color")
            .filter(|c| is_valid_hex_color(c))
            .cloned()
            .unwrap_or_default();
        let bg_effect = match map.get("bg_effect").map(|s| s.as_str()).unwrap_or("none") {
            "none" | "ascii" | "pixel" | "binary_shockwave" | "astra" | "crimson_prism" => {
                map.get("bg_effect").cloned().unwrap_or_else(|| "none".to_string())
            }
            _ => "none".to_string(),
        };
        let card_animation_style = match map
            .get("card_animation_style")
            .map(|s| s.as_str())
            .unwrap_or("both")
        {
            "both" | "flip" | "banner" | "none" => map
                .get("card_animation_style")
                .cloned()
                .unwrap_or_else(|| "both".to_string()),
            _ => "both".to_string(),
        };

        let close_legacy = get_bool("close_launcher_on_play", false);
        let minimize_on_launch = get_bool("minimize_on_launch", close_legacy);

        Ok(AppSettings {
            language,
            default_ram_mb: map
                .get("default_ram_mb")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(4096)
                .clamp(512, 65536),
            default_jvm_preset: map
                .get("default_jvm_preset")
                .cloned()
                .unwrap_or_else(|| "modpack_g1gc".to_string()),
            default_jvm_args: map.get("default_jvm_args").cloned().unwrap_or_default(),
            default_java_path: map.get("default_java_path").cloned().unwrap_or_default(),
            gpu_preference: map
                .get("gpu_preference")
                .cloned()
                .unwrap_or_else(|| "auto".to_string()),
            gpu_adapter_name: map.get("gpu_adapter_name").cloned().unwrap_or_default(),
            use_dedicated_gpu: get_bool("use_dedicated_gpu", true),
            window_width: map
                .get("window_width")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(1280)
                .clamp(640, 7680),
            window_height: map
                .get("window_height")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(720)
                .clamp(480, 4320),
            fullscreen: get_bool("fullscreen", false),
            max_concurrent_downloads: map
                .get("max_concurrent_downloads")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(12)
                .clamp(2, 24),
            curseforge_api_key,
            msa_client_id,
            close_launcher_on_play: minimize_on_launch,
            minimize_to_tray: get_bool("minimize_to_tray", false),
            minimize_on_launch,
            double_click_to_launch: get_bool("double_click_to_launch", true),
            always_open_console: get_bool("always_open_console", false),
            disable_playtime_tracking: get_bool("disable_playtime_tracking", false),
            skip_delete_confirmation: get_bool("skip_delete_confirmation", false),
            launch_after_install: get_bool("launch_after_install", false),
            pixel_bg_enabled: get_bool("pixel_bg_enabled", true),
            open_on_startup: get_bool("open_on_startup", false),
            data_dir: self.base_dir().to_string_lossy().to_string(),
            theme_mode,
            accent_color,
            sidebar_collapsed: get_bool("sidebar_collapsed", false),
            sidebar_auto_collapse: get_bool("sidebar_auto_collapse", true),
            glass_effects: get_bool("glass_effects", true),
            java_source,
            bg_color,
            pixel_wave_color,
            bg_effect,
            card_animation_style,
            startup_animation_enabled: get_bool("startup_animation_enabled", true),
            quick_play_enabled: get_bool("quick_play_enabled", true),
            auto_track_last_server: get_bool("auto_track_last_server", true),
            discord_rpc_enabled: get_bool("discord_rpc_enabled", true),
            friends_enabled: get_bool("friends_enabled", true),
            privacy_share_server: get_bool("privacy_share_server", true),
            telemetry_license_key: map
                .get("telemetry_license_key")
                .map(|v| v.trim().to_string())
                .unwrap_or_default(),
            social_api_url: map
                .get("social_api_url")
                .map(|v| v.trim().trim_end_matches('/').to_string())
                .unwrap_or_default(),
            preferred_browser: match map.get("preferred_browser").map(|s| s.trim()) {
                Some(v @ ("auto" | "brave" | "chrome" | "default")) => v.to_string(),
                _ => "auto".to_string(),
            },
            horizon_tag: map
                .get("horizon_tag")
                .map(|v| v.trim().to_string())
                .unwrap_or_default(),
            official_minecraft_dir: map
                .get("official_minecraft_dir")
                .map(|v| v.trim().to_string())
                .unwrap_or_default(),
            launcher_auto_check_updates: get_bool("launcher_auto_check_updates", true),
            custom_bg_file: map
                .get("custom_bg_file")
                .map(|v| v.trim().to_string())
                .unwrap_or_default(),
            bg_parallax_enabled: get_bool("bg_parallax_enabled", true),
            bg_dim: map
                .get("bg_dim")
                .and_then(|v| v.parse::<u8>().ok())
                .unwrap_or(56)
                .clamp(10, 88),
            bg_blur: map
                .get("bg_blur")
                .and_then(|v| v.parse::<u8>().ok())
                .unwrap_or(0)
                .clamp(0, 18),
            dock_auto_hide: get_bool("dock_auto_hide", false),
            rail_hold_enabled: get_bool("rail_hold_enabled", true),
            rail_hold_ms: map
                .get("rail_hold_ms")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(1800)
                .clamp(400, 3000),
            spotify_enabled: get_bool("spotify_enabled", true),
        })
    }

    pub fn save_settings(&self, settings: &AppSettings) -> AppResult<AppSettings> {
        let lang = if SUPPORTED_LANGUAGES.contains(&settings.language.as_str()) {
            settings.language.clone()
        } else {
            "en".to_string()
        };
        let gpu_pref = match settings.gpu_preference.trim() {
            "high_performance" | "power_saving" | "auto" | "dedicated" | "integrated" => {
                settings.gpu_preference.trim().to_string()
            }
            _ => "auto".to_string(),
        };
        let theme_mode = match settings.theme_mode.trim() {
            "system" | "light" | "dark" | "oled" => settings.theme_mode.trim().to_string(),
            _ => "dark".to_string(),
        };
        let accent_color = if is_valid_hex_color(settings.accent_color.trim()) {
            settings.accent_color.trim().to_string()
        } else {
            "#dc2626".to_string()
        };
        let java_source = match settings.java_source.trim() {
            "mojang" | "temurin" | "zulu" => settings.java_source.trim().to_string(),
            _ => "temurin".to_string(),
        };
        let bg_color = if is_valid_hex_color(settings.bg_color.trim()) {
            settings.bg_color.trim().to_string()
        } else {
            String::new()
        };
        let pixel_wave_color = if is_valid_hex_color(settings.pixel_wave_color.trim()) {
            settings.pixel_wave_color.trim().to_string()
        } else {
            String::new()
        };
        let bg_effect = match settings.bg_effect.trim() {
            "none" | "ascii" | "pixel" | "binary_shockwave" | "astra" | "crimson_prism" => {
                settings.bg_effect.trim().to_string()
            }
            _ => "none".to_string(),
        };
        let card_animation_style = match settings.card_animation_style.trim() {
            "both" | "flip" | "banner" | "none" => settings.card_animation_style.trim().to_string(),
            _ => "both".to_string(),
        };
        let b = |v: bool| if v { "true".to_string() } else { "false".to_string() };
        let min_launch = settings.minimize_on_launch || settings.close_launcher_on_play;

        let conn = self.conn.lock().expect("db mutex poisoned");
        let pairs = [
            ("language", lang),
            ("default_ram_mb", settings.default_ram_mb.clamp(512, 65536).to_string()),
            ("default_jvm_preset", settings.default_jvm_preset.trim().to_string()),
            ("default_jvm_args", settings.default_jvm_args.trim().to_string()),
            ("default_java_path", settings.default_java_path.trim().to_string()),
            ("gpu_preference", gpu_pref),
            ("gpu_adapter_name", settings.gpu_adapter_name.trim().to_string()),
            ("use_dedicated_gpu", b(settings.use_dedicated_gpu)),
            ("window_width", settings.window_width.clamp(640, 7680).to_string()),
            ("window_height", settings.window_height.clamp(480, 4320).to_string()),
            ("fullscreen", b(settings.fullscreen)),
            ("max_concurrent_downloads", settings.max_concurrent_downloads.clamp(2, 24).to_string()),
            ("curseforge_api_key", settings.curseforge_api_key.trim().to_string()),
            ("msa_client_id", settings.msa_client_id.trim().to_string()),
            ("close_launcher_on_play", b(min_launch)),
            ("minimize_to_tray", b(settings.minimize_to_tray)),
            ("minimize_on_launch", b(min_launch)),
            ("double_click_to_launch", b(settings.double_click_to_launch)),
            ("always_open_console", b(settings.always_open_console)),
            ("disable_playtime_tracking", b(settings.disable_playtime_tracking)),
            ("skip_delete_confirmation", b(settings.skip_delete_confirmation)),
            ("launch_after_install", b(settings.launch_after_install)),
            ("pixel_bg_enabled", b(settings.pixel_bg_enabled)),
            ("open_on_startup", b(settings.open_on_startup)),
            ("theme_mode", theme_mode),
            ("accent_color", accent_color),
            ("sidebar_collapsed", b(settings.sidebar_collapsed)),
            ("sidebar_auto_collapse", b(settings.sidebar_auto_collapse)),
            ("glass_effects", b(settings.glass_effects)),
            ("java_source", java_source),
            ("bg_color", bg_color),
            ("pixel_wave_color", pixel_wave_color),
            ("bg_effect", bg_effect),
            ("card_animation_style", card_animation_style),
            ("startup_animation_enabled", b(settings.startup_animation_enabled)),
            ("quick_play_enabled", b(settings.quick_play_enabled)),
            ("auto_track_last_server", b(settings.auto_track_last_server)),
            ("discord_rpc_enabled", b(settings.discord_rpc_enabled)),
            ("friends_enabled", b(settings.friends_enabled)),
            ("privacy_share_server", b(settings.privacy_share_server)),
            ("telemetry_license_key", settings.telemetry_license_key.trim().to_string()),
            (
                "social_api_url",
                settings.social_api_url.trim().trim_end_matches('/').to_string(),
            ),
            (
                "preferred_browser",
                match settings.preferred_browser.trim() {
                    v @ ("auto" | "brave" | "chrome" | "default") => v.to_string(),
                    _ => "auto".to_string(),
                },
            ),
            ("horizon_tag", settings.horizon_tag.trim().to_string()),
            (
                "official_minecraft_dir",
                settings.official_minecraft_dir.trim().to_string(),
            ),
            (
                "launcher_auto_check_updates",
                b(settings.launcher_auto_check_updates),
            ),
            ("custom_bg_file", settings.custom_bg_file.trim().to_string()),
            ("bg_parallax_enabled", b(settings.bg_parallax_enabled)),
            ("bg_dim", settings.bg_dim.clamp(10, 88).to_string()),
            ("bg_blur", settings.bg_blur.clamp(0, 18).to_string()),
            ("dock_auto_hide", b(settings.dock_auto_hide)),
            ("rail_hold_enabled", b(settings.rail_hold_enabled)),
            ("rail_hold_ms", settings.rail_hold_ms.clamp(400, 3000).to_string()),
            ("spotify_enabled", b(settings.spotify_enabled)),
        ];
        for (k, v) in pairs {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![k, v],
            )?;
        }
        drop(conn);
        self.get_settings()
    }

    pub fn get_or_create_telemetry_node_id(&self) -> AppResult<String> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let existing: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'telemetry_node_id'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(raw) = existing {
            let trimmed = raw.trim();
            if (4..=80).contains(&trimmed.len())
                && trimmed
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            {
                return Ok(trimmed.to_string());
            }
        }
        let hex = uuid::Uuid::new_v4().simple().to_string();
        let node_id = format!("lch-{}", &hex[..16]);
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('telemetry_node_id', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![node_id],
        )?;
        Ok(node_id)
    }

    pub fn list_accounts(&self) -> AppResult<Vec<AccountPublic>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, kind, auth_flow, username, uuid, active, expires_at, created_at,
                    skin_url, skin_variant, cape_id, local_skin_id
             FROM accounts ORDER BY active DESC, created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(AccountPublic {
                id: r.get(0)?,
                kind: r.get(1)?,
                auth_flow: r.get(2)?,
                username: r.get(3)?,
                uuid: r.get(4)?,
                active: r.get::<_, i64>(5)? != 0,
                expires_at: r.get(6)?,
                created_at: r.get(7)?,
                skin_url: r.get(8)?,
                skin_variant: r.get(9)?,
                cape_id: r.get(10)?,
                local_skin_id: r.get(11)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn get_account_record(&self, id: &str) -> AppResult<Option<AccountRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, kind, auth_flow, username, uuid, access_token, refresh_token, expires_at,
                    active, created_at, skin_url, skin_variant, cape_id, local_skin_id
             FROM accounts WHERE id = ?1",
        )?;
        let res = stmt
            .query_row(params![id], |r| {
                Ok(AccountRecord {
                    public: AccountPublic {
                        id: r.get(0)?,
                        kind: r.get(1)?,
                        auth_flow: r.get(2)?,
                        username: r.get(3)?,
                        uuid: r.get(4)?,
                        active: r.get::<_, i64>(8)? != 0,
                        expires_at: r.get(7)?,
                        created_at: r.get(9)?,
                        skin_url: r.get(10)?,
                        skin_variant: r.get(11)?,
                        cape_id: r.get(12)?,
                        local_skin_id: r.get(13)?,
                    },
                    access_token: r.get(5)?,
                    refresh_token: r.get(6)?,
                })
            })
            .optional()?;
        Ok(res)
    }

    pub fn get_active_account_record(&self) -> AppResult<Option<AccountRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, kind, auth_flow, username, uuid, access_token, refresh_token, expires_at,
                    active, created_at, skin_url, skin_variant, cape_id, local_skin_id
             FROM accounts ORDER BY active DESC, created_at DESC LIMIT 1",
        )?;
        let res = stmt
            .query_row([], |r| {
                Ok(AccountRecord {
                    public: AccountPublic {
                        id: r.get(0)?,
                        kind: r.get(1)?,
                        auth_flow: r.get(2)?,
                        username: r.get(3)?,
                        uuid: r.get(4)?,
                        active: r.get::<_, i64>(8)? != 0,
                        expires_at: r.get(7)?,
                        created_at: r.get(9)?,
                        skin_url: r.get(10)?,
                        skin_variant: r.get(11)?,
                        cape_id: r.get(12)?,
                        local_skin_id: r.get(13)?,
                    },
                    access_token: r.get(5)?,
                    refresh_token: r.get(6)?,
                })
            })
            .optional()?;
        Ok(res)
    }

    pub fn upsert_account(&self, record: &AccountRecord) -> AppResult<AccountPublic> {
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;
        if record.public.active {
            tx.execute("UPDATE accounts SET active = 0", [])?;
        }
        tx.execute(
            "INSERT INTO accounts (
                id, kind, auth_flow, username, uuid, access_token, refresh_token, expires_at,
                active, created_at, skin_url, skin_variant, cape_id, local_skin_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET
               auth_flow = excluded.auth_flow,
               username = excluded.username,
               uuid = excluded.uuid,
               access_token = COALESCE(excluded.access_token, accounts.access_token),
               refresh_token = COALESCE(excluded.refresh_token, accounts.refresh_token),
               expires_at = COALESCE(excluded.expires_at, accounts.expires_at),
               active = excluded.active,
               skin_url = COALESCE(excluded.skin_url, accounts.skin_url),
               skin_variant = excluded.skin_variant,
               cape_id = COALESCE(excluded.cape_id, accounts.cape_id),
               local_skin_id = COALESCE(excluded.local_skin_id, accounts.local_skin_id)",
            params![
                record.public.id,
                record.public.kind,
                record.public.auth_flow,
                record.public.username,
                record.public.uuid,
                record.access_token,
                record.refresh_token,
                record.public.expires_at,
                if record.public.active { 1 } else { 0 },
                record.public.created_at,
                record.public.skin_url,
                record.public.skin_variant,
                record.public.cape_id,
                record.public.local_skin_id,
            ],
        )?;
        tx.commit()?;
        drop(conn);
        Ok(self
            .get_account_record(&record.public.id)?
            .map(|r| r.public)
            .unwrap_or_else(|| record.public.clone()))
    }

    pub fn update_account_skin_meta(
        &self,
        account_id: &str,
        skin_url: Option<&str>,
        skin_variant: &str,
        cape_id: Option<&str>,
        local_skin_id: Option<&str>,
    ) -> AppResult<AccountPublic> {
        {
            let conn = self.conn.lock().expect("db mutex poisoned");
            conn.execute(
                "UPDATE accounts
                 SET skin_url = ?2, skin_variant = ?3, cape_id = ?4, local_skin_id = ?5
                 WHERE id = ?1",
                params![account_id, skin_url, skin_variant, cape_id, local_skin_id],
            )?;
        }
        self.get_account_record(account_id)?
            .map(|r| r.public)
            .ok_or_else(|| LauncherError::NotFound("Account not found".into()))
    }

    pub fn set_active_account(&self, id: &str) -> AppResult<()> {
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;
        tx.execute("UPDATE accounts SET active = 0", [])?;
        tx.execute(
            "UPDATE accounts SET active = 1 WHERE id = ?1",
            params![id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_account(&self, id: &str) -> AppResult<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute("DELETE FROM accounts WHERE id = ?1", params![id])?;
        let has_active: i64 = conn.query_row(
            "SELECT COUNT(*) FROM accounts WHERE active = 1",
            [],
            |r| r.get(0),
        )?;
        if has_active == 0 {
            conn.execute(
                "UPDATE accounts SET active = 1 WHERE id = (SELECT id FROM accounts ORDER BY created_at DESC LIMIT 1)",
                [],
            )?;
        }
        Ok(())
    }

    fn map_instance_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Instance> {
        Ok(Instance {
            id: r.get(0)?,
            name: r.get(1)?,
            mc_version: r.get(2)?,
            loader: r.get(3)?,
            loader_version: r.get(4)?,
            java_path: r.get(5)?,
            ram_mb: r.get::<_, u32>(6)?,
            jvm_preset: r.get(7)?,
            jvm_args: r.get(8)?,
            quick_play_server: r.get(9)?,
            dir_path: r.get(10)?,
            icon: r.get(11)?,
            playtime_seconds: r.get(12)?,
            last_played: r.get(13)?,
            created_at: r.get(14)?,
            gpu_preference: r.get(15)?,
            window_width: r.get(16)?,
            window_height: r.get(17)?,
            fullscreen: r.get::<_, i64>(18).unwrap_or(0) != 0,
            pinned: r.get::<_, i64>(19).unwrap_or(0) != 0,
            pack_icon: r.get(20)?,
            engine: r
                .get::<_, Option<String>>(21)
                .ok()
                .flatten()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "java".to_string()),
        })
    }

    pub fn list_instances(&self) -> AppResult<Vec<Instance>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, name, mc_version, loader, loader_version, java_path, ram_mb, jvm_preset, jvm_args,
                    quick_play_server, dir_path, icon, playtime_seconds, last_played, created_at,
                    gpu_preference, window_width, window_height, fullscreen, pinned, pack_icon, engine
             FROM instances
             ORDER BY pinned DESC, COALESCE(last_played, created_at) DESC, created_at DESC",
        )?;
        let rows = stmt.query_map([], Self::map_instance_row)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn get_instance(&self, id: &str) -> AppResult<Option<Instance>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, name, mc_version, loader, loader_version, java_path, ram_mb, jvm_preset, jvm_args,
                    quick_play_server, dir_path, icon, playtime_seconds, last_played, created_at,
                    gpu_preference, window_width, window_height, fullscreen, pinned, pack_icon, engine
             FROM instances WHERE id = ?1",
        )?;
        let row = stmt
            .query_row(params![id], Self::map_instance_row)
            .optional()?;
        Ok(row)
    }

    pub fn insert_instance(&self, inst: &Instance) -> AppResult<()> {
        let dir = Path::new(&inst.dir_path);
        for sub in ["mods", "resourcepacks", "shaderpacks", "config", "logs", "saves", "screenshots"] {
            std::fs::create_dir_all(dir.join(sub))?;
        }
        let engine = if inst.engine.eq_ignore_ascii_case("horizon") {
            "horizon"
        } else {
            "java"
        };
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "INSERT INTO instances (
                id, name, mc_version, loader, loader_version, java_path, ram_mb, jvm_preset, jvm_args,
                quick_play_server, dir_path, icon, playtime_seconds, last_played, created_at,
                gpu_preference, window_width, window_height, fullscreen, pinned, pack_icon, engine
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
            params![
                inst.id,
                inst.name,
                inst.mc_version,
                inst.loader,
                inst.loader_version,
                inst.java_path,
                inst.ram_mb,
                inst.jvm_preset,
                inst.jvm_args,
                inst.quick_play_server,
                inst.dir_path,
                inst.icon,
                inst.playtime_seconds,
                inst.last_played,
                inst.created_at,
                inst.gpu_preference,
                inst.window_width,
                inst.window_height,
                if inst.fullscreen { 1 } else { 0 },
                if inst.pinned { 1 } else { 0 },
                inst.pack_icon,
                engine,
            ],
        )?;
        Ok(())
    }

    pub fn update_instance(&self, inst: &Instance) -> AppResult<()> {
        let engine = if inst.engine.eq_ignore_ascii_case("horizon") {
            "horizon"
        } else {
            "java"
        };
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "UPDATE instances
             SET name = ?2, java_path = ?3, ram_mb = ?4, jvm_preset = ?5, jvm_args = ?6,
                 quick_play_server = ?7, loader_version = ?8, icon = ?9,
                 gpu_preference = ?10, window_width = ?11, window_height = ?12, fullscreen = ?13,
                 pinned = ?14, pack_icon = ?15, engine = ?16
             WHERE id = ?1",
            params![
                inst.id,
                inst.name,
                inst.java_path,
                inst.ram_mb,
                inst.jvm_preset,
                inst.jvm_args,
                inst.quick_play_server,
                inst.loader_version,
                inst.icon,
                inst.gpu_preference,
                inst.window_width,
                inst.window_height,
                if inst.fullscreen { 1 } else { 0 },
                if inst.pinned { 1 } else { 0 },
                inst.pack_icon,
                engine,
            ],
        )?;
        Ok(())
    }

    pub fn cache_get<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        let now = Utc::now().timestamp();
        let conn = self.conn.lock().ok()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM api_cache WHERE key = ?1 AND expires_at > ?2",
                params![key, now],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten();
        raw.and_then(|s| serde_json::from_str::<T>(&s).ok())
    }

    pub fn cache_set<T: Serialize>(&self, key: &str, value: &T, ttl_secs: i64) {
        let Ok(raw) = serde_json::to_string(value) else {
            return;
        };
        let expires_at = Utc::now().timestamp() + ttl_secs.max(30);
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute(
                "INSERT INTO api_cache (key, value, expires_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, expires_at = excluded.expires_at",
                params![key, raw, expires_at],
            );
            // Keep SQLite cache table compact (max ~1500 rows)
            let _ = conn.execute(
                "DELETE FROM api_cache WHERE key IN (
                    SELECT key FROM api_cache ORDER BY expires_at ASC LIMIT MAX(0, (SELECT COUNT(*) FROM api_cache) - 1500)
                )",
                [],
            );
        }
    }

    pub fn cache_clear(&self) {
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute("DELETE FROM api_cache", []);
            let _ = conn.execute("DELETE FROM file_hashes", []);
        }
    }

    pub fn get_cached_file_sha1(&self, full_path: &str, mtime: i64, size_bytes: u64) -> Option<String> {
        let conn = self.conn.lock().ok()?;
        conn.query_row(
            "SELECT sha1 FROM file_hashes WHERE full_path = ?1 AND mtime = ?2 AND size_bytes = ?3",
            params![full_path, mtime, size_bytes as i64],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn put_cached_file_sha1(&self, full_path: &str, mtime: i64, size_bytes: u64, sha1: &str) {
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute(
                "INSERT INTO file_hashes (full_path, mtime, size_bytes, sha1) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(full_path) DO UPDATE SET mtime = excluded.mtime, size_bytes = excluded.size_bytes, sha1 = excluded.sha1",
                params![full_path, mtime, size_bytes as i64, sha1],
            );
        }
    }

    pub fn set_instance_pinned(&self, instance_id: &str, pinned: bool) -> AppResult<Instance> {
        {
            let conn = self.conn.lock().expect("db mutex poisoned");
            let affected = conn.execute(
                "UPDATE instances SET pinned = ?2 WHERE id = ?1",
                params![instance_id, if pinned { 1 } else { 0 }],
            )?;
            if affected == 0 {
                return Err(LauncherError::NotFound("Instance not found".into()));
            }
        }
        self.get_instance(instance_id)?
            .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))
    }

    pub fn update_instance_quick_play_server(
        &self,
        instance_id: &str,
        server: Option<&str>,
    ) -> AppResult<()> {
        let cleaned = server
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "UPDATE instances SET quick_play_server = ?2 WHERE id = ?1",
            params![instance_id, cleaned],
        )?;
        Ok(())
    }

    pub fn set_instance_pack_icon(
        &self,
        instance_id: &str,
        pack_icon: Option<&str>,
    ) -> AppResult<()> {
        let cleaned = pack_icon
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "UPDATE instances SET pack_icon = ?2 WHERE id = ?1",
            params![instance_id, cleaned],
        )?;
        Ok(())
    }

    pub fn record_play_session(
        &self,
        instance_id: &str,
        added_seconds: i64,
        track_playtime: bool,
    ) -> AppResult<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let now = Utc::now().to_rfc3339();
        let secs = if track_playtime { added_seconds.max(0) } else { 0 };
        conn.execute(
            "UPDATE instances
             SET playtime_seconds = playtime_seconds + ?2, last_played = ?3
             WHERE id = ?1",
            params![instance_id, secs, now],
        )?;
        if track_playtime && secs > 0 {
            let today = Local::now().format("%Y-%m-%d").to_string();
            conn.execute(
                "INSERT INTO play_sessions (instance_id, started_at, duration_seconds)
                 VALUES (?1, ?2, ?3)",
                params![instance_id, today, secs],
            )?;
        }
        Ok(())
    }

    pub fn get_playtime_summary(&self) -> AppResult<PlaytimeSummary> {
        let today = Local::now().date_naive();
        let mut day_map: BTreeMap<String, i64> = BTreeMap::new();
        for offset in (0..7).rev() {
            let d = today - Duration::days(offset);
            day_map.insert(d.format("%Y-%m-%d").to_string(), 0);
        }

        let oldest_key = (today - Duration::days(6)).format("%Y-%m-%d").to_string();
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT substr(started_at, 1, 10) as d, duration_seconds
             FROM play_sessions
             WHERE substr(started_at, 1, 10) >= ?1",
        )?;
        let rows = stmt.query_map(params![oldest_key], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;

        let mut session_count = 0i64;
        let mut longest = 0i64;
        let mut total = 0i64;
        for row in rows {
            let (d, secs) = row?;
            let valid_secs = secs.max(0);
            if let Some(bucket) = day_map.get_mut(&d) {
                *bucket += valid_secs;
                total += valid_secs;
                session_count += 1;
                if valid_secs > longest {
                    longest = valid_secs;
                }
            } else if NaiveDate::parse_from_str(&d, "%Y-%m-%d").is_ok() {
                // ignore out-of-window rows
            }
        }

        let days_played = day_map.values().filter(|&&v| v > 0).count();
        let avg = if session_count > 0 {
            total / session_count
        } else {
            0
        };
        let daily = day_map
            .into_iter()
            .map(|(date, seconds)| PlaytimeDayPoint { date, seconds })
            .collect();

        Ok(PlaytimeSummary {
            total_seconds_7d: total,
            average_session_seconds: avg,
            longest_session_seconds: longest,
            days_played_7d: days_played,
            daily,
        })
    }

    pub fn delete_instance_row(&self, id: &str) -> AppResult<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute("DELETE FROM instances WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn replace_java_runtimes(&self, runtimes: &[JavaRuntime]) -> AppResult<()> {
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM java_runtimes WHERE managed = 0", [])?;
        for rt in runtimes {
            tx.execute(
                "INSERT INTO java_runtimes (id, path, major_version, full_version, vendor, arch, managed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(path) DO UPDATE SET
                   major_version = excluded.major_version,
                   full_version = excluded.full_version,
                   vendor = excluded.vendor,
                   arch = excluded.arch,
                   managed = MAX(java_runtimes.managed, excluded.managed)",
                params![
                    rt.id,
                    rt.path,
                    rt.major_version,
                    rt.full_version,
                    rt.vendor,
                    rt.arch,
                    if rt.managed { 1 } else { 0 },
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_java_runtime(&self, rt: &JavaRuntime) -> AppResult<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "INSERT INTO java_runtimes (id, path, major_version, full_version, vendor, arch, managed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(path) DO UPDATE SET
               major_version = excluded.major_version,
               full_version = excluded.full_version,
               vendor = excluded.vendor,
               arch = excluded.arch,
               managed = MAX(java_runtimes.managed, excluded.managed)",
            params![
                rt.id,
                rt.path,
                rt.major_version,
                rt.full_version,
                rt.vendor,
                rt.arch,
                if rt.managed { 1 } else { 0 },
            ],
        )?;
        Ok(())
    }

    pub fn list_java_runtimes(&self) -> AppResult<Vec<JavaRuntime>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, path, major_version, full_version, vendor, arch, managed
             FROM java_runtimes ORDER BY major_version DESC, managed DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(JavaRuntime {
                id: r.get(0)?,
                path: r.get(1)?,
                major_version: r.get(2)?,
                full_version: r.get(3)?,
                vendor: r.get(4)?,
                arch: r.get(5)?,
                managed: r.get::<_, i64>(6)? != 0,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn delete_java_runtime(&self, id: &str) -> AppResult<Option<JavaRuntime>> {
        let list = self.list_java_runtimes()?;
        let found = list.into_iter().find(|r| r.id == id);
        if found.is_some() {
            let conn = self.conn.lock().expect("db mutex poisoned");
            conn.execute("DELETE FROM java_runtimes WHERE id = ?1", params![id])?;
        }
        Ok(found)
    }

    pub fn upsert_tracked_file(&self, rec: &TrackedFileRecord) -> AppResult<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "INSERT INTO tracked_files (
                instance_id, rel_path, sha1, sha512, file_size, source_platform, project_id, version_id, download_url
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(instance_id, rel_path) DO UPDATE SET
                sha1 = excluded.sha1,
                sha512 = excluded.sha512,
                file_size = excluded.file_size,
                source_platform = excluded.source_platform,
                project_id = excluded.project_id,
                version_id = excluded.version_id,
                download_url = excluded.download_url",
            params![
                rec.instance_id,
                rec.rel_path,
                rec.sha1,
                rec.sha512,
                rec.file_size as i64,
                rec.source_platform,
                rec.project_id,
                rec.version_id,
                rec.download_url,
            ],
        )?;
        Ok(())
    }

    pub fn list_tracked_files(&self, instance_id: &str) -> AppResult<Vec<TrackedFileRecord>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT instance_id, rel_path, sha1, sha512, file_size, source_platform, project_id, version_id, download_url
             FROM tracked_files WHERE instance_id = ?1",
        )?;
        let rows = stmt.query_map(params![instance_id], |r| {
            Ok(TrackedFileRecord {
                instance_id: r.get(0)?,
                rel_path: r.get(1)?,
                sha1: r.get(2)?,
                sha512: r.get(3)?,
                file_size: r.get::<_, i64>(4)?.max(0) as u64,
                source_platform: r.get(5)?,
                project_id: r.get(6)?,
                version_id: r.get(7)?,
                download_url: r.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn remove_tracked_file(&self, instance_id: &str, rel_path: &str) -> AppResult<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "DELETE FROM tracked_files WHERE instance_id = ?1 AND rel_path = ?2",
            params![instance_id, rel_path],
        )?;
        Ok(())
    }

    pub fn list_skins(&self) -> AppResult<Vec<SkinEntry>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, name, variant, file_path, source_username, created_at
             FROM skins ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SkinEntry {
                id: r.get(0)?,
                name: r.get(1)?,
                variant: r.get(2)?,
                file_path: r.get(3)?,
                source_username: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn insert_skin(&self, skin: &SkinEntry) -> AppResult<()> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "INSERT INTO skins (id, name, variant, file_path, source_username, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               variant = excluded.variant,
               file_path = excluded.file_path,
               source_username = excluded.source_username",
            params![
                skin.id,
                skin.name,
                skin.variant,
                skin.file_path,
                skin.source_username,
                skin.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_skin(&self, id: &str) -> AppResult<Option<SkinEntry>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, name, variant, file_path, source_username, created_at
             FROM skins WHERE id = ?1",
        )?;
        let row = stmt
            .query_row(params![id], |r| {
                Ok(SkinEntry {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    variant: r.get(2)?,
                    file_path: r.get(3)?,
                    source_username: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })
            .optional()?;
        Ok(row)
    }

    pub fn delete_skin(&self, id: &str) -> AppResult<()> {
        if let Some(s) = self.get_skin(id)? {
            let p = Path::new(&s.file_path);
            if p.starts_with(self.skins_root()) && p.is_file() {
                let _ = std::fs::remove_file(p);
            }
        }
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute("DELETE FROM skins WHERE id = ?1", params![id])?;
        conn.execute(
            "UPDATE accounts SET local_skin_id = NULL WHERE local_skin_id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn get_storage_stats(&self) -> StorageStats {
        let base_dir = self.base_dir();
        let instances_bytes = dir_size(&self.instances_root());
        let assets_dir = self.meta_root().join("assets");
        let libraries_dir = self.meta_root().join("libraries");
        let versions_dir = self.meta_root().join("versions");
        let assets_bytes = dir_size(&assets_dir);
        let libraries_bytes = dir_size(&libraries_dir) + dir_size(&versions_dir);
        let meta_bytes = dir_size(&self.meta_root());
        let runtimes_dir = self.runtimes_root();
        let horizon_dir = runtimes_dir.join("horizon");
        let horizon_bytes = dir_size(&horizon_dir);
        let runtimes_bytes = dir_size(&runtimes_dir);
        let java_runtimes_bytes = runtimes_bytes.saturating_sub(horizon_bytes);
        let skins_bytes = dir_size(&self.skins_root());
        let cache_bytes = dir_size(&self.meta_root().join("installers"))
            + dir_size(&self.skins_meta_root())
            + count_part_files_bytes(&base_dir);

        let (disk_total_bytes, disk_free_bytes) = detect_drive_space(&base_dir);

        let mut items = vec![
            StorageItemEntry {
                id: "assets".into(),
                kind: "assets".into(),
                name: "Assets".into(),
                subtitle: assets_dir.to_string_lossy().to_string(),
                size_bytes: assets_bytes,
                required: true,
                icon: None,
                last_played: None,
            },
            StorageItemEntry {
                id: "libraries".into(),
                kind: "libraries".into(),
                name: "Shared Libraries".into(),
                subtitle: libraries_dir.to_string_lossy().to_string(),
                size_bytes: libraries_bytes,
                required: true,
                icon: None,
                last_played: None,
            },
            StorageItemEntry {
                id: "runtimes".into(),
                kind: "runtimes".into(),
                name: "Java Runtimes".into(),
                subtitle: runtimes_dir.to_string_lossy().to_string(),
                size_bytes: java_runtimes_bytes,
                required: false,
                icon: None,
                last_played: None,
            },
            StorageItemEntry {
                id: "skins".into(),
                kind: "skins".into(),
                name: "Skin Library".into(),
                subtitle: self.skins_root().to_string_lossy().to_string(),
                size_bytes: skins_bytes,
                required: false,
                icon: None,
                last_played: None,
            },
            StorageItemEntry {
                id: "cache".into(),
                kind: "cache".into(),
                name: "Temp & Cache".into(),
                subtitle: self.meta_root().join("installers").to_string_lossy().to_string(),
                size_bytes: cache_bytes,
                required: false,
                icon: None,
                last_played: None,
            },
        ];
        if horizon_bytes > 0 {
            items.push(StorageItemEntry {
                id: "horizon".into(),
                kind: "horizon".into(),
                name: "Horizon Rust Engine".into(),
                subtitle: horizon_dir.to_string_lossy().to_string(),
                size_bytes: horizon_bytes,
                required: false,
                icon: Some("block:conquest".into()),
                last_played: None,
            });
        }

        if let Ok(instances) = self.list_instances() {
            for inst in instances {
                let sz = dir_size(Path::new(&inst.dir_path));
                items.push(StorageItemEntry {
                    id: inst.id,
                    kind: "instance".into(),
                    name: inst.name,
                    subtitle: format!("MC {} · {}", inst.mc_version, inst.loader),
                    size_bytes: sz,
                    required: false,
                    icon: inst.icon,
                    last_played: inst.last_played,
                });
            }
        }
        items.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));

        StorageStats {
            data_dir: base_dir.to_string_lossy().to_string(),
            instances_bytes,
            meta_bytes,
            assets_bytes,
            libraries_bytes,
            runtimes_bytes,
            skins_bytes,
            cache_bytes,
            disk_total_bytes,
            disk_free_bytes,
            items,
        }
    }

    pub fn list_storage_drives(&self) -> AppResult<Vec<DriveInfo>> {
        let base_dir = self.base_dir();
        let target = std::fs::canonicalize(&base_dir).unwrap_or(base_dir);
        let target_str = target.to_string_lossy();
        let clean_target = target_str
            .strip_prefix(r"\\?\")
            .unwrap_or(&target_str)
            .to_ascii_lowercase();

        let disks = sysinfo::Disks::new_with_refreshed_list();
        let mut seen = HashSet::new();
        let mut raw_drives: Vec<(String, String, u64, u64)> = Vec::new();
        let mut best_match_len = 0usize;
        let mut best_match_key = String::new();

        for d in disks.list() {
            let total = d.total_space();
            if total == 0 {
                continue;
            }
            let mount_str = d.mount_point().to_string_lossy().to_string();
            let key = mount_str.to_ascii_lowercase();
            if !seen.insert(key.clone()) {
                continue;
            }
            let raw_label = d.name().to_string_lossy().trim().to_string();
            let label = if raw_label.is_empty() {
                "Local Disk".to_string()
            } else {
                raw_label
            };
            if clean_target.starts_with(&key) && key.len() > best_match_len {
                best_match_len = key.len();
                best_match_key = key;
            }
            raw_drives.push((mount_str, label, total, d.available_space()));
        }

        raw_drives.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));

        Ok(raw_drives
            .into_iter()
            .map(|(path, label, total_bytes, free_bytes)| {
                let is_current = !best_match_key.is_empty()
                    && path.to_ascii_lowercase() == best_match_key;
                DriveInfo {
                    path,
                    label,
                    total_bytes,
                    free_bytes,
                    is_current,
                }
            })
            .collect())
    }

    pub fn set_storage_location(
        &self,
        new_root: &str,
        migrate_existing: bool,
    ) -> AppResult<StorageLocationResult> {
        let ptr_path = storage_root_pointer_path()?;
        self.set_storage_location_with_pointer(new_root, migrate_existing, Some(&ptr_path))
    }

    pub fn set_storage_location_with_pointer(
        &self,
        new_root: &str,
        migrate_existing: bool,
        pointer_path: Option<&Path>,
    ) -> AppResult<StorageLocationResult> {
        let normalized = normalize_and_validate_storage_root(new_root)?;
        let old_root = self.base_dir();

        let old_cmp = normalize_path_cmp(&old_root);
        let new_cmp = normalize_path_cmp(&normalized);
        if old_cmp == new_cmp {
            if let Some(ptr) = pointer_path {
                write_storage_root_pointer_to(ptr, &normalized)?;
            }
            return Ok(StorageLocationResult {
                active_root: normalized.to_string_lossy().to_string(),
                migrated_count: 0,
                restart_recommended: false,
            });
        }

        if new_cmp.starts_with(&format!("{old_cmp}\\"))
            || new_cmp.starts_with(&format!("{old_cmp}/"))
        {
            return Err(LauncherError::Validation(
                "Target storage folder cannot be inside the current launcher data directory".into(),
            ));
        }

        // Ensure target directory exists and is writable
        std::fs::create_dir_all(&normalized)?;
        let probe = normalized.join(format!(".conquest_write_probe_{}", uuid::Uuid::new_v4()));
        std::fs::write(&probe, b"ok").map_err(|e| {
            LauncherError::Validation(format!(
                "Target storage directory is not writable ({}): {e}",
                normalized.display()
            ))
        })?;
        let _ = std::fs::remove_file(&probe);

        let mut migrated_count = 0usize;
        let mut conn_guard = self.conn.lock().expect("db mutex poisoned");

        if migrate_existing {
            // Flush WAL so conquest.db is self-contained before copying
            let _ = conn_guard.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");

            let old_db = old_root.join("conquest.db");
            let new_db = normalized.join("conquest.db");
            if old_db.is_file() {
                std::fs::copy(&old_db, &new_db)?;
                migrated_count += 1;
            }
            for sub in ["instances", "meta", "runtimes", "skins"] {
                let src_sub = old_root.join(sub);
                if src_sub.is_dir() {
                    migrated_count += copy_dir_migrating(&src_sub, &normalized.join(sub))?;
                }
            }
        }

        let new_conn =
            open_and_migrate_conn(&normalized, self.default_ram_mb, &self.default_preset)?;
        if migrate_existing {
            rewrite_migrated_db_paths(&new_conn, &old_root, &normalized)?;
        }

        *conn_guard = new_conn;
        drop(conn_guard);

        {
            let mut base_guard = self.base_dir.write().expect("base_dir lock");
            *base_guard = normalized.clone();
        }

        if let Some(ptr) = pointer_path {
            write_storage_root_pointer_to(ptr, &normalized)?;
        }

        Ok(StorageLocationResult {
            active_root: normalized.to_string_lossy().to_string(),
            migrated_count,
            restart_recommended: false,
        })
    }

    pub fn list_friends_raw(&self, owner_account_id: &str) -> AppResult<Vec<FriendEntry>> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, owner_account_id, username, uuid, note, last_server, source, added_at
             FROM friends
             WHERE owner_account_id = ?1
             ORDER BY added_at DESC, username COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map(params![owner_account_id], |r| {
            let uuid: String = r.get(3)?;
            let clean_uuid = uuid.replace('-', "");
            Ok(FriendEntry {
                id: r.get(0)?,
                owner_account_id: r.get(1)?,
                username: r.get(2)?,
                avatar_url: format!("https://mc-heads.net/avatar/{clean_uuid}/64"),
                uuid,
                note: r.get(4)?,
                last_server: r.get(5)?,
                source: r.get(6)?,
                added_at: r.get(7)?,
                online: false,
                playing_instance: None,
                status_text: None,
                updated_at: None,
            })
        })?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    pub fn upsert_friend(&self, entry: &FriendEntry) -> AppResult<FriendEntry> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let existing_id: Option<String> = conn
            .query_row(
                "SELECT id FROM friends WHERE owner_account_id = ?1 AND lower(uuid) = lower(?2) LIMIT 1",
                params![entry.owner_account_id, entry.uuid],
                |r| r.get(0),
            )
            .optional()?;
        let final_id = existing_id.unwrap_or_else(|| entry.id.clone());
        conn.execute(
            "INSERT INTO friends (id, owner_account_id, username, uuid, note, last_server, source, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
               username = excluded.username,
               note = CASE WHEN excluded.note <> '' THEN excluded.note ELSE friends.note END,
               last_server = COALESCE(excluded.last_server, friends.last_server),
               source = excluded.source",
            params![
                final_id,
                entry.owner_account_id,
                entry.username,
                entry.uuid,
                entry.note,
                entry.last_server,
                entry.source,
                entry.added_at,
            ],
        )?;
        let mut saved = entry.clone();
        saved.id = final_id;
        Ok(saved)
    }

    pub fn delete_friend(&self, owner_account_id: &str, friend_id: &str) -> AppResult<bool> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let n = conn.execute(
            "DELETE FROM friends WHERE id = ?1 AND owner_account_id = ?2",
            params![friend_id, owner_account_id],
        )?;
        Ok(n > 0)
    }

    pub fn clear_cache(&self) -> AppResult<u64> {
        let mut freed = 0u64;
        for dir in [
            self.meta_root().join("installers"),
            self.skins_meta_root(),
        ] {
            if dir.is_dir() {
                freed += dir_size(&dir);
                let _ = std::fs::remove_dir_all(&dir);
                let _ = std::fs::create_dir_all(&dir);
            }
        }
        freed += remove_part_files_recursive(&self.base_dir());
        Ok(freed)
    }

    pub fn clear_managed_runtimes(&self) -> AppResult<()> {
        let root = self.runtimes_root();
        if root.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&root) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if name.eq_ignore_ascii_case("horizon") {
                        continue;
                    }
                    if p.is_dir() {
                        let _ = std::fs::remove_dir_all(&p);
                    } else {
                        let _ = std::fs::remove_file(&p);
                    }
                }
            }
        }
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute("DELETE FROM java_runtimes WHERE managed = 1", [])?;
        Ok(())
    }

    pub fn clear_horizon_runtime(&self) -> AppResult<u64> {
        let h_dir = self.runtimes_root().join("horizon");
        let sz = if h_dir.is_dir() { dir_size(&h_dir) } else { 0 };
        if h_dir.is_dir() {
            let _ = std::fs::remove_dir_all(&h_dir);
        }
        let conn = self.conn.lock().expect("db mutex poisoned");
        let _ = conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('horizon_tag', '')",
            [],
        );
        Ok(sz)
    }

    pub fn clear_all_skins(&self) -> AppResult<()> {
        let root = self.skins_root();
        if root.is_dir() {
            let _ = std::fs::remove_dir_all(&root);
            let _ = std::fs::create_dir_all(&root);
        }
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute("DELETE FROM skins", [])?;
        conn.execute("UPDATE accounts SET local_skin_id = NULL", [])?;
        Ok(())
    }
}

fn is_valid_hex_color(raw: &str) -> bool {
    let s = raw.trim();
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn normalize_path_cmp(p: &Path) -> String {
    let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = canon.to_string_lossy().to_string();
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    stripped
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

pub fn normalize_and_validate_storage_root(raw: &str) -> AppResult<PathBuf> {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err(LauncherError::Validation(
            "Storage path cannot be empty".into(),
        ));
    }

    // Handle bare Windows drive letter like "D:" or "D:\" -> "D:\ConquestLauncher"
    let mut pb = if trimmed.len() == 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
    {
        PathBuf::from(format!("{trimmed}\\ConquestLauncher"))
    } else {
        PathBuf::from(trimmed)
    };

    if !pb.is_absolute() {
        return Err(LauncherError::Validation(
            "Storage path must be an absolute directory path".into(),
        ));
    }

    // If user passed a bare filesystem root (e.g., "D:\" or "/"), place data in a subfolder
    if pb.parent().is_none() {
        pb = pb.join("ConquestLauncher");
    }

    let lower = pb
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    let forbidden_exact_or_prefix = [
        r"c:\windows",
        r"c:\program files",
        r"c:\program files (x86)",
        r"c:\programdata",
        r"c:\system volume information",
        r"c:\$recycle.bin",
    ];
    for bad in forbidden_exact_or_prefix {
        if lower == bad || lower.starts_with(&format!("{bad}\\")) {
            return Err(LauncherError::Validation(format!(
                "Cannot use protected system directory as launcher storage: {}",
                pb.display()
            )));
        }
    }
    #[cfg(not(windows))]
    {
        let unix_lower = pb.to_string_lossy().trim_end_matches('/').to_ascii_lowercase();
        for bad in ["/bin", "/sbin", "/usr", "/etc", "/sys", "/proc", "/dev", "/system"] {
            if unix_lower == bad || unix_lower.starts_with(&format!("{bad}/")) {
                return Err(LauncherError::Validation(format!(
                    "Cannot use protected system directory as launcher storage: {}",
                    pb.display()
                )));
            }
        }
    }

    Ok(pb)
}

fn copy_dir_migrating(src: &Path, dst: &Path) -> AppResult<usize> {
    std::fs::create_dir_all(dst)?;
    let mut copied = 0usize;
    if !src.is_dir() {
        return Ok(0);
    }
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.contains(".part.") || name_str.starts_with("dl-pack-") {
            continue;
        }
        let out = dst.join(&name);
        if p.is_dir() {
            copied += copy_dir_migrating(&p, &out)?;
        } else if p.is_file() {
            std::fs::copy(&p, &out)?;
            copied += 1;
        }
    }
    Ok(copied)
}

fn rewrite_path_prefix(raw: &str, old_root: &Path, new_root: &Path) -> Option<String> {
    let old_str = old_root.to_string_lossy().to_string();
    let old_trim = old_str.trim_end_matches(['\\', '/']);
    let raw_norm = raw.replace('/', "\\");
    let old_norm = old_trim.replace('/', "\\");
    if raw_norm
        .to_ascii_lowercase()
        .starts_with(&old_norm.to_ascii_lowercase())
    {
        let suffix = raw[old_trim.len()..].trim_start_matches(['\\', '/']);
        let joined = if suffix.is_empty() {
            new_root.to_path_buf()
        } else {
            new_root.join(suffix)
        };
        return Some(joined.to_string_lossy().to_string());
    }
    None
}

fn rewrite_migrated_db_paths(conn: &Connection, old_root: &Path, new_root: &Path) -> AppResult<()> {
    // Rewrite instances.dir_path
    {
        let mut stmt = conn.prepare("SELECT id, dir_path FROM instances")?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(Result::ok)
            .collect();
        for (id, dir_path) in rows {
            if let Some(updated) = rewrite_path_prefix(&dir_path, old_root, new_root) {
                conn.execute(
                    "UPDATE instances SET dir_path = ?2 WHERE id = ?1",
                    params![id, updated],
                )?;
            }
        }
    }
    // Rewrite skins.file_path
    {
        let mut stmt = conn.prepare("SELECT id, file_path FROM skins")?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(Result::ok)
            .collect();
        for (id, file_path) in rows {
            if let Some(updated) = rewrite_path_prefix(&file_path, old_root, new_root) {
                conn.execute(
                    "UPDATE skins SET file_path = ?2 WHERE id = ?1",
                    params![id, updated],
                )?;
            }
        }
    }
    // Rewrite managed java_runtimes.path
    {
        let mut stmt = conn.prepare("SELECT id, path FROM java_runtimes WHERE managed = 1")?;
        let rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(Result::ok)
            .collect();
        for (id, rt_path) in rows {
            if let Some(updated) = rewrite_path_prefix(&rt_path, old_root, new_root) {
                let _ = conn.execute(
                    "UPDATE java_runtimes SET path = ?2 WHERE id = ?1",
                    params![id, updated],
                );
            }
        }
    }
    Ok(())
}

fn detect_drive_space(base_dir: &Path) -> (u64, u64) {
    let target = std::fs::canonicalize(base_dir).unwrap_or_else(|_| base_dir.to_path_buf());
    let target_str = target.to_string_lossy();
    let clean_target = target_str.strip_prefix(r"\\?\").unwrap_or(&target_str).to_ascii_lowercase();

    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut best: Option<(usize, u64, u64)> = None;
    for d in disks.list() {
        let mnt = d.mount_point().to_string_lossy().to_ascii_lowercase();
        if clean_target.starts_with(&mnt) {
            let len = mnt.len();
            if best.map(|(bl, _, _)| len > bl).unwrap_or(true) {
                best = Some((len, d.total_space(), d.available_space()));
            }
        }
    }
    best.map(|(_, t, f)| (t, f)).unwrap_or((0, 0))
}

pub fn dir_size(path: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                total = total.saturating_add(dir_size(&entry.path()));
            } else if ft.is_file() {
                if let Ok(m) = entry.metadata() {
                    total = total.saturating_add(m.len());
                }
            }
        }
    }
    total
}

fn top_entries_in_dir(dir: &Path, limit: usize) -> (u64, usize, Vec<crate::models::InstanceStorageItem>) {
    let mut items = Vec::new();
    let mut total = 0u64;
    let mut count = 0usize;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            let sz = if ft.is_dir() {
                dir_size(&p)
            } else if ft.is_file() {
                entry.metadata().map(|m| m.len()).unwrap_or(0)
            } else {
                continue;
            };
            total = total.saturating_add(sz);
            count += 1;
            let name = entry.file_name().to_string_lossy().to_string();
            items.push(crate::models::InstanceStorageItem {
                name,
                path: p.to_string_lossy().to_string(),
                size_bytes: sz,
            });
        }
    }
    items.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then_with(|| a.name.cmp(&b.name)));
    items.truncate(limit);
    (total, count, items)
}

pub fn build_instance_storage_breakdown(instance_id: &str, root: &Path) -> crate::models::InstanceStorageBreakdown {
    let (mods_bytes, mods_count, mods_items) = top_entries_in_dir(&root.join("mods"), 5);
    let (worlds_bytes, worlds_count, worlds_items) = top_entries_in_dir(&root.join("saves"), 5);
    let (rp_bytes, rp_count, mut rp_items) = top_entries_in_dir(&root.join("resourcepacks"), 5);
    let (sp_bytes, sp_count, sp_items) = top_entries_in_dir(&root.join("shaderpacks"), 5);
    rp_items.extend(sp_items);
    rp_items.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then_with(|| a.name.cmp(&b.name)));
    rp_items.truncate(5);
    let packs_bytes = rp_bytes.saturating_add(sp_bytes);
    let packs_count = rp_count + sp_count;

    let mut other_bytes = 0u64;
    let mut other_count = 0usize;
    let mut other_items = Vec::new();
    let known = ["mods", "saves", "resourcepacks", "shaderpacks"];
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if known.iter().any(|k| k.eq_ignore_ascii_case(&name)) {
                continue;
            }
            let p = entry.path();
            let sz = if ft.is_dir() {
                dir_size(&p)
            } else if ft.is_file() {
                entry.metadata().map(|m| m.len()).unwrap_or(0)
            } else {
                continue;
            };
            other_bytes = other_bytes.saturating_add(sz);
            other_count += 1;
            other_items.push(crate::models::InstanceStorageItem {
                name,
                path: p.to_string_lossy().to_string(),
                size_bytes: sz,
            });
        }
    }
    other_items.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then_with(|| a.name.cmp(&b.name)));
    other_items.truncate(5);

    let total_bytes = mods_bytes
        .saturating_add(worlds_bytes)
        .saturating_add(packs_bytes)
        .saturating_add(other_bytes);

    crate::models::InstanceStorageBreakdown {
        instance_id: instance_id.to_string(),
        total_bytes,
        categories: vec![
            crate::models::InstanceStorageCategory {
                key: "mods".into(),
                label: "Mods".into(),
                size_bytes: mods_bytes,
                item_count: mods_count,
                items: mods_items,
            },
            crate::models::InstanceStorageCategory {
                key: "worlds".into(),
                label: "Worlds".into(),
                size_bytes: worlds_bytes,
                item_count: worlds_count,
                items: worlds_items,
            },
            crate::models::InstanceStorageCategory {
                key: "resourcepacks".into(),
                label: "Packs".into(),
                size_bytes: packs_bytes,
                item_count: packs_count,
                items: rp_items,
            },
            crate::models::InstanceStorageCategory {
                key: "other".into(),
                label: "Other".into(),
                size_bytes: other_bytes,
                item_count: other_count,
                items: other_items,
            },
        ],
    }
}

fn count_part_files_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                total += count_part_files_bytes(&p);
            } else if p
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.contains(".part.") || n.starts_with("dl-pack-"))
            {
                if let Ok(m) = entry.metadata() {
                    total += m.len();
                }
            }
        }
    }
    total
}

fn remove_part_files_recursive(path: &Path) -> u64 {
    let mut freed = 0u64;
    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                freed += remove_part_files_recursive(&p);
            } else if p
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.contains(".part.") || n.starts_with("dl-pack-"))
            {
                if let Ok(m) = entry.metadata() {
                    freed += m.len();
                }
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    freed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AccountRecord;

    #[test]
    fn sqlite_roundtrip_hides_tokens_and_cascades_tracked_files() {
        let tmp = std::env::temp_dir().join(format!("conq_db_test_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").expect("open sqlite");

        // Fresh settings must default to English ("en")
        let s = db.get_settings().unwrap();
        assert_eq!(s.language, "en");

        let rec = AccountRecord {
            public: AccountPublic {
                id: "acc1".into(),
                kind: "msa".into(),
                auth_flow: "live_webview".into(),
                username: "PlayerOne".into(),
                uuid: "12345678123456781234567812345678".into(),
                active: true,
                expires_at: Some(9999999999),
                created_at: Utc::now().to_rfc3339(),
                skin_url: None,
                skin_variant: "classic".into(),
                cape_id: None,
                local_skin_id: None,
            },
            access_token: Some("secret-access-token".into()),
            refresh_token: Some("secret-refresh-token".into()),
        };
        db.upsert_account(&rec).unwrap();

        let listed = db.list_accounts().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].auth_flow, "live_webview");
        let serialized = serde_json::to_string(&listed).unwrap();
        assert!(!serialized.contains("secret-access-token"));
        assert!(!serialized.contains("secret-refresh-token"));

        let inst_dir = db.instances_root().join("inst1");
        let inst = Instance {
            id: "inst1".into(),
            name: "ConquestTest".into(),
            mc_version: "1.21.1".into(),
            loader: "fabric".into(),
            loader_version: Some("0.16.10".into()),
            java_path: None,
            ram_mb: 4096,
            jvm_preset: "modpack_g1gc".into(),
            jvm_args: String::new(),
            quick_play_server: Some("play.conquestmc.top".into()),
            dir_path: inst_dir.to_string_lossy().to_string(),
            icon: Some("block:diamond_block".into()),
            playtime_seconds: 0,
            last_played: None,
            created_at: Utc::now().to_rfc3339(),
            gpu_preference: Some("high_performance".into()),
            window_width: None,
            window_height: None,
            fullscreen: false,
            pinned: false,
            pack_icon: None,
            engine: "java".into(),
        };
        db.insert_instance(&inst).unwrap();
        db.upsert_tracked_file(&TrackedFileRecord {
            instance_id: "inst1".into(),
            rel_path: "mods/sodium.jar".into(),
            sha1: Some("abcd".into()),
            sha512: Some("efgh".into()),
            file_size: 1234,
            source_platform: Some("modrinth".into()),
            project_id: Some("AANobbMI".into()),
            version_id: Some("ver1".into()),
            download_url: Some("https://cdn.modrinth.com/data/x/sodium.jar".into()),
        })
        .unwrap();
        assert_eq!(db.list_tracked_files("inst1").unwrap().len(), 1);

        db.delete_instance_row("inst1").unwrap();
        assert_eq!(db.list_tracked_files("inst1").unwrap().len(), 0);

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn aggregates_7d_playtime_and_manages_skins() {
        let tmp = std::env::temp_dir().join(format!("conq_play_test_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").expect("open sqlite");

        let inst_dir = db.instances_root().join("inst_p");
        let inst = Instance {
            id: "inst_p".into(),
            name: "PlayTest".into(),
            mc_version: "1.21.1".into(),
            loader: "vanilla".into(),
            loader_version: None,
            java_path: None,
            ram_mb: 4096,
            jvm_preset: "modpack_g1gc".into(),
            jvm_args: String::new(),
            quick_play_server: None,
            dir_path: inst_dir.to_string_lossy().to_string(),
            icon: None,
            playtime_seconds: 0,
            last_played: None,
            created_at: Utc::now().to_rfc3339(),
            gpu_preference: None,
            window_width: None,
            window_height: None,
            fullscreen: false,
            pinned: false,
            pack_icon: None,
            engine: "java".into(),
        };
        db.insert_instance(&inst).unwrap();
        db.record_play_session("inst_p", 120, true).unwrap();
        db.record_play_session("inst_p", 240, true).unwrap();

        let summary = db.get_playtime_summary().unwrap();
        assert_eq!(summary.daily.len(), 7);
        assert_eq!(summary.total_seconds_7d, 360);
        assert_eq!(summary.longest_session_seconds, 240);
        assert_eq!(summary.average_session_seconds, 180);
        assert_eq!(summary.days_played_7d, 1);

        let skin = SkinEntry {
            id: "sk_1".into(),
            name: "ConquestKnight".into(),
            variant: "slim".into(),
            file_path: db.skins_root().join("sk_1.png").to_string_lossy().to_string(),
            source_username: Some("MrKimReal".into()),
            created_at: Utc::now().to_rfc3339(),
        };
        std::fs::write(&skin.file_path, b"dummy").unwrap();
        db.insert_skin(&skin).unwrap();
        assert_eq!(db.list_skins().unwrap().len(), 1);
        db.delete_skin("sk_1").unwrap();
        assert_eq!(db.list_skins().unwrap().len(), 0);

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn pins_instances_first_and_persists_new_settings() {
        let tmp = std::env::temp_dir().join(format!("conq_pin_test_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").expect("open sqlite");

        let mut settings = db.get_settings().unwrap();
        assert!(settings.use_dedicated_gpu);
        assert!(!settings.quick_play_enabled);
        assert!(settings.auto_track_last_server);
        assert!(settings.discord_rpc_enabled);
        assert!(settings.friends_enabled);
        assert!(settings.privacy_share_server);
        assert!(settings.sidebar_auto_collapse);
        assert_eq!(settings.card_animation_style, "both");
        assert_eq!(settings.bg_effect, "none");
        assert_eq!(settings.accent_color, "#dc2626");
        assert!(settings.startup_animation_enabled);

        settings.use_dedicated_gpu = false;
        settings.bg_effect = "binary_shockwave".into();
        settings.card_animation_style = "flip".into();
        settings.sidebar_auto_collapse = false;
        settings.discord_rpc_enabled = false;
        let saved = db.save_settings(&settings).unwrap();
        assert!(!saved.use_dedicated_gpu);
        assert_eq!(saved.bg_effect, "binary_shockwave");
        assert_eq!(saved.card_animation_style, "flip");
        assert!(!saved.sidebar_auto_collapse);
        assert!(!saved.discord_rpc_enabled);

        let make_inst = |id: &str, created: &str| Instance {
            id: id.into(),
            name: id.into(),
            mc_version: "1.21.1".into(),
            loader: "fabric".into(),
            loader_version: None,
            java_path: None,
            ram_mb: 4096,
            jvm_preset: "modpack_g1gc".into(),
            jvm_args: String::new(),
            quick_play_server: None,
            dir_path: db.instances_root().join(id).to_string_lossy().to_string(),
            icon: None,
            playtime_seconds: 0,
            last_played: None,
            created_at: created.into(),
            gpu_preference: None,
            window_width: None,
            window_height: None,
            fullscreen: false,
            pinned: false,
            pack_icon: None,
            engine: "java".into(),
        };
        db.insert_instance(&make_inst("older", "2026-01-01T00:00:00Z")).unwrap();
        db.insert_instance(&make_inst("newer", "2026-02-01T00:00:00Z")).unwrap();

        assert_eq!(db.list_instances().unwrap()[0].id, "newer");
        let pinned = db.set_instance_pinned("older", true).unwrap();
        assert!(pinned.pinned);
        assert_eq!(db.list_instances().unwrap()[0].id, "older");

        db.update_instance_quick_play_server("older", Some("play.conquestmc.top:25566"))
            .unwrap();
        assert_eq!(
            db.get_instance("older").unwrap().unwrap().quick_play_server.as_deref(),
            Some("play.conquestmc.top:25566")
        );

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn switches_storage_root_migrates_data_and_rewrites_paths() {
        let old_dir = std::env::temp_dir().join(format!("conq_stor_old_{}", uuid::Uuid::new_v4()));
        let new_dir = std::env::temp_dir().join(format!("conq_stor_new_{}", uuid::Uuid::new_v4()));
        let ptr_file = std::env::temp_dir().join(format!("conq_ptr_{}.json", uuid::Uuid::new_v4()));

        let db = Storage::open(old_dir.clone(), 4096, "modpack_g1gc").unwrap();
        let inst_dir = db.instances_root().join("inst_m");
        let inst = Instance {
            id: "inst_m".into(),
            name: "MigrateMe".into(),
            mc_version: "1.21.4".into(),
            loader: "fabric".into(),
            loader_version: None,
            java_path: None,
            ram_mb: 4096,
            jvm_preset: "modpack_g1gc".into(),
            jvm_args: String::new(),
            quick_play_server: None,
            dir_path: inst_dir.to_string_lossy().to_string(),
            icon: None,
            playtime_seconds: 500,
            last_played: None,
            created_at: Utc::now().to_rfc3339(),
            gpu_preference: None,
            window_width: None,
            window_height: None,
            fullscreen: false,
            pinned: true,
            pack_icon: Some("data:image/png;base64,AAA".into()),
            engine: "java".into(),
        };
        db.insert_instance(&inst).unwrap();
        std::fs::write(inst_dir.join("mods").join("sample.jar"), b"modbytes").unwrap();

        // Rejects system directory trap
        assert!(normalize_and_validate_storage_root(r"C:\Windows\TempTest").is_err());

        let res = db
            .set_storage_location_with_pointer(
                &new_dir.to_string_lossy(),
                true,
                Some(&ptr_file),
            )
            .unwrap();
        assert!(res.migrated_count >= 2);
        assert_eq!(db.base_dir(), new_dir);
        assert_eq!(read_storage_root_pointer_from(&ptr_file), Some(new_dir.clone()));

        let migrated_inst = db.get_instance("inst_m").unwrap().unwrap();
        assert!(migrated_inst.pinned);
        assert_eq!(migrated_inst.pack_icon.as_deref(), Some("data:image/png;base64,AAA"));
        assert!(Path::new(&migrated_inst.dir_path).starts_with(&new_dir));
        assert!(Path::new(&migrated_inst.dir_path)
            .join("mods")
            .join("sample.jar")
            .is_file());

        let _ = std::fs::remove_dir_all(old_dir);
        let _ = std::fs::remove_dir_all(new_dir);
        let _ = std::fs::remove_file(ptr_file);
    }

    #[test]
    fn persists_custom_background_and_parallax_settings() {
        let dir = std::env::temp_dir().join(format!("conq_bg_test_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(dir.clone(), 4096, "modpack_g1gc").unwrap();
        let mut s = db.get_settings().unwrap();
        assert!(s.bg_parallax_enabled);
        assert_eq!(s.bg_dim, 56);
        assert_eq!(s.bg_blur, 0);

        s.custom_bg_file = "active_bg.gif".into();
        s.bg_parallax_enabled = false;
        s.bg_dim = 99; // clamped to 88
        s.bg_blur = 25; // clamped to 18
        let saved = db.save_settings(&s).unwrap();
        assert_eq!(saved.custom_bg_file, "active_bg.gif");
        assert!(!saved.bg_parallax_enabled);
        assert_eq!(saved.bg_dim, 88);
        assert_eq!(saved.bg_blur, 18);
        assert!(!saved.dock_auto_hide);
        assert!(saved.rail_hold_enabled);
        assert_eq!(saved.rail_hold_ms, 1800);
        assert!(saved.spotify_enabled);
        let mut s2 = saved;
        s2.dock_auto_hide = true;
        s2.rail_hold_enabled = false;
        s2.rail_hold_ms = 5000; // clamped to 3000
        s2.spotify_enabled = false;
        let saved2 = db.save_settings(&s2).unwrap();
        assert!(saved2.dock_auto_hide);
        assert!(!saved2.rail_hold_enabled);
        assert_eq!(saved2.rail_hold_ms, 3000);
        assert!(!saved2.spotify_enabled);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn computes_instance_storage_breakdown_categories() {
        let dir = std::env::temp_dir().join(format!("conq_bd_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::create_dir_all(dir.join("saves").join("MyWorld")).unwrap();
        std::fs::create_dir_all(dir.join("resourcepacks")).unwrap();
        std::fs::create_dir_all(dir.join("shaderpacks")).unwrap();
        std::fs::write(dir.join("mods").join("big.jar"), vec![0u8; 4096]).unwrap();
        std::fs::write(dir.join("mods").join("small.jar"), vec![0u8; 512]).unwrap();
        std::fs::write(dir.join("saves").join("MyWorld").join("region.mca"), vec![0u8; 8192]).unwrap();
        std::fs::write(dir.join("resourcepacks").join("rp.zip"), vec![0u8; 1024]).unwrap();
        std::fs::write(dir.join("shaderpacks").join("sp.zip"), vec![0u8; 2048]).unwrap();
        std::fs::write(dir.join("options.txt"), vec![0u8; 128]).unwrap();

        let bd = build_instance_storage_breakdown("inst-1", &dir);
        assert_eq!(bd.instance_id, "inst-1");
        assert_eq!(bd.total_bytes, 4096 + 512 + 8192 + 1024 + 2048 + 128);
        let mods = bd.categories.iter().find(|c| c.key == "mods").unwrap();
        assert_eq!(mods.size_bytes, 4608);
        assert_eq!(mods.item_count, 2);
        assert_eq!(mods.items[0].name, "big.jar");
        let packs = bd.categories.iter().find(|c| c.key == "resourcepacks").unwrap();
        assert_eq!(packs.size_bytes, 3072);
        let worlds = bd.categories.iter().find(|c| c.key == "worlds").unwrap();
        assert_eq!(worlds.size_bytes, 8192);
        let other = bd.categories.iter().find(|c| c.key == "other").unwrap();
        assert_eq!(other.size_bytes, 128);

        let _ = std::fs::remove_dir_all(dir);
    }
}
