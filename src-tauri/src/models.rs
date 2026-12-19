use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ModLoader {
    Vanilla,
    Fabric,
    NeoForge,
    Forge,
    Quilt,
}

impl ModLoader {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Vanilla => "vanilla",
            Self::Fabric => "fabric",
            Self::NeoForge => "neoforge",
            Self::Forge => "forge",
            Self::Quilt => "quilt",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "fabric" | "fabric-loader" => Self::Fabric,
            "neoforge" => Self::NeoForge,
            "forge" => Self::Forge,
            "quilt" | "quilt-loader" => Self::Quilt,
            _ => Self::Vanilla,
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Vanilla => "Vanilla",
            Self::Fabric => "Fabric",
            Self::NeoForge => "NeoForge",
            Self::Forge => "Forge",
            Self::Quilt => "Quilt",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JvmPreset {
    LowEnd,
    ConquestZgc,
    ModpackG1gc,
    Custom,
}

impl JvmPreset {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::LowEnd => "low_end",
            Self::ConquestZgc => "conquest_zgc",
            Self::ModpackG1gc => "modpack_g1gc",
            Self::Custom => "custom",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "low_end" => Self::LowEnd,
            "conquest_zgc" => Self::ConquestZgc,
            "custom" => Self::Custom,
            _ => Self::ModpackG1gc,
        }
    }
}

fn default_lang() -> String {
    "en".to_string()
}
fn default_ram() -> u32 {
    4096
}
fn default_preset() -> String {
    "modpack_g1gc".to_string()
}
fn default_gpu_pref() -> String {
    "auto".to_string()
}
fn default_win_w() -> u32 {
    1280
}
fn default_win_h() -> u32 {
    720
}
fn default_concurrency() -> usize {
    12
}
fn default_true() -> bool {
    true
}
fn default_skin_variant() -> String {
    "classic".to_string()
}
fn default_auth_flow() -> String {
    "offline".to_string()
}
fn default_theme_mode() -> String {
    "dark".to_string()
}
fn default_accent_color() -> String {
    "#dc2626".to_string()
}
fn default_java_source() -> String {
    "temurin".to_string()
}
fn default_card_animation_style() -> String {
    "both".to_string()
}
fn default_bg_effect() -> String {
    "none".to_string()
}
fn default_engine() -> String {
    "java".to_string()
}
fn default_preferred_browser() -> String {
    "auto".to_string()
}
fn default_bg_dim() -> u8 {
    56
}
fn default_rail_hold_ms() -> u32 {
    1800
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default = "default_lang")]
    pub language: String,
    #[serde(default = "default_ram")]
    pub default_ram_mb: u32,
    #[serde(default = "default_preset")]
    pub default_jvm_preset: String,
    #[serde(default)]
    pub default_jvm_args: String,
    #[serde(default)]
    pub default_java_path: String,
    #[serde(default = "default_gpu_pref")]
    pub gpu_preference: String,
    #[serde(default)]
    pub gpu_adapter_name: String,
    #[serde(default = "default_true")]
    pub use_dedicated_gpu: bool,
    #[serde(default = "default_win_w")]
    pub window_width: u32,
    #[serde(default = "default_win_h")]
    pub window_height: u32,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default = "default_concurrency")]
    pub max_concurrent_downloads: usize,
    #[serde(default)]
    pub curseforge_api_key: String,
    #[serde(default)]
    pub msa_client_id: String,
    #[serde(default)]
    pub close_launcher_on_play: bool,
    #[serde(default)]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub minimize_on_launch: bool,
    #[serde(default = "default_true")]
    pub double_click_to_launch: bool,
    #[serde(default)]
    pub always_open_console: bool,
    #[serde(default)]
    pub disable_playtime_tracking: bool,
    #[serde(default)]
    pub skip_delete_confirmation: bool,
    #[serde(default)]
    pub launch_after_install: bool,
    #[serde(default = "default_true")]
    pub pixel_bg_enabled: bool,
    #[serde(default)]
    pub open_on_startup: bool,
    #[serde(default)]
    pub data_dir: String,
    #[serde(default = "default_theme_mode")]
    pub theme_mode: String,
    #[serde(default = "default_accent_color")]
    pub accent_color: String,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default = "default_true")]
    pub sidebar_auto_collapse: bool,
    #[serde(default = "default_true")]
    pub glass_effects: bool,
    #[serde(default = "default_java_source")]
    pub java_source: String,
    #[serde(default)]
    pub bg_color: String,
    #[serde(default)]
    pub pixel_wave_color: String,
    #[serde(default = "default_bg_effect")]
    pub bg_effect: String,
    #[serde(default = "default_card_animation_style")]
    pub card_animation_style: String,
    #[serde(default = "default_true")]
    pub startup_animation_enabled: bool,
    #[serde(default = "default_true")]
    pub quick_play_enabled: bool,
    #[serde(default = "default_true")]
    pub auto_track_last_server: bool,
    #[serde(default = "default_true")]
    pub discord_rpc_enabled: bool,
    #[serde(default = "default_true")]
    pub friends_enabled: bool,
    #[serde(default = "default_true")]
    pub privacy_share_server: bool,
    #[serde(default)]
    pub telemetry_license_key: String,
    #[serde(default)]
    pub social_api_url: String,
    #[serde(default = "default_preferred_browser")]
    pub preferred_browser: String,
    #[serde(default)]
    pub horizon_tag: String,
    #[serde(default)]
    pub official_minecraft_dir: String,
    #[serde(default = "default_true")]
    pub launcher_auto_check_updates: bool,
    #[serde(default)]
    pub custom_bg_file: String,
    #[serde(default = "default_true")]
    pub bg_parallax_enabled: bool,
    #[serde(default = "default_bg_dim")]
    pub bg_dim: u8,
    #[serde(default)]
    pub bg_blur: u8,
    #[serde(default)]
    pub dock_auto_hide: bool,
    #[serde(default = "default_true")]
    pub rail_hold_enabled: bool,
    #[serde(default = "default_rail_hold_ms")]
    pub rail_hold_ms: u32,
    #[serde(default = "default_true")]
    pub spotify_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomBgPayload {
    pub file_name: String,
    pub mime: String,
    pub data_url: String,
    pub is_gif: bool,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountPublic {
    pub id: String,
    pub kind: String, // "offline" | "msa"
    #[serde(default = "default_auth_flow")]
    pub auth_flow: String, // "offline" | "live_webview" | "azure_device"
    pub username: String,
    pub uuid: String,
    pub active: bool,
    pub expires_at: Option<i64>,
    pub created_at: String,
    #[serde(default)]
    pub skin_url: Option<String>,
    #[serde(default = "default_skin_variant")]
    pub skin_variant: String, // "classic" | "slim"
    #[serde(default)]
    pub cape_id: Option<String>,
    #[serde(default)]
    pub local_skin_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AccountRecord {
    pub public: AccountPublic,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub id: String,
    pub name: String,
    pub mc_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub java_path: Option<String>,
    pub ram_mb: u32,
    pub jvm_preset: String,
    pub jvm_args: String,
    pub quick_play_server: Option<String>,
    pub dir_path: String,
    pub icon: Option<String>,
    pub playtime_seconds: i64,
    pub last_played: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub gpu_preference: Option<String>,
    #[serde(default)]
    pub window_width: Option<u32>,
    #[serde(default)]
    pub window_height: Option<u32>,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub pack_icon: Option<String>,
    #[serde(default = "default_engine")]
    pub engine: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInstanceRequest {
    pub name: String,
    pub mc_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub ram_mb: Option<u32>,
    pub jvm_preset: Option<String>,
    pub quick_play_server: Option<String>,
    pub icon: Option<String>,
    #[serde(default)]
    pub engine: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInstanceRequest {
    pub id: String,
    pub name: String,
    pub java_path: Option<String>,
    pub ram_mb: u32,
    pub jvm_preset: String,
    pub jvm_args: String,
    pub quick_play_server: Option<String>,
    pub icon: Option<String>,
    pub gpu_preference: Option<String>,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub fullscreen: Option<bool>,
    #[serde(default)]
    pub engine: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaRuntime {
    pub id: String,
    pub path: String,
    pub major_version: u32,
    pub full_version: String,
    pub vendor: String,
    pub arch: String,
    pub managed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareInfo {
    pub cpu_brand: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    pub recommended_ram_mb: u32,
    pub recommended_preset: String,
    pub recommended_tier: String,
    pub os_name: String,
    pub arch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuAdapterInfo {
    pub name: String,
    pub vendor: String,
    pub vram_mb: u64,
    pub kind: String, // "discrete" | "integrated" | "other"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McVersionEntry {
    pub id: String,
    pub kind: String,
    pub release_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoaderVersionEntry {
    pub version: String,
    pub stable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentFileItem {
    pub filename: String,
    pub enabled: bool,
    pub size_bytes: u64,
    pub sha1: Option<String>,
    pub source_platform: Option<String>,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub icon_data_url: Option<String>,
    #[serde(default)]
    pub project_url: Option<String>,
    #[serde(default)]
    pub is_dir: bool,
    #[serde(default)]
    pub full_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub platform: String, // "modrinth" | "curseforge"
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub icon_url: Option<String>,
    #[serde(default)]
    pub banner_url: Option<String>,
    #[serde(default)]
    pub theme_color: Option<String>,
    pub downloads: u64,
    pub project_type: String,
    pub categories: Vec<String>,
    #[serde(default)]
    pub display_categories: Vec<String>,
    #[serde(default)]
    pub latest_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDiscussionItem {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub author: String,
    pub author_avatar: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub comments_count: u64,
    pub labels: Vec<String>,
    pub body_excerpt: String,
    pub html_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDiscussionsResponse {
    pub repo_slug: Option<String>,
    pub repo_url: Option<String>,
    pub items: Vec<ProjectDiscussionItem>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub total_hits: u64,
    pub hits: Vec<SearchHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectGalleryItem {
    pub url: String,
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDetail {
    pub platform: String,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub summary: String,
    pub body: String,
    pub body_format: String, // "markdown" | "html"
    pub project_type: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub followers: u64,
    pub categories: Vec<String>,
    pub loaders: Vec<String>,
    pub game_versions: Vec<String>,
    pub authors: Vec<String>,
    pub license_name: Option<String>,
    pub updated_at: String,
    pub web_url: String,
    pub source_url: Option<String>,
    pub issues_url: Option<String>,
    pub wiki_url: Option<String>,
    pub discord_url: Option<String>,
    pub gallery: Vec<ProjectGalleryItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectVersionInfo {
    pub platform: String,
    pub id: String,
    pub name: String,
    pub version_number: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub date_published: String,
    pub file_name: String,
    pub file_size: u64,
    pub download_url: Option<String>,
    pub manual_url: Option<String>,
    #[serde(default)]
    pub changelog: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockedMod {
    pub name: String,
    pub manual_url: String,
    pub file_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub installed_files: Vec<String>,
    pub blocked_mods: Vec<BlockedMod>,
    pub instance_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub format: String, // "mrpack" | "curseforge" | "prism"
    pub name: String,
    pub version: Option<String>,
    pub mc_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub file_count: usize,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgressEvent {
    pub task_id: String,
    pub stage: String,
    pub completed: usize,
    pub total: usize,
    pub current_file: String,
    pub percent: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameLogEvent {
    pub instance_id: String,
    pub line: String,
    pub level: String, // "info" | "warn" | "error" | "launcher"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceStatusEvent {
    pub instance_id: String,
    pub status: String, // "idle" | "preparing" | "running" | "crashed"
    pub exit_code: Option<i32>,
    pub crash_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MsaDeviceCodePrompt {
    pub user_code: String,
    pub device_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConquestHubInfo {
    pub online: bool,
    pub release_version: Option<String>,
    pub mc_version: Option<String>,
    pub jar_filename: Option<String>,
    pub size_bytes: Option<u64>,
    pub sha256: Option<String>,
    pub changelog_en: Option<String>,
    pub changelog_vi: Option<String>,
    pub site_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedFileRecord {
    pub instance_id: String,
    pub rel_path: String,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub file_size: u64,
    pub source_platform: Option<String>,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub download_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinEntry {
    pub id: String,
    pub name: String,
    pub variant: String, // "classic" | "slim"
    pub file_path: String,
    pub source_username: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapeEntry {
    pub id: String,
    pub alias: String,
    pub url: String,
    pub state: String,
    #[serde(default)]
    pub data_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSkinProfile {
    pub account_id: String,
    pub username: String,
    pub kind: String,
    pub variant: String,
    pub skin_data_url: Option<String>,
    pub capes: Vec<CapeEntry>,
    pub active_cape_id: Option<String>,
    #[serde(default)]
    pub active_cape_data_url: Option<String>,
    #[serde(default)]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaytimeDayPoint {
    pub date: String,
    pub seconds: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaytimeSummary {
    pub total_seconds_7d: i64,
    pub average_session_seconds: i64,
    pub longest_session_seconds: i64,
    pub days_played_7d: usize,
    pub daily: Vec<PlaytimeDayPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MinecraftNewsItem {
    pub title: String,
    pub category: String,
    pub date: String,
    pub image_url: Option<String>,
    pub summary: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageItemEntry {
    pub id: String,
    pub kind: String, // "instance" | "assets" | "libraries" | "runtimes" | "skins" | "cache"
    pub name: String,
    pub subtitle: String,
    pub size_bytes: u64,
    pub required: bool,
    pub icon: Option<String>,
    pub last_played: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceStorageItem {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceStorageCategory {
    pub key: String,
    pub label: String,
    pub size_bytes: u64,
    pub item_count: usize,
    pub items: Vec<InstanceStorageItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceStorageBreakdown {
    pub instance_id: String,
    pub total_bytes: u64,
    pub categories: Vec<InstanceStorageCategory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceSizeEntry {
    pub id: String,
    pub name: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RealtimeWeatherHour {
    pub hour: u8,
    pub temp_c: f64,
    pub weather_code: u32,
    pub cloud_cover: u8,
    pub precip_prob: u8,
    pub condition: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RealtimeWeatherResponse {
    pub city: String,
    pub region: String,
    pub current_temp_c: f64,
    pub high_c: f64,
    pub low_c: f64,
    pub current_hour: f64,
    pub sunrise_hour: f64,
    pub sunset_hour: f64,
    pub hourly: Vec<RealtimeWeatherHour>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageDeleteTarget {
    pub id: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageStats {
    pub data_dir: String,
    pub instances_bytes: u64,
    pub meta_bytes: u64,
    pub assets_bytes: u64,
    pub libraries_bytes: u64,
    pub runtimes_bytes: u64,
    pub skins_bytes: u64,
    pub cache_bytes: u64,
    pub disk_total_bytes: u64,
    pub disk_free_bytes: u64,
    pub items: Vec<StorageItemEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SklauncherInstancePreview {
    pub id: String,
    pub name: String,
    pub mc_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub directory: String,
    pub mod_count: usize,
    pub icon_data_url: Option<String>,
    pub memory_max: Option<u32>,
    pub use_dedicated_gpu: bool,
    pub last_played: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldEntry {
    pub folder_name: String,
    pub size_bytes: u64,
    pub modified_at: Option<String>,
    pub icon_data_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotEntry {
    pub filename: String,
    pub size_bytes: u64,
    pub modified_at: Option<String>,
    pub data_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveInfo {
    pub path: String,
    pub label: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub is_current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageLocationResult {
    pub active_root: String,
    pub migrated_count: usize,
    pub restart_recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickPlayUpdatedEvent {
    pub instance_id: String,
    pub quick_play_server: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendEntry {
    pub id: String,
    pub owner_account_id: String,
    pub username: String,
    pub uuid: String,
    pub avatar_url: String,
    pub note: String,
    pub last_server: Option<String>,
    pub source: String, // "manual" | "xbox" | "mongodb"
    pub added_at: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub playing_instance: Option<String>,
    #[serde(default)]
    pub status_text: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendRequestEntry {
    pub id: String,
    pub from_username: String,
    pub from_uuid: String,
    pub to_username: String,
    pub avatar_url: String,
    pub direction: String, // "incoming" | "outgoing"
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendsListResponse {
    pub account_type: String, // "microsoft" | "offline"
    pub locked_reason: Option<String>,
    pub friends: Vec<FriendEntry>,
    #[serde(default)]
    pub requests: Vec<FriendRequestEntry>,
    #[serde(default)]
    pub backend_mode: String, // "mongodb" | "local"
    #[serde(default)]
    pub self_username: Option<String>,
    #[serde(default)]
    pub status_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherUpdateInfo {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_id: Option<String>,
    pub filename: Option<String>,
    pub size_bytes: Option<u64>,
    pub sha256: Option<String>,
    pub download_url: Option<String>,
    pub changelog_en: Option<String>,
    pub changelog_vi: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HorizonReleaseInfo {
    pub tag: String,
    pub name: String,
    pub asset_name: String,
    pub download_url: String,
    pub size_bytes: u64,
    pub published_at: String,
    pub prerelease: bool,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub is_installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HorizonStatus {
    pub installed: bool,
    pub installed_tag: Option<String>,
    #[serde(default)]
    pub installed_name: Option<String>,
    #[serde(default)]
    pub installed_published_at: Option<String>,
    pub binary_path: Option<String>,
    pub resources_ready: bool,
    pub supported_mc_version: String,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default)]
    pub official_minecraft_dir: Option<String>,
    #[serde(default)]
    pub official_mc_found: bool,
    pub latest_release: Option<HorizonReleaseInfo>,
    #[serde(default)]
    pub releases: Vec<HorizonReleaseInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledBrowserInfo {
    pub brave_path: Option<String>,
    pub chrome_path: Option<String>,
    pub edge_path: Option<String>,
    pub preferred: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldInstallResult {
    pub folder_name: String,
    pub display_name: String,
    pub extracted_files: usize,
}
