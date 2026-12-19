pub mod auth;
pub mod conquest_hub;
pub mod downloader;
pub mod error;
pub mod gpu;
pub mod horizon;
pub mod java;
pub mod loaders;
pub mod models;
pub mod mods;
pub mod mojang;
pub mod pack_io;
pub mod process;
pub mod skins;
pub mod social;
pub mod storage;
pub mod system;
pub mod telemetry;
pub mod worlds;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::Utc;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::auth::{
    build_live_authorize_url, create_offline_account_record, exchange_live_code_for_account,
    extract_live_oauth_code, new_random_id, poll_msa_device_login, start_msa_device_login,
    MsaPollOutcome,
};
use crate::downloader::{build_http_client, download_file_verified_cancellable, safe_join_rel, ProgressCallback, TaskRegistry};
use crate::error::{AppResult, LauncherError};
use crate::models::{
    AccountPublic, AccountSkinProfile, AppSettings, ConquestHubInfo, ContentFileItem,
    CreateInstanceRequest, CustomBgPayload, DownloadProgressEvent, DriveInfo, FriendEntry,
    FriendsListResponse,
    GameLogEvent, GpuAdapterInfo, HardwareInfo, HorizonStatus, ImportPreview, InstallResult,
    InstalledBrowserInfo, Instance, InstanceSizeEntry, InstanceStatusEvent,
    InstanceStorageBreakdown, JavaRuntime, LauncherUpdateInfo,
    LoaderVersionEntry, McVersionEntry, MinecraftNewsItem, MsaDeviceCodePrompt, PlaytimeSummary,
    ProjectDetail, ProjectDiscussionsResponse, ProjectVersionInfo, QuickPlayUpdatedEvent,
    RealtimeWeatherResponse, ScreenshotEntry, SearchHit, SearchResponse, SkinEntry, SklauncherInstancePreview,
    StorageDeleteTarget, StorageLocationResult, StorageStats, UpdateInstanceRequest,
    WorldInstallResult,
};
use crate::worlds::WorldInfo;
use crate::process::{
    launch_instance_with_options, repair_instance_files, LaunchTarget, LogCallback, ProcessManager,
    QuickPlayCallback, StatusCallback,
};
use crate::social::DiscordRpcManager;
use crate::storage::{dir_size, Storage};
use crate::system::detect_hardware;

pub struct AppState {
    pub storage: Arc<Storage>,
    pub http: reqwest::Client,
    pub procs: Arc<ProcessManager>,
    pub tasks: Arc<TaskRegistry>,
    pub api_cache: Arc<crate::mods::ApiCache>,
    pub gpus_cache: Arc<std::sync::Mutex<Option<Vec<GpuAdapterInfo>>>>,
    pub discord_rpc: Arc<DiscordRpcManager>,
    pub browser_url: Arc<std::sync::Mutex<String>>,
    pub spotify_state: Arc<std::sync::Mutex<SpotifyPlayerState>>,
    pub hardware: HardwareInfo,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpotifyPlayerState {
    pub active: bool,
    pub visible: bool,
    pub playing: bool,
    pub track: String,
    pub artist: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapState {
    pub settings: AppSettings,
    pub hardware: HardwareInfo,
    pub gpus: Vec<GpuAdapterInfo>,
    pub accounts: Vec<AccountPublic>,
    pub instances: Vec<Instance>,
    pub runtimes: Vec<JavaRuntime>,
    pub statuses: HashMap<String, String>,
    pub spotify_embedded_supported: bool,
    pub auto_update_in_place_supported: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInstallResult {
    pub path: String,
    pub should_exit: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MsaPollResponse {
    pub status: String, // "pending" | "completed"
    pub account: Option<AccountPublic>,
}

fn make_progress_cb(app: &AppHandle) -> ProgressCallback {
    let app_handle = app.clone();
    Arc::new(move |ev: DownloadProgressEvent| {
        let _ = app_handle.emit("download-progress", ev);
    })
}

fn emit_terminal_progress<T>(app: &AppHandle, task_id: &str, res: &AppResult<T>) {
    let ev = match res {
        Ok(_) => DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: "done".into(),
            completed: 1,
            total: 1,
            current_file: String::new(),
            percent: 100.0,
        },
        Err(LauncherError::Cancelled) => DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: "cancelled".into(),
            completed: 0,
            total: 1,
            current_file: String::new(),
            percent: 0.0,
        },
        Err(err) => DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: "error".into(),
            completed: 0,
            total: 1,
            current_file: err.to_string(),
            percent: 0.0,
        },
    };
    let _ = app.emit("download-progress", ev);
}

fn resolve_data_dir() -> AppResult<PathBuf> {
    crate::storage::resolve_effective_data_dir()
}

#[tauri::command]
async fn get_bootstrap_state(state: State<'_, AppState>) -> AppResult<BootstrapState> {
    let gpus = state
        .gpus_cache
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default();
    Ok(BootstrapState {
        settings: state.storage.get_settings()?,
        hardware: state.hardware.clone(),
        gpus,
        accounts: state.storage.list_accounts()?,
        instances: state.storage.list_instances()?,
        runtimes: state.storage.list_java_runtimes()?,
        statuses: state.procs.all_statuses(),
        spotify_embedded_supported: cfg!(windows),
        auto_update_in_place_supported: cfg!(windows)
            || (cfg!(target_os = "linux")
                && std::env::var("APPIMAGE")
                    .ok()
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)),
    })
}

#[tauri::command]
async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> AppResult<AppSettings> {
    let saved = state.storage.save_settings(&settings)?;
    if !saved.spotify_enabled {
        shutdown_spotify_webview(&app, &state.spotify_state);
    }
    let _ = crate::gpu::set_windows_startup(saved.open_on_startup);
    let rpc = state.discord_rpc.clone();
    let rpc_en = saved.discord_rpc_enabled;
    let share_srv = saved.privacy_share_server;
    tokio::task::spawn_blocking(move || {
        rpc.apply_settings(rpc_en, share_srv);
    });
    Ok(saved)
}

#[tauri::command]
async fn detect_gpus(state: State<'_, AppState>) -> AppResult<Vec<GpuAdapterInfo>> {
    let gpus = tokio::task::spawn_blocking(crate::gpu::detect_gpus)
        .await
        .unwrap_or_default();
    if let Ok(mut guard) = state.gpus_cache.lock() {
        *guard = Some(gpus.clone());
    }
    Ok(gpus)
}

#[tauri::command]
async fn list_accounts(state: State<'_, AppState>) -> AppResult<Vec<AccountPublic>> {
    state.storage.list_accounts()
}

#[tauri::command]
async fn add_offline_account(
    state: State<'_, AppState>,
    username: String,
) -> AppResult<AccountPublic> {
    let rec = create_offline_account_record(&username, true)?;
    state.storage.upsert_account(&rec)
}

#[tauri::command]
async fn set_active_account(state: State<'_, AppState>, id: String) -> AppResult<()> {
    state.storage.set_active_account(&id)?;
    let _ = crate::skins::auto_sync_minecraft_launcher_skins_if_changed(&state.storage);
    Ok(())
}

#[tauri::command]
async fn delete_account(state: State<'_, AppState>, id: String) -> AppResult<()> {
    state.storage.delete_account(&id)
}

#[tauri::command]
async fn start_msa_webview_login(app: AppHandle) -> AppResult<()> {
    if let Some(existing) = app.get_webview_window("msa-login") {
        let _ = existing.set_focus();
        return Ok(());
    }

    let auth_url: tauri::Url = build_live_authorize_url()
        .parse()
        .map_err(|e| LauncherError::Other(format!("Invalid Microsoft OAuth URL: {e}")))?;

    let handled = Arc::new(AtomicBool::new(false));
    let handled_nav = handled.clone();
    let handled_close = handled.clone();
    let app_nav = app.clone();
    let app_close = app.clone();

    let win = WebviewWindowBuilder::new(&app, "msa-login", WebviewUrl::External(auth_url))
        .title("Sign in with Microsoft — Conquest Launcher")
        .inner_size(520.0, 680.0)
        .center()
        .resizable(true)
        .on_navigation(move |nav_url| {
            if let Some(res) = extract_live_oauth_code(nav_url.as_str()) {
                if !handled_nav.swap(true, Ordering::SeqCst) {
                    let app_clone = app_nav.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Some(w) = app_clone.get_webview_window("msa-login") {
                            let _ = w.close();
                        }
                        match res {
                            Ok(code) => {
                                let st = app_clone.state::<AppState>();
                                match exchange_live_code_for_account(&st.http, &code).await {
                                    Ok(rec) => match st.storage.upsert_account(&rec) {
                                        Ok(pub_acc) => {
                                            let _ = app_clone.emit(
                                                "msa-login-result",
                                                serde_json::json!({ "ok": true, "account": pub_acc }),
                                            );
                                        }
                                        Err(e) => {
                                            let _ = app_clone.emit(
                                                "msa-login-result",
                                                serde_json::json!({ "ok": false, "error": e.to_string() }),
                                            );
                                        }
                                    },
                                    Err(e) => {
                                        let _ = app_clone.emit(
                                            "msa-login-result",
                                            serde_json::json!({ "ok": false, "error": e.to_string() }),
                                        );
                                    }
                                }
                            }
                            Err(err_msg) => {
                                let _ = app_clone.emit(
                                    "msa-login-result",
                                    serde_json::json!({ "ok": false, "error": err_msg }),
                                );
                            }
                        }
                    });
                }
                return false;
            }
            true
        })
        .build()
        .map_err(|e| LauncherError::Other(format!("Failed to open Microsoft login window: {e}")))?;

    win.on_window_event(move |ev| {
        if let WindowEvent::Destroyed = ev {
            if !handled_close.load(Ordering::SeqCst) {
                let _ = app_close.emit(
                    "msa-login-result",
                    serde_json::json!({ "ok": false, "cancelled": true }),
                );
            }
        }
    });

    Ok(())
}

#[tauri::command]
async fn start_msa_login(state: State<'_, AppState>) -> AppResult<MsaDeviceCodePrompt> {
    let settings = state.storage.get_settings()?;
    start_msa_device_login(&state.http, &settings.msa_client_id).await
}

#[tauri::command]
async fn poll_msa_login(
    state: State<'_, AppState>,
    device_code: String,
) -> AppResult<MsaPollResponse> {
    let settings = state.storage.get_settings()?;
    match poll_msa_device_login(&state.http, &settings.msa_client_id, &device_code).await? {
        MsaPollOutcome::Pending => Ok(MsaPollResponse {
            status: "pending".into(),
            account: None,
        }),
        MsaPollOutcome::Completed(rec) => {
            let pub_acc = state.storage.upsert_account(&rec)?;
            Ok(MsaPollResponse {
                status: "completed".into(),
                account: Some(pub_acc),
            })
        }
    }
}

#[tauri::command]
async fn cancel_download_task(state: State<'_, AppState>, task_id: String) -> AppResult<bool> {
    Ok(state.tasks.cancel(&task_id))
}

#[tauri::command]
async fn list_mc_versions(
    state: State<'_, AppState>,
    include_snapshots: bool,
) -> AppResult<Vec<McVersionEntry>> {
    crate::mojang::list_mc_versions(&state.http, &state.storage.meta_root(), include_snapshots)
        .await
}

#[tauri::command]
async fn list_loader_versions(
    state: State<'_, AppState>,
    loader: String,
    mc_version: String,
) -> AppResult<Vec<LoaderVersionEntry>> {
    crate::loaders::list_loader_versions(&state.http, &loader, &mc_version).await
}

#[tauri::command]
async fn list_instances(state: State<'_, AppState>) -> AppResult<Vec<Instance>> {
    state.storage.list_instances()
}

#[tauri::command]
async fn create_instance(
    state: State<'_, AppState>,
    req: CreateInstanceRequest,
) -> AppResult<Instance> {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(LauncherError::Validation("Instance name cannot be empty".into()));
    }
    let settings = state.storage.get_settings()?;
    let id = new_random_id("inst");
    let dir_path = state.storage.instances_root().join(&id);
    let engine = req
        .engine
        .as_deref()
        .filter(|e| e.eq_ignore_ascii_case("horizon"))
        .map(|_| "horizon".to_string())
        .unwrap_or_else(|| "java".to_string());
    let is_horizon = engine == "horizon";
    let mc_version = if is_horizon {
        crate::horizon::HORIZON_SUPPORTED_MC.to_string()
    } else {
        req.mc_version.trim().to_string()
    };
    let loader = if is_horizon {
        "horizon".to_string()
    } else {
        crate::models::ModLoader::from_str_lossy(&req.loader)
            .as_str()
            .to_string()
    };
    let loader_version = if is_horizon {
        None
    } else {
        req.loader_version
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let inst = Instance {
        id: id.clone(),
        name,
        mc_version,
        loader,
        loader_version,
        java_path: None,
        ram_mb: req.ram_mb.unwrap_or(settings.default_ram_mb).clamp(512, 65536),
        jvm_preset: req
            .jvm_preset
            .unwrap_or(settings.default_jvm_preset)
            .trim()
            .to_string(),
        jvm_args: String::new(),
        quick_play_server: req
            .quick_play_server
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        dir_path: dir_path.to_string_lossy().to_string(),
        icon: req.icon.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
        playtime_seconds: 0,
        last_played: None,
        created_at: Utc::now().to_rfc3339(),
        gpu_preference: Some("inherit".into()),
        window_width: None,
        window_height: None,
        fullscreen: false,
        pinned: false,
        pack_icon: None,
        engine,
    };
    state.storage.insert_instance(&inst)?;
    Ok(inst)
}

#[tauri::command]
async fn toggle_pin_instance(
    state: State<'_, AppState>,
    instance_id: String,
    pinned: bool,
) -> AppResult<Instance> {
    state.storage.set_instance_pinned(&instance_id, pinned)
}

#[tauri::command]
async fn get_instance_pack_icon(
    state: State<'_, AppState>,
    instance_id: String,
) -> AppResult<Option<String>> {
    crate::pack_io::resolve_or_backfill_instance_pack_icon(&state.http, &state.storage, &instance_id).await
}

#[tauri::command]
async fn update_instance(
    state: State<'_, AppState>,
    req: UpdateInstanceRequest,
) -> AppResult<Instance> {
    let mut inst = state
        .storage
        .get_instance(&req.id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let trimmed = req.name.trim();
    if trimmed.is_empty() {
        return Err(LauncherError::Validation("Instance name cannot be empty".into()));
    }
    inst.name = trimmed.to_string();
    inst.java_path = req
        .java_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    inst.ram_mb = req.ram_mb.clamp(512, 65536);
    inst.jvm_preset = req.jvm_preset.trim().to_string();
    inst.jvm_args = req.jvm_args.trim().to_string();
    inst.quick_play_server = req
        .quick_play_server
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(icon) = req.icon {
        let cleaned = icon.trim().to_string();
        inst.icon = if cleaned.is_empty() { None } else { Some(cleaned) };
    }
    if let Some(gp) = req.gpu_preference {
        let g = gp.trim().to_string();
        inst.gpu_preference = if g.is_empty() { Some("inherit".into()) } else { Some(g) };
    }
    inst.window_width = req.window_width.map(|w| w.clamp(640, 7680));
    inst.window_height = req.window_height.map(|h| h.clamp(480, 4320));
    if let Some(fs) = req.fullscreen {
        inst.fullscreen = fs;
    }
    if let Some(eng) = req.engine {
        inst.engine = if eng.trim().eq_ignore_ascii_case("horizon") {
            "horizon".to_string()
        } else {
            "java".to_string()
        };
    }
    state.storage.update_instance(&inst)?;
    Ok(inst)
}

#[tauri::command]
async fn duplicate_instance(state: State<'_, AppState>, id: String) -> AppResult<Instance> {
    let src = state
        .storage
        .get_instance(&id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let new_id = new_random_id("inst");
    let dst_dir = state.storage.instances_root().join(&new_id);
    copy_dir_recursive(Path::new(&src.dir_path), &dst_dir)?;

    let cloned = Instance {
        id: new_id.clone(),
        name: format!("{} (Copy)", src.name),
        mc_version: src.mc_version.clone(),
        loader: src.loader.clone(),
        loader_version: src.loader_version.clone(),
        java_path: src.java_path.clone(),
        ram_mb: src.ram_mb,
        jvm_preset: src.jvm_preset.clone(),
        jvm_args: src.jvm_args.clone(),
        quick_play_server: src.quick_play_server.clone(),
        dir_path: dst_dir.to_string_lossy().to_string(),
        icon: src.icon.clone(),
        playtime_seconds: 0,
        last_played: None,
        created_at: Utc::now().to_rfc3339(),
        gpu_preference: src.gpu_preference.clone(),
        window_width: src.window_width,
        window_height: src.window_height,
        fullscreen: src.fullscreen,
        pinned: false,
        pack_icon: src.pack_icon.clone(),
        engine: src.engine.clone(),
    };
    state.storage.insert_instance(&cloned)?;
    for mut tf in state.storage.list_tracked_files(&id)? {
        tf.instance_id = new_id.clone();
        state.storage.upsert_tracked_file(&tf)?;
    }
    Ok(cloned)
}

#[tauri::command]
async fn repair_instance(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    task_id: Option<String>,
) -> AppResult<()> {
    let tid = task_id.unwrap_or_else(|| format!("repair-{id}"));
    let cb = make_progress_cb(&app);
    let res = repair_instance_files(
        &state.http,
        state.storage.clone(),
        state.tasks.clone(),
        id,
        tid.clone(),
        Some(cb),
    )
    .await;
    state.procs.clear_prep_cache();
    emit_terminal_progress(&app, &tid, &res);
    res
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> AppResult<()> {
    std::fs::create_dir_all(dst)?;
    if !src.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let out = dst.join(entry.file_name());
        if p.is_dir() {
            copy_dir_recursive(&p, &out)?;
        } else if p.is_file() {
            std::fs::copy(&p, &out)?;
        }
    }
    Ok(())
}

#[tauri::command]
async fn delete_instance(state: State<'_, AppState>, id: String) -> AppResult<()> {
    let _ = state.procs.stop_instance(&id);
    if let Some(inst) = state.storage.get_instance(&id)? {
        state.storage.delete_instance_row(&id)?;
        let dir = Path::new(&inst.dir_path);
        if dir.starts_with(state.storage.instances_root()) && dir.is_dir() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    Ok(())
}

#[tauri::command]
async fn scan_java_runtimes(state: State<'_, AppState>) -> AppResult<Vec<JavaRuntime>> {
    let found = crate::java::scan_system_javas(&state.storage.runtimes_root());
    state.storage.replace_java_runtimes(&found)?;
    state.storage.list_java_runtimes()
}

#[tauri::command]
async fn pick_java_executable(app: AppHandle) -> AppResult<Option<String>> {
    let res = tokio::task::spawn_blocking(move || {
        #[cfg(windows)]
        let picker = app
            .dialog()
            .file()
            .add_filter("Java Executable (javaw.exe, java.exe)", &["exe"]);
        #[cfg(not(windows))]
        let picker = app.dialog().file();

        picker
            .blocking_pick_file()
            .and_then(|fp| fp.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;
    Ok(res)
}

#[tauri::command]
async fn add_custom_java_runtime(
    state: State<'_, AppState>,
    path: String,
) -> AppResult<JavaRuntime> {
    let rt = crate::java::probe_java_binary(Path::new(path.trim()), false).ok_or_else(|| {
        LauncherError::Validation(
            "Selected file is not a valid Java runtime executable".into(),
        )
    })?;
    state.storage.upsert_java_runtime(&rt)?;
    Ok(rt)
}

#[tauri::command]
async fn test_java_runtime(path: String) -> AppResult<JavaRuntime> {
    crate::java::probe_java_binary(Path::new(path.trim()), false).ok_or_else(|| {
        LauncherError::Validation("Java executable test failed (-version did not respond)".into())
    })
}

#[tauri::command]
async fn remove_java_runtime(state: State<'_, AppState>, id: String) -> AppResult<()> {
    if let Some(rt) = state.storage.delete_java_runtime(&id)? {
        if rt.managed {
            let p = Path::new(&rt.path);
            if let Some(bin_dir) = p.parent() {
                if let Some(jdk_root) = bin_dir.parent() {
                    if jdk_root.starts_with(state.storage.runtimes_root()) && jdk_root.is_dir() {
                        let _ = std::fs::remove_dir_all(jdk_root);
                    }
                }
            }
        }
    }
    Ok(())
}

#[tauri::command]
async fn install_java_runtime(
    app: AppHandle,
    state: State<'_, AppState>,
    major: u32,
    source: Option<String>,
    task_id: Option<String>,
) -> AppResult<JavaRuntime> {
    let tid = task_id.unwrap_or_else(|| format!("java-{major}"));
    let resolved_source = source
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            state
                .storage
                .get_settings()
                .map(|s| s.java_source)
                .unwrap_or_else(|_| "temurin".to_string())
        });
    let cancel = state.tasks.register(&tid);
    let cb = make_progress_cb(&app);
    let res = crate::java::install_java_from_source(
        &state.http,
        major,
        &resolved_source,
        &state.storage.runtimes_root(),
        &tid,
        Some(cb),
        Some(cancel),
    )
    .await;
    state.tasks.finish(&tid);
    emit_terminal_progress(&app, &tid, &res);
    let rt = res?;
    let mut current = crate::java::scan_system_javas(&state.storage.runtimes_root());
    if !current.iter().any(|x| x.path == rt.path) {
        current.push(rt.clone());
    }
    state.storage.replace_java_runtimes(&current)?;
    Ok(rt)
}

#[tauri::command]
async fn search_content(
    state: State<'_, AppState>,
    platform: String,
    query: String,
    project_type: String,
    mc_version: Option<String>,
    loader: Option<String>,
    categories: Option<Vec<String>>,
    sort: Option<String>,
    offset: u32,
    limit: u32,
) -> AppResult<SearchResponse> {
    if platform.eq_ignore_ascii_case("curseforge") {
        let settings = state.storage.get_settings()?;
        crate::mods::search_curseforge(
            &state.http,
            &settings.curseforge_api_key,
            &query,
            &project_type,
            mc_version.as_deref(),
            loader.as_deref(),
            offset,
            limit,
        )
        .await
    } else {
        let cats = categories.unwrap_or_default();
        crate::mods::search_modrinth(
            &state.http,
            Some(&state.api_cache),
            &query,
            &project_type,
            mc_version.as_deref(),
            loader.as_deref(),
            &cats,
            sort.as_deref(),
            offset,
            limit,
        )
        .await
    }
}

#[tauri::command]
async fn get_project_detail(
    state: State<'_, AppState>,
    platform: String,
    project_id: String,
) -> AppResult<ProjectDetail> {
    let settings = state.storage.get_settings()?;
    crate::mods::get_project_detail(
        &state.http,
        Some(&state.api_cache),
        &platform,
        &project_id,
        &settings.curseforge_api_key,
    )
    .await
}

#[tauri::command]
async fn get_featured_content_hub(state: State<'_, AppState>) -> AppResult<Vec<SearchHit>> {
    crate::mods::get_featured_content_hub(&state.http, Some(&state.api_cache)).await
}

#[tauri::command]
async fn get_minecraft_news(state: State<'_, AppState>) -> AppResult<Vec<MinecraftNewsItem>> {
    crate::mods::get_minecraft_news(&state.http, Some(&state.api_cache)).await
}

#[tauri::command]
async fn get_project_discussions(
    state: State<'_, AppState>,
    issues_url: Option<String>,
    source_url: Option<String>,
) -> AppResult<ProjectDiscussionsResponse> {
    crate::mods::fetch_github_discussions(
        &state.http,
        &state.api_cache,
        issues_url.as_deref(),
        source_url.as_deref(),
    )
    .await
}

#[tauri::command]
async fn get_installed_project_ids(
    state: State<'_, AppState>,
    instance_id: String,
) -> AppResult<Vec<String>> {
    let tracked = state.storage.list_tracked_files(&instance_id)?;
    let ids: HashSet<String> = tracked
        .into_iter()
        .filter_map(|tf| tf.project_id)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    Ok(ids.into_iter().collect())
}

#[tauri::command]
async fn get_content_versions(
    state: State<'_, AppState>,
    platform: String,
    project_id: String,
    mc_version: Option<String>,
    loader: Option<String>,
) -> AppResult<Vec<ProjectVersionInfo>> {
    if platform.eq_ignore_ascii_case("curseforge") {
        let settings = state.storage.get_settings()?;
        crate::mods::get_curseforge_files(
            &state.http,
            &settings.curseforge_api_key,
            &project_id,
            mc_version.as_deref(),
            loader.as_deref(),
        )
        .await
    } else {
        crate::mods::get_modrinth_versions(
            &state.http,
            Some(&state.api_cache),
            &project_id,
            mc_version.as_deref(),
            loader.as_deref(),
        )
        .await
    }
}

async fn install_modrinth_content_inner(
    app: &AppHandle,
    state: &AppState,
    instance_id: &str,
    version_id: &str,
    kind: &str,
    world_name: Option<&str>,
    install_deps: bool,
    tid: String,
) -> AppResult<InstallResult> {
    let cancel = state.tasks.register(&tid);
    let _ = app.emit(
        "download-progress",
        DownloadProgressEvent {
            task_id: tid.clone(),
            stage: format!("Installing Modrinth {kind}"),
            completed: 0,
            total: 1,
            current_file: version_id.to_string(),
            percent: 25.0,
        },
    );
    let res = crate::mods::install_modrinth_version(
        &state.http,
        &state.storage,
        instance_id,
        version_id,
        kind,
        world_name,
        install_deps,
        Some(cancel),
    )
    .await;
    state.tasks.finish(&tid);
    match &res {
        Ok(ok) => {
            let _ = app.emit(
                "download-progress",
                DownloadProgressEvent {
                    task_id: tid,
                    stage: "done".into(),
                    completed: ok.installed_files.len().max(1),
                    total: ok.installed_files.len().max(1),
                    current_file: ok.installed_files.first().cloned().unwrap_or_default(),
                    percent: 100.0,
                },
            );
        }
        Err(_) => emit_terminal_progress(app, &tid, &res),
    }
    res
}

#[tauri::command]
async fn install_modrinth_content(
    app: AppHandle,
    state: State<'_, AppState>,
    instance_id: String,
    version_id: String,
    kind: String,
    world_name: Option<String>,
    install_deps: bool,
    task_id: Option<String>,
) -> AppResult<InstallResult> {
    let tid = task_id.unwrap_or_else(|| format!("mr-{version_id}"));
    install_modrinth_content_inner(
        &app,
        &state,
        &instance_id,
        &version_id,
        &kind,
        world_name.as_deref(),
        install_deps,
        tid,
    )
    .await
}

#[tauri::command]
async fn install_curseforge_content(
    app: AppHandle,
    state: State<'_, AppState>,
    instance_id: String,
    mod_id: u64,
    file_id: u64,
    kind: String,
    install_deps: bool,
    task_id: Option<String>,
) -> AppResult<InstallResult> {
    let settings = state.storage.get_settings()?;
    let tid = task_id.unwrap_or_else(|| format!("cf-{mod_id}-{file_id}"));
    let cancel = state.tasks.register(&tid);
    let res = crate::mods::install_curseforge_file(
        &state.http,
        &settings.curseforge_api_key,
        &state.storage,
        &instance_id,
        mod_id,
        file_id,
        &kind,
        install_deps,
        Some(cancel),
    )
    .await;
    state.tasks.finish(&tid);
    emit_terminal_progress(&app, &tid, &res);
    res
}

async fn install_remote_modpack_inner(
    app: &AppHandle,
    state: &AppState,
    download_url: &str,
    pack_name: &str,
    icon_url: Option<String>,
    tid: String,
) -> AppResult<InstallResult> {
    let settings = state.storage.get_settings()?;
    let cancel = state.tasks.register(&tid);
    let cb = make_progress_cb(app);
    cb(DownloadProgressEvent {
        task_id: tid.clone(),
        stage: format!("Downloading {pack_name}"),
        completed: 0,
        total: 1,
        current_file: pack_name.to_string(),
        percent: 10.0,
    });
    let tmp_pack = state
        .storage
        .meta_root()
        .join(format!("dl-pack-{}.zip", new_random_id("tmp")));
    let (dl_res, fetched_icon) = tokio::join!(
        download_file_verified_cancellable(
            &state.http,
            download_url,
            &tmp_pack,
            None,
            None,
            None,
            Some(&cancel),
        ),
        async {
            if let Some(u) = icon_url.as_deref().filter(|s| !s.trim().is_empty()) {
                crate::pack_io::fetch_icon_as_data_url(&state.http, u).await
            } else {
                None
            }
        }
    );
    let res = match dl_res {
        Err(e) => Err(e),
        Ok(_) => {
            crate::pack_io::import_pack(
                &state.http,
                &state.storage,
                &tmp_pack,
                Some(pack_name),
                fetched_icon,
                settings.default_ram_mb,
                &settings.default_jvm_preset,
                settings.max_concurrent_downloads,
                &tid,
                Some(cb),
                Some(cancel),
            )
            .await
        }
    };
    state.tasks.finish(&tid);
    let _ = std::fs::remove_file(&tmp_pack);
    emit_terminal_progress(app, &tid, &res);
    res
}

#[tauri::command]
async fn install_remote_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    download_url: String,
    pack_name: String,
    icon_url: Option<String>,
    task_id: Option<String>,
) -> AppResult<InstallResult> {
    let tid = task_id.unwrap_or_else(|| format!("pack-{}", new_random_id("dl")));
    install_remote_modpack_inner(&app, &state, &download_url, &pack_name, icon_url, tid).await
}

#[tauri::command]
async fn quick_install_modrinth_project(
    app: AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    project_type: String,
    instance_id: Option<String>,
    mc_version: Option<String>,
    loader: Option<String>,
    world_name: Option<String>,
    title: String,
    icon_url: Option<String>,
    task_id: Option<String>,
) -> AppResult<InstallResult> {
    let tid = task_id.unwrap_or_else(|| format!("qinst-{}", new_random_id("mr")));
    let norm_type = project_type.trim().to_ascii_lowercase();

    if norm_type == "modpack" {
        let mut versions = crate::mods::get_modrinth_versions(
            &state.http,
            Some(&state.api_cache),
            &project_id,
            mc_version.as_deref(),
            loader.as_deref(),
        )
        .await?;
        if versions.is_empty() && (mc_version.is_some() || loader.is_some()) {
            versions = crate::mods::get_modrinth_versions(
                &state.http,
                Some(&state.api_cache),
                &project_id,
                None,
                None,
            )
            .await?;
        }
        let ver = versions
            .into_iter()
            .find(|v| v.download_url.as_ref().is_some_and(|u| !u.is_empty()))
            .ok_or_else(|| {
                LauncherError::NotFound(format!("No downloadable modpack build found for {title}"))
            })?;
        let dl_url = ver.download_url.unwrap_or_default();
        return install_remote_modpack_inner(&app, &state, &dl_url, &title, icon_url, tid).await;
    }

    let inst_id = instance_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| LauncherError::Validation("Select a target profile first".into()))?;
    let inst = state
        .storage
        .get_instance(&inst_id)?
        .ok_or_else(|| LauncherError::NotFound("Target profile not found".into()))?;

    let req_loader = loader
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("vanilla"));
    let inst_loader = if inst.loader.eq_ignore_ascii_case("vanilla") {
        None
    } else {
        Some(inst.loader.as_str())
    };
    let loader_filter = if norm_type == "mod" {
        req_loader.or(inst_loader)
    } else if norm_type == "datapack" {
        Some("datapack")
    } else {
        None
    };

    let mut versions = crate::mods::get_modrinth_versions(
        &state.http,
        Some(&state.api_cache),
        &project_id,
        Some(&inst.mc_version),
        loader_filter,
    )
    .await?;
    if versions.is_empty() && norm_type == "datapack" {
        versions = crate::mods::get_modrinth_versions(
            &state.http,
            Some(&state.api_cache),
            &project_id,
            Some(&inst.mc_version),
            None,
        )
        .await?;
        if versions.is_empty() {
            versions = crate::mods::get_modrinth_versions(
                &state.http,
                Some(&state.api_cache),
                &project_id,
                None,
                Some("datapack"),
            )
            .await?;
        }
        if versions.is_empty() {
            versions = crate::mods::get_modrinth_versions(
                &state.http,
                Some(&state.api_cache),
                &project_id,
                None,
                None,
            )
            .await?;
        }
    } else if versions.is_empty() && (norm_type == "shader" || norm_type == "resourcepack") {
        versions = crate::mods::get_modrinth_versions(
            &state.http,
            Some(&state.api_cache),
            &project_id,
            None,
            None,
        )
        .await?;
    }
    let best = versions.into_iter().next().ok_or_else(|| {
        LauncherError::NotFound(format!(
            "No compatible build of {title} found for {} ({})",
            inst.mc_version, inst.loader
        ))
    })?;

    install_modrinth_content_inner(
        &app,
        &state,
        &inst_id,
        &best.id,
        &norm_type,
        world_name.as_deref(),
        true,
        tid,
    )
    .await
}

#[tauri::command]
async fn list_instance_content(
    state: State<'_, AppState>,
    instance_id: String,
    kind: String,
    world_name: Option<String>,
) -> AppResult<Vec<ContentFileItem>> {
    crate::mods::list_instance_content_enriched(
        &state.http,
        &state.api_cache,
        &state.storage,
        &instance_id,
        &kind,
        world_name.as_deref(),
    )
    .await
}

#[tauri::command]
async fn toggle_content_file(
    state: State<'_, AppState>,
    instance_id: String,
    kind: String,
    world_name: Option<String>,
    filename: String,
) -> AppResult<String> {
    crate::mods::toggle_content_file(
        &state.storage,
        &instance_id,
        &kind,
        world_name.as_deref(),
        &filename,
    )
}

#[tauri::command]
async fn delete_content_file(
    state: State<'_, AppState>,
    instance_id: String,
    kind: String,
    world_name: Option<String>,
    filename: String,
) -> AppResult<()> {
    crate::mods::delete_content_file(
        &state.storage,
        &instance_id,
        &kind,
        world_name.as_deref(),
        &filename,
    )
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InstanceQuickCounts {
    mod_count: usize,
    world_count: usize,
}

#[tauri::command]
async fn get_instance_quick_counts(
    state: State<'_, AppState>,
    instance_id: String,
) -> AppResult<InstanceQuickCounts> {
    let st = state.storage.clone();
    let (mod_count, world_count) = tokio::task::spawn_blocking(move || {
        crate::worlds::get_instance_quick_counts(&st, &instance_id)
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))??;
    Ok(InstanceQuickCounts {
        mod_count,
        world_count,
    })
}

#[tauri::command]
async fn list_instance_worlds(
    state: State<'_, AppState>,
    instance_id: String,
    include_size: Option<bool>,
) -> AppResult<Vec<WorldInfo>> {
    let st = state.storage.clone();
    let with_size = include_size.unwrap_or(true);
    tokio::task::spawn_blocking(move || {
        crate::worlds::list_instance_worlds_with_options(&st, &instance_id, with_size)
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?
}

#[tauri::command]
async fn delete_instance_world(
    state: State<'_, AppState>,
    instance_id: String,
    folder_name: String,
) -> AppResult<()> {
    let st = state.storage.clone();
    tokio::task::spawn_blocking(move || {
        crate::worlds::delete_instance_world(&st, &instance_id, &folder_name)
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?
}

#[tauri::command]
async fn backup_instance_world(
    state: State<'_, AppState>,
    instance_id: String,
    folder_name: String,
) -> AppResult<String> {
    let st = state.storage.clone();
    tokio::task::spawn_blocking(move || {
        crate::worlds::backup_instance_world(&st, &instance_id, &folder_name)
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?
}

#[tauri::command]
async fn open_world_folder(
    state: State<'_, AppState>,
    instance_id: String,
    folder_name: String,
) -> AppResult<()> {
    let st = state.storage.clone();
    tokio::task::spawn_blocking(move || {
        crate::worlds::open_world_folder(&st, &instance_id, &folder_name)
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?
}

#[tauri::command]
async fn list_instance_screenshots(
    state: State<'_, AppState>,
    instance_id: String,
) -> AppResult<Vec<ScreenshotEntry>> {
    let inst = state
        .storage
        .get_instance(&instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let shots = Path::new(&inst.dir_path).join("screenshots");
    std::fs::create_dir_all(&shots)?;
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&shots)? {
        let entry = entry?;
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().to_string();
        if !fname.to_ascii_lowercase().ends_with(".png") {
            continue;
        }
        let meta = entry.metadata()?;
        let modified_at = meta
            .modified()
            .ok()
            .map(|t| chrono::DateTime::<Utc>::from(t).to_rfc3339());
        if let Ok(data_url) = crate::skins::read_file_as_png_data_url(&p) {
            out.push(ScreenshotEntry {
                filename: fname,
                size_bytes: meta.len(),
                modified_at,
                data_url,
            });
        }
    }
    out.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
    Ok(out)
}

#[tauri::command]
async fn delete_instance_screenshot(
    state: State<'_, AppState>,
    instance_id: String,
    filename: String,
) -> AppResult<()> {
    let inst = state
        .storage
        .get_instance(&instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let shots = Path::new(&inst.dir_path).join("screenshots");
    let target = safe_join_rel(&shots, &filename)?;
    if target.is_file() {
        std::fs::remove_file(target)?;
    }
    Ok(())
}

#[tauri::command]
async fn inspect_pack_file(path: String) -> AppResult<ImportPreview> {
    crate::pack_io::inspect_pack(Path::new(&path))
}

#[tauri::command]
async fn import_pack_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    custom_name: Option<String>,
    task_id: Option<String>,
) -> AppResult<InstallResult> {
    let settings = state.storage.get_settings()?;
    let tid = task_id.unwrap_or_else(|| "import-pack".into());
    let cancel = state.tasks.register(&tid);
    let cb = make_progress_cb(&app);
    let res = crate::pack_io::import_pack(
        &state.http,
        &state.storage,
        Path::new(&path),
        custom_name.as_deref(),
        None,
        settings.default_ram_mb,
        &settings.default_jvm_preset,
        settings.max_concurrent_downloads,
        &tid,
        Some(cb),
        Some(cancel),
    )
    .await;
    state.tasks.finish(&tid);
    emit_terminal_progress(&app, &tid, &res);
    res
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SklauncherScanResult {
    pub directory: String,
    pub instances: Vec<SklauncherInstancePreview>,
}

#[tauri::command]
async fn scan_sklauncher_instances(directory: Option<String>) -> AppResult<SklauncherScanResult> {
    let custom = directory
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    tokio::task::spawn_blocking(move || {
        let (dir_str, instances) = crate::pack_io::scan_sklauncher_instances(custom.as_deref())?;
        Ok(SklauncherScanResult {
            directory: dir_str,
            instances,
        })
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?
}

#[tauri::command]
async fn pick_sklauncher_folder(app: AppHandle) -> AppResult<Option<String>> {
    let res = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .blocking_pick_folder()
            .and_then(|fp| fp.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;
    Ok(res)
}

#[tauri::command]
async fn import_sklauncher_instance(
    app: AppHandle,
    state: State<'_, AppState>,
    directory: Option<String>,
    instance_id: String,
    custom_name: Option<String>,
    task_id: Option<String>,
) -> AppResult<InstallResult> {
    let settings = state.storage.get_settings()?;
    let tid = task_id.unwrap_or_else(|| format!("import-sk-{instance_id}"));
    let cancel = state.tasks.register(&tid);
    let cb = make_progress_cb(&app);
    let st = state.storage.clone();
    let custom = directory
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let res = tokio::task::spawn_blocking({
        let tid = tid.clone();
        move || {
            crate::pack_io::import_sklauncher_instance(
                &st,
                custom.as_deref(),
                &instance_id,
                custom_name.as_deref(),
                settings.default_ram_mb,
                &settings.default_jvm_preset,
                &tid,
                Some(cb),
                Some(cancel),
            )
        }
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;
    state.tasks.finish(&tid);
    emit_terminal_progress(&app, &tid, &res);
    res
}

#[tauri::command]
async fn export_pack_file(
    state: State<'_, AppState>,
    instance_id: String,
    format: String,
    dest_path: String,
) -> AppResult<String> {
    crate::pack_io::export_pack(
        &state.http,
        &state.storage,
        &instance_id,
        &format,
        Path::new(&dest_path),
    )
    .await
}

fn spawn_memory_trim_deferred(delay_ms: u64) {
    std::thread::spawn(move || {
        if delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
        let _ = crate::system::trim_process_tree_memory();
    });
}

fn release_idle_webviews_and_trim(app: &AppHandle, state: &AppState) {
    if let Some(bw) = app.get_webview(BROWSER_CONTENT_LABEL) {
        let _ = bw.close();
    }
    let spotify_playing = state
        .spotify_state
        .lock()
        .map(|g| g.playing)
        .unwrap_or(false);
    if !spotify_playing && app.get_webview(SPOTIFY_WEBVIEW_LABEL).is_some() {
        shutdown_spotify_webview(app, &state.spotify_state);
    }
    spawn_memory_trim_deferred(0);
    spawn_memory_trim_deferred(1500);
}

fn is_main_window_awake(app: &AppHandle) -> bool {
    app.get_window("main")
        .map(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
        .unwrap_or(false)
}

fn make_launch_callbacks(
    app: &AppHandle,
    state: &AppState,
) -> (ProgressCallback, LogCallback, StatusCallback, QuickPlayCallback) {
    let cb = make_progress_cb(app);
    let app_log = app.clone();
    let pending_logs: Arc<std::sync::Mutex<Vec<GameLogEvent>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    let flush_scheduled = Arc::new(AtomicBool::new(false));
    let log_cb: LogCallback = Arc::new(move |ev: GameLogEvent| {
        // Logs are always persisted in ProcessManager's ring buffer; skip WebView IPC while hidden/minimized.
        if !is_main_window_awake(&app_log) {
            return;
        }
        let immediate = {
            let mut guard = pending_logs.lock().expect("log batch lock");
            guard.push(ev);
            if guard.len() >= 64 {
                Some(std::mem::take(&mut *guard))
            } else {
                None
            }
        };
        if let Some(batch) = immediate {
            let _ = app_log.emit("game-log-batch", batch);
        } else if !flush_scheduled.swap(true, Ordering::AcqRel) {
            let app_flush = app_log.clone();
            let pending_flush = pending_logs.clone();
            let flag_flush = flush_scheduled.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                flag_flush.store(false, Ordering::Release);
                let batch = {
                    let mut guard = pending_flush.lock().expect("log batch lock");
                    std::mem::take(&mut *guard)
                };
                if !batch.is_empty() && is_main_window_awake(&app_flush) {
                    let _ = app_flush.emit("game-log-batch", batch);
                }
            });
        }
    });
    let app_st = app.clone();
    let minimize_on_launch = state
        .storage
        .get_settings()
        .map(|s| s.minimize_on_launch)
        .unwrap_or(false);
    let status_cb: StatusCallback = Arc::new(move |ev: InstanceStatusEvent| {
        if ev.status == "running" {
            if minimize_on_launch {
                if let Some(w) = app_st.get_window("main") {
                    let _ = w.minimize();
                }
            }
            spawn_memory_trim_deferred(400);
        }
        let _ = app_st.emit("instance-status", ev);
    });
    let app_qp = app.clone();
    let quickplay_cb: QuickPlayCallback = Arc::new(move |ev: QuickPlayUpdatedEvent| {
        let _ = app_qp.emit("instance-quickplay-updated", ev);
    });
    (cb, log_cb, status_cb, quickplay_cb)
}

#[tauri::command]
fn trim_launcher_memory() {
    spawn_memory_trim_deferred(200);
}

#[tauri::command]
async fn launch_instance(
    app: AppHandle,
    state: State<'_, AppState>,
    instance_id: String,
    task_id: Option<String>,
) -> AppResult<()> {
    release_idle_webviews_and_trim(&app, &state);
    let tid = task_id.unwrap_or_else(|| format!("launch-{instance_id}"));
    let (cb, log_cb, status_cb, quickplay_cb) = make_launch_callbacks(&app, &state);

    launch_instance_with_options(
        &state.http,
        state.storage.clone(),
        state.procs.clone(),
        state.tasks.clone(),
        instance_id,
        tid,
        None,
        LaunchTarget::Normal,
        Some(state.discord_rpc.clone()),
        Some(cb),
        log_cb,
        status_cb,
        Some(quickplay_cb),
    )
    .await
}

#[tauri::command]
async fn launch_quick_play(
    app: AppHandle,
    state: State<'_, AppState>,
    instance_id: String,
    account_id: Option<String>,
    task_id: Option<String>,
) -> AppResult<()> {
    let inst = state
        .storage
        .get_instance(&instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let server = inst
        .quick_play_server
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .ok_or_else(|| {
            LauncherError::Validation(
                "No Quick Play server set for this instance yet. Join a server once or configure one in Instance Settings.".into(),
            )
        })?;

    release_idle_webviews_and_trim(&app, &state);
    let tid = task_id.unwrap_or_else(|| format!("quickplay-{instance_id}"));
    let (cb, log_cb, status_cb, quickplay_cb) = make_launch_callbacks(&app, &state);

    launch_instance_with_options(
        &state.http,
        state.storage.clone(),
        state.procs.clone(),
        state.tasks.clone(),
        instance_id,
        tid,
        account_id,
        LaunchTarget::QuickPlayMultiplayer(server),
        Some(state.discord_rpc.clone()),
        Some(cb),
        log_cb,
        status_cb,
        Some(quickplay_cb),
    )
    .await
}

#[tauri::command]
async fn launch_instance_world(
    app: AppHandle,
    state: State<'_, AppState>,
    instance_id: String,
    folder_name: String,
    account_id: Option<String>,
    task_id: Option<String>,
) -> AppResult<()> {
    let inst = state
        .storage
        .get_instance(&instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let saves = Path::new(&inst.dir_path).join("saves");
    let world_dir = safe_join_rel(&saves, folder_name.trim())?;
    if !world_dir.is_dir() {
        return Err(LauncherError::NotFound(format!(
            "World folder not found: {}",
            folder_name.trim()
        )));
    }

    release_idle_webviews_and_trim(&app, &state);
    let tid = task_id.unwrap_or_else(|| format!("world-{instance_id}"));
    let (cb, log_cb, status_cb, quickplay_cb) = make_launch_callbacks(&app, &state);

    launch_instance_with_options(
        &state.http,
        state.storage.clone(),
        state.procs.clone(),
        state.tasks.clone(),
        instance_id,
        tid,
        account_id,
        LaunchTarget::QuickPlaySingleplayer(folder_name.trim().to_string()),
        Some(state.discord_rpc.clone()),
        Some(cb),
        log_cb,
        status_cb,
        Some(quickplay_cb),
    )
    .await
}

#[tauri::command]
async fn stop_instance(state: State<'_, AppState>, instance_id: String) -> AppResult<()> {
    state.procs.stop_instance(&instance_id)
}

#[tauri::command]
async fn get_instance_logs(
    state: State<'_, AppState>,
    instance_id: String,
) -> AppResult<Vec<GameLogEvent>> {
    Ok(state.procs.get_logs(&instance_id))
}

#[tauri::command]
async fn fetch_conquest_hub(state: State<'_, AppState>) -> AppResult<ConquestHubInfo> {
    Ok(crate::conquest_hub::fetch_conquest_hub(&state.http).await)
}

#[tauri::command]
async fn get_playtime_summary(state: State<'_, AppState>) -> AppResult<PlaytimeSummary> {
    state.storage.get_playtime_summary()
}

#[tauri::command]
async fn get_storage_stats(state: State<'_, AppState>) -> AppResult<StorageStats> {
    let st = state.storage.clone();
    tokio::task::spawn_blocking(move || st.get_storage_stats())
        .await
        .map_err(|e| LauncherError::Other(e.to_string()))
}

#[tauri::command]
async fn get_instance_storage_breakdown(
    state: State<'_, AppState>,
    instance_id: String,
) -> AppResult<InstanceStorageBreakdown> {
    let inst = state
        .storage
        .get_instance(&instance_id)?
        .ok_or_else(|| LauncherError::NotFound(format!("Instance not found: {instance_id}")))?;
    let root = PathBuf::from(&inst.dir_path);
    let id = inst.id.clone();
    tokio::task::spawn_blocking(move || crate::storage::build_instance_storage_breakdown(&id, &root))
        .await
        .map_err(|e| LauncherError::Other(e.to_string()))
}

#[tauri::command]
async fn get_all_instances_sizes(state: State<'_, AppState>) -> AppResult<Vec<InstanceSizeEntry>> {
    let st = state.storage.clone();
    tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        for inst in st.list_instances().unwrap_or_default() {
            let p = PathBuf::from(&inst.dir_path);
            let sz = if p.is_dir() { dir_size(&p) } else { 0 };
            out.push(InstanceSizeEntry {
                id: inst.id,
                name: inst.name,
                size_bytes: sz,
            });
        }
        out.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
        out
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))
}

#[tauri::command]
async fn list_storage_drives(state: State<'_, AppState>) -> AppResult<Vec<DriveInfo>> {
    let st = state.storage.clone();
    tokio::task::spawn_blocking(move || st.list_storage_drives())
        .await
        .map_err(|e| LauncherError::Other(e.to_string()))?
}

#[tauri::command]
async fn set_storage_location(
    state: State<'_, AppState>,
    new_root: String,
    migrate_existing: bool,
) -> AppResult<StorageLocationResult> {
    let st = state.storage.clone();
    let res = tokio::task::spawn_blocking(move || st.set_storage_location(&new_root, migrate_existing))
        .await
        .map_err(|e| LauncherError::Other(e.to_string()))??;
    state.procs.clear_prep_cache();
    Ok(res)
}

#[tauri::command]
async fn pick_storage_folder(app: AppHandle) -> AppResult<Option<String>> {
    let res = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .blocking_pick_folder()
            .and_then(|fp| fp.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;
    Ok(res)
}

#[tauri::command]
async fn list_friends(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<FriendsListResponse> {
    crate::social::list_friends_full(&state.http, &state.storage, &account_id).await
}

#[tauri::command]
async fn add_friend(
    state: State<'_, AppState>,
    account_id: String,
    username: String,
    note: Option<String>,
) -> AppResult<FriendEntry> {
    crate::social::add_friend(&state.http, &state.storage, &account_id, &username, note.as_deref())
        .await
}

#[tauri::command]
async fn respond_friend_request(
    state: State<'_, AppState>,
    account_id: String,
    request_id: String,
    accept: bool,
) -> AppResult<()> {
    crate::social::respond_friend_request(
        &state.http,
        &state.storage,
        &account_id,
        &request_id,
        accept,
    )
    .await
}

#[tauri::command]
async fn update_friend_presence(
    state: State<'_, AppState>,
    account_id: String,
    online: bool,
    playing_instance: Option<String>,
    server_address: Option<String>,
    status_text: Option<String>,
) -> AppResult<bool> {
    crate::social::upsert_presence(
        &state.http,
        &state.storage,
        &account_id,
        online,
        playing_instance.as_deref(),
        server_address.as_deref(),
        status_text.as_deref(),
    )
    .await
}

#[tauri::command]
async fn remove_friend(
    state: State<'_, AppState>,
    account_id: String,
    friend_id: String,
) -> AppResult<()> {
    crate::social::remove_friend_full(&state.http, &state.storage, &account_id, &friend_id).await
}

#[tauri::command]
async fn sync_xbox_friends(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<FriendsListResponse> {
    crate::social::sync_xbox_friends(&state.http, &state.storage, &account_id).await
}

#[tauri::command]
async fn clear_launcher_cache(state: State<'_, AppState>) -> AppResult<u64> {
    state.api_cache.clear();
    state.storage.cache_clear();
    let st = state.storage.clone();
    tokio::task::spawn_blocking(move || st.clear_cache())
        .await
        .map_err(|e| LauncherError::Other(e.to_string()))?
}

#[tauri::command]
async fn get_horizon_status(
    state: State<'_, AppState>,
    force_refresh: Option<bool>,
) -> AppResult<HorizonStatus> {
    crate::horizon::get_horizon_status(
        &state.http,
        &state.storage,
        force_refresh.unwrap_or(false),
    )
    .await
}

#[tauri::command]
async fn install_horizon_runtime(
    app: AppHandle,
    state: State<'_, AppState>,
    tag: Option<String>,
) -> AppResult<HorizonStatus> {
    let task_id = new_random_id("horizon");
    let cancel = state.tasks.register(&task_id);
    let app_cb = app.clone();
    let progress: ProgressCallback = Arc::new(move |ev| {
        let _ = app_cb.emit("download-progress", ev);
    });
    let res = crate::horizon::install_horizon_runtime(
        &state.http,
        &state.storage,
        tag.as_deref(),
        &task_id,
        Some(progress),
        Some(cancel),
    )
    .await;
    state.tasks.finish(&task_id);
    res
}

#[tauri::command]
async fn prepare_horizon_resources(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<HorizonStatus> {
    let task_id = new_random_id("horizon-prep");
    let cancel = state.tasks.register(&task_id);
    let app_cb = app.clone();
    let progress: ProgressCallback = Arc::new(move |ev| {
        let _ = app_cb.emit("download-progress", ev);
    });
    let res = crate::horizon::prepare_horizon_resources_standalone(
        &state.http,
        &state.storage,
        &task_id,
        Some(progress),
        Some(cancel),
    )
    .await;
    state.tasks.finish(&task_id);
    res
}

#[tauri::command]
async fn pick_official_minecraft_dir(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<HorizonStatus> {
    let picked = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .blocking_pick_folder()
            .and_then(|fp| fp.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;

    if let Some(dir) = picked {
        let mut settings = state.storage.get_settings()?;
        settings.official_minecraft_dir = dir;
        state.storage.save_settings(&settings)?;
    }
    crate::horizon::get_horizon_status(&state.http, &state.storage, false).await
}

#[tauri::command]
async fn get_realtime_weather(
    state: State<'_, AppState>,
    city_query: Option<String>,
) -> AppResult<RealtimeWeatherResponse> {
    crate::conquest_hub::fetch_realtime_weather(&state.http, &state.storage, city_query.as_deref())
        .await
}

#[tauri::command]
async fn check_launcher_update(state: State<'_, AppState>) -> AppResult<LauncherUpdateInfo> {
    let key = state
        .storage
        .get_settings()
        .map(|s| s.telemetry_license_key)
        .unwrap_or_default();
    crate::conquest_hub::check_launcher_update(
        &state.http,
        if key.trim().is_empty() {
            None
        } else {
            Some(key.as_str())
        },
    )
    .await
}

#[tauri::command]
async fn download_and_install_update(
    app: AppHandle,
    state: State<'_, AppState>,
    download_url: String,
    filename: Option<String>,
    sha256: Option<String>,
) -> AppResult<UpdateInstallResult> {
    let task_id = new_random_id("upd");
    let cancel = state.tasks.register(&task_id);
    let app_cb = app.clone();
    let progress: ProgressCallback = Arc::new(move |ev| {
        let _ = app_cb.emit("download-progress", ev);
    });
    let res = crate::conquest_hub::download_and_launch_update(
        &state.http,
        &state.storage,
        &download_url,
        filename.as_deref(),
        sha256.as_deref(),
        &task_id,
        Some(progress),
        Some(cancel),
    )
    .await;
    state.tasks.finish(&task_id);
    let outcome = res?;
    let path_str = outcome.path.to_string_lossy().to_string();
    let should_exit = outcome.should_exit;
    if should_exit {
        state.discord_rpc.clear();
        if let Some(bw) = app.get_webview(BROWSER_CONTENT_LABEL) {
            let _ = bw.close();
        }
        shutdown_spotify_webview(&app, &state.spotify_state);
        if let Some(win) = app.get_window("main") {
            let _ = win.hide();
        }
        let app_exit = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(140)).await;
            app_exit.exit(0);
        });
        // Hard-exit watchdog guarantees the old launcher always terminates even if tray/webview stalls.
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(750));
            std::process::exit(0);
        });
    }
    Ok(UpdateInstallResult {
        path: path_str,
        should_exit,
    })
}

#[tauri::command]
async fn install_curseforge_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    mod_id: u64,
    file_id: Option<u64>,
    mc_version: Option<String>,
    loader: Option<String>,
    custom_name: Option<String>,
    icon_url: Option<String>,
    task_id: Option<String>,
) -> AppResult<InstallResult> {
    let tid = task_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| new_random_id("cfpack"));
    let cancel = state.tasks.register(&tid);
    let app_cb = app.clone();
    let progress: ProgressCallback = Arc::new(move |ev| {
        let _ = app_cb.emit("download-progress", ev);
    });
    let settings = state.storage.get_settings()?;
    let res = crate::mods::install_modpack_from_curseforge(
        &state.http,
        &settings.curseforge_api_key,
        &state.storage,
        mod_id,
        file_id,
        mc_version.as_deref(),
        loader.as_deref(),
        custom_name.as_deref(),
        icon_url,
        settings.default_ram_mb,
        &settings.default_jvm_preset,
        settings.max_concurrent_downloads.clamp(4, 24),
        &tid,
        Some(progress),
        Some(cancel),
    )
    .await;
    state.tasks.finish(&tid);
    res
}

#[tauri::command]
async fn pick_world_archive(app: AppHandle) -> AppResult<Option<String>> {
    let picked = app
        .dialog()
        .file()
        .add_filter("Minecraft World Archive", &["zip"])
        .blocking_pick_file();
    Ok(picked
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
async fn install_world_from_local_zip(
    state: State<'_, AppState>,
    instance_id: String,
    zip_path: String,
    custom_name: Option<String>,
) -> AppResult<WorldInstallResult> {
    let inst = state
        .storage
        .get_instance(&instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let saves_dir = PathBuf::from(&inst.dir_path).join("saves");
    let zp = PathBuf::from(zip_path.trim());
    if !zp.is_file() {
        return Err(LauncherError::NotFound("World archive file not found".into()));
    }
    tokio::task::spawn_blocking(move || {
        crate::worlds::install_world_from_zip(&saves_dir, &zp, custom_name.as_deref())
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?
}

#[tauri::command]
async fn install_world_from_project(
    app: AppHandle,
    state: State<'_, AppState>,
    instance_id: String,
    platform: String,
    project_id: String,
    version_id: Option<String>,
    world_name: Option<String>,
) -> AppResult<WorldInstallResult> {
    let task_id = new_random_id("world");
    let cancel = state.tasks.register(&task_id);
    let app_cb = app.clone();
    let progress: ProgressCallback = Arc::new(move |ev| {
        let _ = app_cb.emit("download-progress", ev);
    });

    let cf_key = state
        .storage
        .get_settings()
        .map(|s| s.curseforge_api_key)
        .unwrap_or_default();

    let res = async {
        if platform.eq_ignore_ascii_case("curseforge") {
            let pid = project_id
                .trim()
                .parse::<u64>()
                .map_err(|_| LauncherError::Validation("Invalid CurseForge world ID".into()))?;
            let fid = if let Some(v) = version_id.as_deref().filter(|s| !s.trim().is_empty()) {
                v.split_once(':')
                    .map(|(_, r)| r)
                    .unwrap_or(v)
                    .parse::<u64>()
                    .map_err(|_| LauncherError::Validation("Invalid CurseForge file ID".into()))?
            } else {
                let files = crate::mods::get_curseforge_files(
                    &state.http,
                    &cf_key,
                    &pid.to_string(),
                    None,
                    None,
                )
                .await?;
                let first = files.first().ok_or_else(|| {
                    LauncherError::NotFound("No downloadable world file found".into())
                })?;
                first
                    .id
                    .split_once(':')
                    .and_then(|(_, r)| r.parse::<u64>().ok())
                    .ok_or_else(|| LauncherError::Other("Invalid CurseForge file ID".into()))?
            };
            let (m_obj, f_obj) =
                crate::mods::fetch_curseforge_mod_and_file(&state.http, &cf_key, pid, fid).await?;
            let urls = crate::mods::cf_candidate_download_urls(&f_obj);
            let sha1 = f_obj.hashes.iter().find(|h| h.algo == 1).map(|h| h.value.clone());
            let name = world_name
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&m_obj.name);
            crate::worlds::download_and_install_world(
                &state.http,
                &state.storage,
                &instance_id,
                &urls,
                Some(name),
                sha1.as_deref(),
                &task_id,
                Some(progress),
                Some(cancel),
            )
            .await
        } else {
            let versions = crate::mods::get_modrinth_versions(
                &state.http,
                Some(&state.api_cache),
                project_id.trim(),
                None,
                None,
            )
            .await?;
            let chosen = if let Some(vid) = version_id.as_deref().filter(|s| !s.trim().is_empty()) {
                versions.into_iter().find(|v| v.id == vid)
            } else {
                versions.into_iter().next()
            }
            .ok_or_else(|| LauncherError::NotFound("No downloadable world file found".into()))?;
            let url = chosen.download_url.ok_or_else(|| {
                LauncherError::NotFound("World version has no download URL".into())
            })?;
            crate::worlds::download_and_install_world(
                &state.http,
                &state.storage,
                &instance_id,
                &[url],
                world_name.as_deref().or(Some(&chosen.name)),
                None,
                &task_id,
                Some(progress),
                Some(cancel),
            )
            .await
        }
    }
    .await;

    state.tasks.finish(&task_id);
    res
}

#[tauri::command]
async fn delete_storage_items(
    state: State<'_, AppState>,
    targets: Vec<StorageDeleteTarget>,
) -> AppResult<u64> {
    for t in &targets {
        if t.kind == "assets" || t.kind == "libraries" {
            return Err(LauncherError::Validation(
                "Assets and Shared Libraries are required and cannot be uninstalled".into(),
            ));
        }
    }
    let st = state.storage.clone();
    let procs = state.procs.clone();
    let api_cache = state.api_cache.clone();
    tokio::task::spawn_blocking(move || -> AppResult<u64> {
        let mut freed = 0u64;
        for target in targets {
            match target.kind.as_str() {
                "instance" => {
                    let _ = procs.stop_instance(&target.id);
                    if let Some(inst) = st.get_instance(&target.id)? {
                        let dir = Path::new(&inst.dir_path);
                        let sz = if dir.is_dir() { dir_size(dir) } else { 0 };
                        st.delete_instance_row(&target.id)?;
                        if dir.starts_with(st.instances_root()) && dir.is_dir() {
                            let _ = std::fs::remove_dir_all(dir);
                        }
                        freed += sz;
                    }
                }
                "runtimes" => {
                    let h_sz = dir_size(&st.runtimes_root().join("horizon"));
                    freed += dir_size(&st.runtimes_root()).saturating_sub(h_sz);
                    st.clear_managed_runtimes()?;
                }
                "horizon" => {
                    freed += st.clear_horizon_runtime()?;
                }
                "skins" => {
                    freed += dir_size(&st.skins_root());
                    st.clear_all_skins()?;
                }
                "cache" => {
                    api_cache.clear();
                    freed += st.clear_cache()?;
                }
                _ => {}
            }
        }
        Ok(freed)
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?
}

#[tauri::command]
async fn pick_custom_icon_file(app: AppHandle, state: State<'_, AppState>) -> AppResult<Option<String>> {
    let picked = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter("Image (.png, .jpg, .webp)", &["png", "jpg", "jpeg", "webp"])
            .blocking_pick_file()
            .and_then(|fp| fp.into_path().ok())
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;

    let Some(path) = picked else {
        return Ok(None);
    };
    let bytes = std::fs::read(&path)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(LauncherError::Validation(
            "Custom icon file must be under 2 MB".into(),
        ));
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "png".to_string());
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        _ => "image/png",
    };
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let _ = &state;
    Ok(Some(format!("data:{mime};base64,{b64}")))
}

fn bg_mime_for_ext(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "avif" => Some("image/avif"),
        "bmp" => Some("image/bmp"),
        _ => None,
    }
}

fn read_custom_bg_payload(storage: &Storage, file_name: &str) -> AppResult<Option<CustomBgPayload>> {
    let clean = std::path::Path::new(file_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if clean.is_empty() {
        return Ok(None);
    }
    let path = storage.base_dir().join("backgrounds").join(clean);
    if !path.is_file() {
        return Ok(None);
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let Some(mime) = bg_mime_for_ext(&ext) else {
        return Ok(None);
    };
    let bytes = std::fs::read(&path)?;
    if bytes.is_empty() || bytes.len() > 25 * 1024 * 1024 {
        return Ok(None);
    }
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(Some(CustomBgPayload {
        file_name: clean.to_string(),
        mime: mime.to_string(),
        data_url: format!("data:{mime};base64,{b64}"),
        is_gif: ext == "gif",
        size_bytes: bytes.len() as u64,
    }))
}

#[tauri::command]
async fn pick_custom_background(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<Option<CustomBgPayload>> {
    let picked = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter(
                "Wallpaper or GIF",
                &["png", "jpg", "jpeg", "webp", "gif", "avif", "bmp"],
            )
            .blocking_pick_file()
            .and_then(|fp| fp.into_path().ok())
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;

    let Some(path) = picked else {
        return Ok(None);
    };
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if bg_mime_for_ext(&ext).is_none() {
        return Err(LauncherError::Validation(
            "Unsupported image format. Choose PNG, JPG, WebP, GIF, AVIF or BMP.".into(),
        ));
    }
    let meta = std::fs::metadata(&path)?;
    if meta.len() == 0 || meta.len() > 25 * 1024 * 1024 {
        return Err(LauncherError::Validation(
            "Background file must be under 25 MB.".into(),
        ));
    }
    let bg_dir = state.storage.base_dir().join("backgrounds");
    std::fs::create_dir_all(&bg_dir)?;
    if let Ok(entries) = std::fs::read_dir(&bg_dir) {
        for ent in entries.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with("active_bg.") {
                let _ = std::fs::remove_file(ent.path());
            }
        }
    }
    let target_name = format!("active_bg.{ext}");
    let dest = bg_dir.join(&target_name);
    std::fs::copy(&path, &dest)?;

    let mut cfg = state.storage.get_settings()?;
    cfg.custom_bg_file = target_name.clone();
    let _ = state.storage.save_settings(&cfg)?;
    read_custom_bg_payload(&state.storage, &target_name)
}

#[tauri::command]
async fn get_custom_background(state: State<'_, AppState>) -> AppResult<Option<CustomBgPayload>> {
    let cfg = state.storage.get_settings()?;
    let file = cfg.custom_bg_file.trim();
    if file.is_empty() || file.starts_with("preset:") {
        return Ok(None);
    }
    read_custom_bg_payload(&state.storage, file)
}

#[tauri::command]
async fn clear_custom_background(state: State<'_, AppState>) -> AppResult<()> {
    let bg_dir = state.storage.base_dir().join("backgrounds");
    if let Ok(entries) = std::fs::read_dir(&bg_dir) {
        for ent in entries.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with("active_bg.") {
                let _ = std::fs::remove_file(ent.path());
            }
        }
    }
    let mut cfg = state.storage.get_settings()?;
    cfg.custom_bg_file.clear();
    let _ = state.storage.save_settings(&cfg)?;
    Ok(())
}

#[tauri::command]
async fn list_skins(state: State<'_, AppState>) -> AppResult<Vec<SkinEntry>> {
    let _ = crate::skins::auto_sync_minecraft_launcher_skins_if_changed(&state.storage);
    state.storage.list_skins()
}

#[tauri::command]
async fn pick_and_import_skin(
    app: AppHandle,
    state: State<'_, AppState>,
    variant: Option<String>,
) -> AppResult<Option<SkinEntry>> {
    let picked = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter("Minecraft Skin PNG (.png)", &["png"])
            .blocking_pick_file()
            .and_then(|fp| fp.into_path().ok())
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;

    let Some(path) = picked else {
        return Ok(None);
    };
    let entry = crate::skins::import_skin_from_path(
        &state.storage,
        &path,
        None,
        variant.as_deref().unwrap_or("classic"),
    )?;
    Ok(Some(entry))
}

#[tauri::command]
async fn lookup_skin_by_username(
    state: State<'_, AppState>,
    username: String,
) -> AppResult<SkinEntry> {
    crate::skins::lookup_and_import_skin_by_username(&state.http, &state.storage, &username).await
}

#[tauri::command]
async fn import_skin_from_data_url(
    state: State<'_, AppState>,
    data_url: String,
    name: String,
    variant: String,
) -> AppResult<SkinEntry> {
    crate::skins::import_skin_from_data_url(&state.storage, &data_url, &name, &variant)
}

#[tauri::command]
async fn delete_skin(state: State<'_, AppState>, id: String) -> AppResult<()> {
    state.storage.delete_skin(&id)
}

#[tauri::command]
async fn read_skin_data_url(state: State<'_, AppState>, id: String) -> AppResult<String> {
    let sk = state
        .storage
        .get_skin(&id)?
        .ok_or_else(|| LauncherError::NotFound("Skin not found".into()))?;
    crate::skins::read_file_as_png_data_url(Path::new(&sk.file_path))
}

#[tauri::command]
async fn get_account_skin_data_url(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<Option<String>> {
    crate::skins::get_account_skin_data_url(&state.http, &state.storage, &account_id).await
}

#[tauri::command]
async fn get_msa_skin_profile(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<AccountSkinProfile> {
    let _ = crate::skins::auto_sync_minecraft_launcher_skins_if_changed(&state.storage);
    crate::skins::get_msa_skin_profile(&state.http, &state.storage, &account_id).await
}

#[tauri::command]
async fn apply_skin_to_account(
    state: State<'_, AppState>,
    account_id: String,
    skin_id: String,
    variant: String,
) -> AppResult<AccountPublic> {
    crate::skins::apply_skin_to_account(&state.http, &state.storage, &account_id, &skin_id, &variant)
        .await
}

#[tauri::command]
async fn set_msa_cape(
    state: State<'_, AppState>,
    account_id: String,
    cape_id: Option<String>,
) -> AppResult<AccountSkinProfile> {
    crate::skins::set_msa_cape(&state.http, &state.storage, &account_id, cape_id).await
}

#[tauri::command]
async fn get_minecraft_lobby_textures(
    state: State<'_, AppState>,
) -> AppResult<std::collections::HashMap<String, String>> {
    let storage = state.storage.clone();
    tokio::task::spawn_blocking(move || crate::skins::get_minecraft_lobby_textures(&storage))
        .await
        .map_err(|e| LauncherError::Other(e.to_string()))
}

#[tauri::command]
async fn sync_minecraft_launcher_skins(
    state: State<'_, AppState>,
    auto_once: Option<bool>,
) -> AppResult<Vec<SkinEntry>> {
    if auto_once == Some(true) {
        crate::skins::auto_sync_mc_launcher_skins_once(&state.storage)?;
    } else {
        crate::skins::sync_minecraft_launcher_skins(&state.storage)?;
    }
    state.storage.list_skins()
}

#[tauri::command]
async fn pick_modpack_archive(app: AppHandle) -> AppResult<Option<String>> {
    let res = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter("Modpack Archives (.mrpack, .zip)", &["mrpack", "zip"])
            .blocking_pick_file()
            .and_then(|fp| fp.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;
    Ok(res)
}

#[tauri::command]
async fn pick_export_destination(
    app: AppHandle,
    default_name: String,
    ext: String,
) -> AppResult<Option<String>> {
    let res = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_file_name(&default_name)
            .add_filter("Modpack Archive", &[ext.as_str()])
            .blocking_save_file()
            .and_then(|fp| fp.into_path().ok())
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;
    Ok(res)
}

#[tauri::command]
async fn add_local_content_files(
    app: AppHandle,
    state: State<'_, AppState>,
    instance_id: String,
    kind: String,
    world_name: Option<String>,
) -> AppResult<Vec<String>> {
    let sub = crate::mods::content_kind_dir(&kind);
    let picked = tokio::task::spawn_blocking(move || {
        let mut dlg = app.dialog().file();
        if sub == "mods" {
            dlg = dlg.add_filter("Mod JAR (.jar)", &["jar"]);
        } else {
            dlg = dlg.add_filter("Minecraft Pack (.zip)", &["zip"]);
        }
        dlg.blocking_pick_files()
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))?;

    let mut paths = Vec::new();
    if let Some(files) = picked {
        for fp in files {
            if let Ok(src) = fp.into_path() {
                paths.push(src.to_string_lossy().to_string());
            }
        }
    }
    if paths.is_empty() {
        return Ok(vec![]);
    }
    crate::mods::import_dropped_content_files(
        &state.storage,
        &instance_id,
        &kind,
        world_name.as_deref(),
        &paths,
    )
}

#[tauri::command]
async fn import_dropped_content_files(
    state: State<'_, AppState>,
    instance_id: String,
    kind: String,
    world_name: Option<String>,
    paths: Vec<String>,
) -> AppResult<Vec<String>> {
    crate::mods::import_dropped_content_files(
        &state.storage,
        &instance_id,
        &kind,
        world_name.as_deref(),
        &paths,
    )
}

#[tauri::command]
async fn open_folder_in_os(app: AppHandle, path: String) -> AppResult<()> {
    let target = Path::new(&path);
    if !target.exists() {
        return Err(LauncherError::NotFound(format!("Directory not found: {path}")));
    }
    app.opener()
        .open_path(&path, None::<&str>)
        .map_err(|e| LauncherError::Other(e.to_string()))?;
    Ok(())
}

const BROWSER_CONTENT_LABEL: &str = "browser-content";
const SPOTIFY_WEBVIEW_LABEL: &str = "spotify-player";
const SPOTIFY_HOME_URL: &str = "https://open.spotify.com";

pub fn parse_spotify_document_title(raw_title: &str) -> Option<(String, String)> {
    let trimmed = raw_title.trim();
    if trimmed.is_empty() {
        return None;
    }
    let split = trimmed
        .split_once(" \u{2022} ")
        .or_else(|| trimmed.split_once(" \u{00B7} "))?;
    let track = split.0.trim();
    let artist = split.1.trim();
    if track.is_empty() || artist.is_empty() || track.eq_ignore_ascii_case("Spotify") {
        return None;
    }
    Some((track.to_string(), artist.to_string()))
}

fn shutdown_spotify_webview(
    app: &AppHandle,
    spotify_state: &Arc<std::sync::Mutex<SpotifyPlayerState>>,
) -> SpotifyPlayerState {
    if let Some(wv) = app.get_webview(SPOTIFY_WEBVIEW_LABEL) {
        let _ = wv.close();
    }
    let reset = SpotifyPlayerState::default();
    if let Ok(mut guard) = spotify_state.lock() {
        *guard = reset.clone();
    }
    let _ = app.emit("spotify-state-changed", reset.clone());
    reset
}

pub fn normalize_browser_url(raw: &str) -> AppResult<tauri::Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return tauri::Url::parse("https://modrinth.com")
            .map_err(|e| LauncherError::Other(e.to_string()));
    }
    if trimmed.contains("://") {
        let parsed = tauri::Url::parse(trimmed)
            .map_err(|e| LauncherError::Validation(format!("Invalid URL: {e}")))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(LauncherError::Validation(
                "Conquest Browser only supports http:// and https:// URLs".into(),
            ));
        }
        return Ok(parsed);
    }
    if tauri::Url::parse(trimmed).is_ok() {
        let is_host_port = !trimmed.contains(' ')
            && trimmed.split_once(':').is_some_and(|(host, rest)| {
                let port_part = rest.split(['/', '?', '#']).next().unwrap_or("");
                !port_part.is_empty()
                    && port_part.chars().all(|c| c.is_ascii_digit())
                    && (host.eq_ignore_ascii_case("localhost") || host.contains('.'))
            });
        if !is_host_port {
            return Err(LauncherError::Validation(
                "Conquest Browser only supports http:// and https:// URLs".into(),
            ));
        }
    }

    if !trimmed.contains(' ') && (trimmed.contains('.') || trimmed.starts_with("localhost")) {
        tauri::Url::parse(&format!("https://{trimmed}"))
            .map_err(|e| LauncherError::Validation(format!("Invalid URL: {e}")))
    } else {
        tauri::Url::parse_with_params("https://duckduckgo.com/", &[("q", trimmed)])
            .map_err(|e| LauncherError::Other(e.to_string()))
    }
}

fn find_installed_browser_paths() -> (Option<String>, Option<String>, Option<String>) {
    #[cfg(windows)]
    {
        let pf = std::env::var("PROGRAMFILES").unwrap_or_else(|_| r"C:\Program Files".into());
        let pf86 =
            std::env::var("PROGRAMFILES(X86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();

        let pick = |candidates: &[String]| -> Option<String> {
            candidates
                .iter()
                .find(|p| !p.is_empty() && Path::new(p).is_file())
                .cloned()
        };

        let brave = pick(&[
            format!(r"{pf}\BraveSoftware\Brave-Browser\Application\brave.exe"),
            format!(r"{pf86}\BraveSoftware\Brave-Browser\Application\brave.exe"),
            format!(r"{local}\BraveSoftware\Brave-Browser\Application\brave.exe"),
        ]);
        let chrome = pick(&[
            format!(r"{pf}\Google\Chrome\Application\chrome.exe"),
            format!(r"{pf86}\Google\Chrome\Application\chrome.exe"),
            format!(r"{local}\Google\Chrome\Application\chrome.exe"),
        ]);
        let edge = pick(&[
            format!(r"{pf86}\Microsoft\Edge\Application\msedge.exe"),
            format!(r"{pf}\Microsoft\Edge\Application\msedge.exe"),
        ]);
        (brave, chrome, edge)
    }
    #[cfg(target_os = "macos")]
    {
        let pick = |candidates: &[&str]| -> Option<String> {
            candidates
                .iter()
                .find(|p| Path::new(p).is_file())
                .map(|s| (*s).to_string())
        };
        let brave = pick(&[
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        ]);
        let chrome = pick(&[
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ]);
        let edge = pick(&[
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ]);
        (brave, chrome, edge)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let find_bin = |names: &[&str]| -> Option<String> {
            let path_var = std::env::var_os("PATH")?;
            for name in names {
                for dir in std::env::split_paths(&path_var) {
                    let candidate = dir.join(name);
                    if candidate.is_file() {
                        return Some(candidate.to_string_lossy().to_string());
                    }
                }
            }
            None
        };
        let brave = find_bin(&["brave-browser", "brave-browser-stable", "brave"]);
        let chrome = find_bin(&["google-chrome-stable", "google-chrome", "chromium", "chromium-browser"]);
        let edge = find_bin(&["microsoft-edge-stable", "microsoft-edge"]);
        (brave, chrome, edge)
    }
    #[cfg(not(any(windows, unix)))]
    {
        (None, None, None)
    }
}

#[tauri::command]
fn detect_installed_browsers(state: State<'_, AppState>) -> InstalledBrowserInfo {
    let (brave_path, chrome_path, edge_path) = find_installed_browser_paths();
    let preferred = state
        .storage
        .get_settings()
        .map(|s| s.preferred_browser)
        .unwrap_or_else(|_| "auto".to_string());
    InstalledBrowserInfo {
        brave_path,
        chrome_path,
        edge_path,
        preferred,
    }
}

#[tauri::command]
async fn open_spotify_external(app: AppHandle, state: State<'_, AppState>) -> AppResult<String> {
    if !state.storage.get_settings()?.spotify_enabled {
        return Err(LauncherError::Validation(
            "Spotify Music is disabled in Settings".into(),
        ));
    }
    #[cfg(target_os = "macos")]
    {
        if Path::new("/Applications/Spotify.app").exists()
            && std::process::Command::new("open")
                .args(["-a", "Spotify"])
                .spawn()
                .is_ok()
        {
            return Ok("app".to_string());
        }
    }
    open_in_external_browser(app, state, SPOTIFY_HOME_URL.to_string(), None).await
}

#[tauri::command]
async fn open_in_external_browser(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
    preferred: Option<String>,
) -> AppResult<String> {
    let target = normalize_browser_url(&url)?;
    let pref = preferred
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            state
                .storage
                .get_settings()
                .map(|s| s.preferred_browser)
                .unwrap_or_else(|_| "auto".into())
        });
    let (brave, chrome, _edge) = find_installed_browser_paths();
    let chosen: Option<(&str, String)> = match pref.as_str() {
        "brave" => brave.map(|p| ("brave", p)),
        "chrome" => chrome.map(|p| ("chrome", p)),
        "auto" => brave
            .map(|p| ("brave", p))
            .or_else(|| chrome.map(|p| ("chrome", p))),
        _ => None,
    };

    if let Some((label, exe)) = chosen {
        std::process::Command::new(&exe)
            .arg(target.as_str())
            .spawn()
            .map_err(|e| LauncherError::Other(format!("Failed to launch {label}: {e}")))?;
        return Ok(label.to_string());
    }

    app.opener()
        .open_url(target.as_str(), None::<&str>)
        .map_err(|e| LauncherError::Other(e.to_string()))?;
    Ok("default".to_string())
}

fn clamp_browser_bounds(
    main_win: &tauri::Window,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
) -> (f64, f64, f64, f64) {
    let phys = main_win.inner_size().ok();
    let scale = main_win.scale_factor().unwrap_or(1.0).max(0.5);
    let win_w = phys
        .map(|s| s.to_logical::<f64>(scale).width)
        .unwrap_or(1340.0)
        .max(480.0);
    let win_h = phys
        .map(|s| s.to_logical::<f64>(scale).height)
        .unwrap_or(860.0)
        .max(360.0);
    // Hard safe zone: NEVER cover the 58px titlebar + 54px browser toolbar, OR the 86px bottom dock.
    let safe_top = 112.0;
    let safe_bottom = 86.0;
    let rx = x.unwrap_or(16.0).clamp(0.0, (win_w - 240.0).max(0.0));
    let max_y = (win_h - safe_bottom - 120.0).max(safe_top);
    let ry = y.unwrap_or(124.0).clamp(safe_top, max_y);
    let max_w = (win_w - rx - 8.0).max(240.0);
    let max_h = (win_h - ry - safe_bottom).max(120.0);
    let rw = width.unwrap_or(max_w).clamp(240.0, max_w);
    let rh = height.unwrap_or(max_h).clamp(120.0, max_h);
    (rx, ry, rw, rh)
}

/// Attaches the Built-in Browser directly inside the single `main` Conquest Launcher window
/// (zero second window!) and destroys it cleanly via `close_in_app_browser` to free RAM when unused.
#[tauri::command]
async fn open_in_app_browser(
    app: AppHandle,
    state: State<'_, AppState>,
    url: Option<String>,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
) -> AppResult<String> {
    let target_url = normalize_browser_url(url.as_deref().unwrap_or("https://modrinth.com"))?;
    if let Ok(mut guard) = state.browser_url.lock() {
        *guard = target_url.to_string();
    }

    let main_win = app
        .get_window("main")
        .ok_or_else(|| LauncherError::Other("Main launcher window not found".into()))?;

    let (bx, by, bw, bh) = clamp_browser_bounds(&main_win, x, y, width, height);

    if let Some(existing) = app.get_webview(BROWSER_CONTENT_LABEL) {
        let _ = existing.set_bounds(tauri::Rect {
            position: tauri::Position::Logical(tauri::LogicalPosition::new(bx, by)),
            size: tauri::Size::Logical(tauri::LogicalSize::new(bw, bh)),
        });
        existing
            .navigate(target_url.clone())
            .map_err(|e| LauncherError::Other(e.to_string()))?;
        let _ = app.emit("browser-url-changed", target_url.to_string());
        return Ok(target_url.to_string());
    }

    let app_nav = app.clone();
    let browser_url_nav = state.browser_url.clone();
    let app_win = app.clone();

    let content_builder = tauri::WebviewBuilder::new(
        BROWSER_CONTENT_LABEL,
        WebviewUrl::External(target_url.clone()),
    )
    .on_navigation(move |nav_url| {
        if matches!(nav_url.scheme(), "http" | "https" | "about") {
            if matches!(nav_url.scheme(), "http" | "https") {
                if let Ok(mut guard) = browser_url_nav.lock() {
                    *guard = nav_url.to_string();
                }
                let _ = app_nav.emit("browser-url-changed", nav_url.to_string());
            }
            true
        } else {
            false
        }
    })
    .on_new_window(move |req_url, _features| {
        if matches!(req_url.scheme(), "http" | "https") {
            let app_redir = app_win.clone();
            tauri::async_runtime::spawn(async move {
                if let Some(wv) = app_redir.get_webview(BROWSER_CONTENT_LABEL) {
                    let _ = wv.navigate(req_url);
                }
            });
        }
        tauri::webview::NewWindowResponse::Deny
    });

    main_win
        .add_child(
            content_builder,
            tauri::LogicalPosition::new(bx, by),
            tauri::LogicalSize::new(bw, bh),
        )
        .map_err(|e| LauncherError::Other(format!("Failed to embed Conquest Browser: {e}")))?;

    let _ = app.emit("browser-url-changed", target_url.to_string());
    Ok(target_url.to_string())
}

#[tauri::command]
fn resize_in_app_browser(
    app: AppHandle,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> AppResult<()> {
    if let (Some(wv), Some(main_win)) = (
        app.get_webview(BROWSER_CONTENT_LABEL),
        app.get_window("main"),
    ) {
        let (bx, by, bw, bh) =
            clamp_browser_bounds(&main_win, Some(x), Some(y), Some(width), Some(height));
        let _ = wv.set_bounds(tauri::Rect {
            position: tauri::Position::Logical(tauri::LogicalPosition::new(bx, by)),
            size: tauri::Size::Logical(tauri::LogicalSize::new(bw, bh)),
        });
    }
    Ok(())
}

#[tauri::command]
fn close_in_app_browser(app: AppHandle) -> AppResult<()> {
    if let Some(wv) = app.get_webview(BROWSER_CONTENT_LABEL) {
        let _ = wv.close();
        spawn_memory_trim_deferred(300);
    }
    Ok(())
}

#[tauri::command]
async fn browser_navigate(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
) -> AppResult<String> {
    let target = normalize_browser_url(&url)?;
    if let Ok(mut guard) = state.browser_url.lock() {
        *guard = target.to_string();
    }
    if let Some(wv) = app.get_webview(BROWSER_CONTENT_LABEL) {
        wv.navigate(target.clone())
            .map_err(|e| LauncherError::Other(e.to_string()))?;
        let _ = app.emit("browser-url-changed", target.to_string());
        Ok(target.to_string())
    } else {
        open_in_app_browser(app, state, Some(target.to_string()), None, None, None, None).await
    }
}

#[tauri::command]
fn browser_back(app: AppHandle) -> AppResult<()> {
    if let Some(wv) = app.get_webview(BROWSER_CONTENT_LABEL) {
        wv.eval("window.history.back();")
            .map_err(|e| LauncherError::Other(e.to_string()))?;
    }
    Ok(())
}

#[tauri::command]
fn browser_forward(app: AppHandle) -> AppResult<()> {
    if let Some(wv) = app.get_webview(BROWSER_CONTENT_LABEL) {
        wv.eval("window.history.forward();")
            .map_err(|e| LauncherError::Other(e.to_string()))?;
    }
    Ok(())
}

#[tauri::command]
fn browser_reload(app: AppHandle) -> AppResult<()> {
    if let Some(wv) = app.get_webview(BROWSER_CONTENT_LABEL) {
        wv.reload()
            .map_err(|e| LauncherError::Other(e.to_string()))?;
    }
    Ok(())
}

#[tauri::command]
fn browser_get_url(app: AppHandle, state: State<'_, AppState>) -> AppResult<String> {
    if let Some(wv) = app.get_webview(BROWSER_CONTENT_LABEL) {
        if let Ok(u) = wv.url() {
            return Ok(u.to_string());
        }
    }
    Ok(state
        .browser_url
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| "https://modrinth.com".into()))
}

/// Opens or reveals the independent Spotify child WebView inside the main window.
/// Hiding keeps background audio playing; closing frees 100% of WebView2 RAM.
#[tauri::command]
async fn open_spotify_player(
    app: AppHandle,
    state: State<'_, AppState>,
    x: Option<f64>,
    y: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
) -> AppResult<SpotifyPlayerState> {
    if !state.storage.get_settings()?.spotify_enabled {
        return Err(LauncherError::Validation(
            "Spotify Music is disabled in Settings".into(),
        ));
    }

    let main_win = app
        .get_window("main")
        .ok_or_else(|| LauncherError::Other("Main launcher window not found".into()))?;

    let (bx, by, bw, bh) = {
        let phys = main_win.inner_size().ok();
        let scale = main_win.scale_factor().unwrap_or(1.0).max(0.5);
        let fallback_w = phys
            .map(|s| s.to_logical::<f64>(scale).width)
            .unwrap_or(1340.0);
        let fallback_h = phys
            .map(|s| s.to_logical::<f64>(scale).height)
            .unwrap_or(860.0);
        let rw = width.unwrap_or(1040.0).max(320.0);
        let rx = x.unwrap_or((fallback_w - rw).max(0.0)).max(0.0);
        let ry = y.unwrap_or(106.0).max(0.0);
        let rh = height.unwrap_or((fallback_h - ry).max(240.0)).max(200.0);
        (rx, ry, rw, rh)
    };
    let zoom = spotify_zoom_for_width(bw);

    if let Some(existing) = app.get_webview(SPOTIFY_WEBVIEW_LABEL) {
        let _ = existing.set_bounds(tauri::Rect {
            position: tauri::Position::Logical(tauri::LogicalPosition::new(bx, by)),
            size: tauri::Size::Logical(tauri::LogicalSize::new(bw, bh)),
        });
        let _ = existing.set_zoom(zoom);
        let _ = existing.show();
        let snap = {
            let mut guard = state.spotify_state.lock().expect("spotify mutex poisoned");
            guard.active = true;
            guard.visible = true;
            guard.clone()
        };
        let _ = app.emit("spotify-state-changed", snap.clone());
        return Ok(snap);
    }

    let target_url = tauri::Url::parse(SPOTIFY_HOME_URL)
        .map_err(|e| LauncherError::Other(e.to_string()))?;
    let app_title = app.clone();
    let spotify_title_state = state.spotify_state.clone();
    let app_win = app.clone();

    let builder = tauri::WebviewBuilder::new(
        SPOTIFY_WEBVIEW_LABEL,
        WebviewUrl::External(target_url),
    )
    .on_navigation(|nav_url| matches!(nav_url.scheme(), "http" | "https" | "about"))
    .on_new_window(move |req_url, _features| {
        if matches!(req_url.scheme(), "http" | "https") {
            let app_redir = app_win.clone();
            tauri::async_runtime::spawn(async move {
                if let Some(wv) = app_redir.get_webview(SPOTIFY_WEBVIEW_LABEL) {
                    let _ = wv.navigate(req_url);
                }
            });
        }
        tauri::webview::NewWindowResponse::Deny
    })
    .on_document_title_changed(move |_wv, title| {
        let snap = {
            let Ok(mut guard) = spotify_title_state.lock() else {
                return;
            };
            guard.active = true;
            if let Some((track, artist)) = parse_spotify_document_title(&title) {
                guard.playing = true;
                guard.track = track;
                guard.artist = artist;
            } else {
                guard.playing = false;
            }
            guard.clone()
        };
        let _ = app_title.emit("spotify-state-changed", snap);
    });

    let child_wv = main_win
        .add_child(
            builder,
            tauri::LogicalPosition::new(bx, by),
            tauri::LogicalSize::new(bw, bh),
        )
        .map_err(|e| LauncherError::Other(format!("Failed to embed Spotify player: {e}")))?;
    let _ = child_wv.set_zoom(zoom);

    let snap = {
        let mut guard = state.spotify_state.lock().expect("spotify mutex poisoned");
        guard.active = true;
        guard.visible = true;
        guard.clone()
    };
    let _ = app.emit("spotify-state-changed", snap.clone());
    Ok(snap)
}

#[tauri::command]
fn hide_spotify_player(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<SpotifyPlayerState> {
    let is_playing = state
        .spotify_state
        .lock()
        .map(|g| g.playing)
        .unwrap_or(false);
    // Destroy idle Spotify WebView + Widevine DRM process (~300 MB) when music is not playing.
    if !is_playing {
        let snap = shutdown_spotify_webview(&app, &state.spotify_state);
        spawn_memory_trim_deferred(300);
        return Ok(snap);
    }
    if let Some(wv) = app.get_webview(SPOTIFY_WEBVIEW_LABEL) {
        let _ = wv.hide();
    }
    let snap = {
        let mut guard = state.spotify_state.lock().expect("spotify mutex poisoned");
        guard.active = app.get_webview(SPOTIFY_WEBVIEW_LABEL).is_some();
        guard.visible = false;
        guard.clone()
    };
    let _ = app.emit("spotify-state-changed", snap.clone());
    Ok(snap)
}

#[tauri::command]
fn resize_spotify_player(
    app: AppHandle,
    state: State<'_, AppState>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> AppResult<()> {
    let is_visible = state
        .spotify_state
        .lock()
        .map(|g| g.visible)
        .unwrap_or(false);
    if !is_visible {
        return Ok(());
    }
    if let Some(wv) = app.get_webview(SPOTIFY_WEBVIEW_LABEL) {
        let w = width.max(260.0);
        let _ = wv.set_bounds(tauri::Rect {
            position: tauri::Position::Logical(tauri::LogicalPosition::new(x.max(0.0), y.max(0.0))),
            size: tauri::Size::Logical(tauri::LogicalSize::new(w, height.max(180.0))),
        });
        let _ = wv.set_zoom(spotify_zoom_for_width(w));
    }
    Ok(())
}

#[tauri::command]
fn close_spotify_player(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<SpotifyPlayerState> {
    Ok(shutdown_spotify_webview(&app, &state.spotify_state))
}

#[tauri::command]
fn spotify_control(
    app: AppHandle,
    state: State<'_, AppState>,
    action: String,
) -> AppResult<SpotifyPlayerState> {
    let Some(wv) = app.get_webview(SPOTIFY_WEBVIEW_LABEL) else {
        return Ok(shutdown_spotify_webview(&app, &state.spotify_state));
    };
    // shortcut: controls Spotify Web Player via stable data-testid buttons; update selectors if Spotify renames them.
    match action.trim() {
        "playpause" => {
            wv.eval(
                r#"(() => {
                    const btn = document.querySelector('[data-testid="control-button-playpause"]')
                      || document.querySelector('button[aria-label="Play"], button[aria-label="Pause"]');
                    if (btn) btn.click();
                })();"#,
            )
            .map_err(|e| LauncherError::Other(e.to_string()))?;
        }
        "next" => {
            wv.eval(
                r#"(() => {
                    const btn = document.querySelector('[data-testid="control-button-skip-forward"]');
                    if (btn) btn.click();
                })();"#,
            )
            .map_err(|e| LauncherError::Other(e.to_string()))?;
        }
        "prev" => {
            wv.eval(
                r#"(() => {
                    const btn = document.querySelector('[data-testid="control-button-skip-back"]');
                    if (btn) btn.click();
                })();"#,
            )
            .map_err(|e| LauncherError::Other(e.to_string()))?;
        }
        "back" => {
            wv.eval("window.history.back();")
                .map_err(|e| LauncherError::Other(e.to_string()))?;
        }
        "reload" => {
            wv.reload()
                .map_err(|e| LauncherError::Other(e.to_string()))?;
        }
        "home" => {
            let home = tauri::Url::parse(SPOTIFY_HOME_URL)
                .map_err(|e| LauncherError::Other(e.to_string()))?;
            wv.navigate(home)
                .map_err(|e| LauncherError::Other(e.to_string()))?;
        }
        other => {
            return Err(LauncherError::Validation(format!(
                "Unsupported Spotify control action: {other}"
            )));
        }
    }
    let snap = state
        .spotify_state
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    Ok(snap)
}

#[tauri::command]
fn get_spotify_state(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<SpotifyPlayerState> {
    let exists = app.get_webview(SPOTIFY_WEBVIEW_LABEL).is_some();
    let mut guard = state.spotify_state.lock().expect("spotify mutex poisoned");
    if !exists {
        *guard = SpotifyPlayerState::default();
    } else {
        guard.active = true;
    }
    Ok(guard.clone())
}

#[tauri::command]
async fn open_external_url(app: AppHandle, url: String) -> AppResult<()> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err(LauncherError::Validation(
            "Only http(s):// URLs can be opened externally".into(),
        ));
    }
    app.opener()
        .open_url(trimmed, None::<&str>)
        .map_err(|e| LauncherError::Other(e.to_string()))?;
    Ok(())
}

fn spotify_zoom_for_width(width: f64) -> f64 {
    if width < 1040.0 {
        (width / 1040.0).clamp(0.76, 1.0)
    } else {
        1.0
    }
}

#[tauri::command]
fn window_minimize(window: tauri::Window) -> AppResult<()> {
    window
        .minimize()
        .map_err(|e| LauncherError::Other(e.to_string()))
}

#[tauri::command]
fn window_toggle_maximize(window: tauri::Window) -> AppResult<bool> {
    let max = window
        .is_maximized()
        .map_err(|e| LauncherError::Other(e.to_string()))?;
    if max {
        window
            .unmaximize()
            .map_err(|e| LauncherError::Other(e.to_string()))?;
        Ok(false)
    } else {
        window
            .maximize()
            .map_err(|e| LauncherError::Other(e.to_string()))?;
        Ok(true)
    }
}

#[tauri::command]
fn window_is_maximized(window: tauri::Window) -> AppResult<bool> {
    window
        .is_maximized()
        .map_err(|e| LauncherError::Other(e.to_string()))
}

#[tauri::command]
fn window_start_dragging(window: tauri::Window) -> AppResult<()> {
    window
        .start_dragging()
        .map_err(|e| LauncherError::Other(e.to_string()))
}

#[tauri::command]
fn window_close(app: AppHandle, window: tauri::Window) -> AppResult<()> {
    if let Some(bw) = app.get_webview(BROWSER_CONTENT_LABEL) {
        let _ = bw.close();
    }
    if let Some(st) = app.try_state::<AppState>() {
        shutdown_spotify_webview(&app, &st.spotify_state);
    }
    window
        .close()
        .map_err(|e| LauncherError::Other(e.to_string()))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if !crate::system::ensure_windows_webview2_ready() {
        return;
    }
    let base_dir = resolve_data_dir().expect("resolve app data dir");
    let hardware = detect_hardware();
    let storage = Arc::new(
        Storage::open(
            base_dir,
            hardware.recommended_ram_mb,
            &hardware.recommended_preset,
        )
        .expect("initialize Conquest Launcher SQLite database"),
    );
    let scanned_javas = crate::java::scan_system_javas(&storage.runtimes_root());
    let _ = storage.replace_java_runtimes(&scanned_javas);

    let http = build_http_client().expect("build HTTP client");
    let procs = Arc::new(ProcessManager::default());
    let tasks = Arc::new(TaskRegistry::default());
    let api_cache = Arc::new(crate::mods::ApiCache::default());
    let discord_rpc = Arc::new(DiscordRpcManager::default());
    let gpus_cache = Arc::new(std::sync::Mutex::new(None));
    let gpus_bg = gpus_cache.clone();
    std::thread::spawn(move || {
        let detected = crate::gpu::detect_gpus();
        if let Ok(mut guard) = gpus_bg.lock() {
            *guard = Some(detected);
        }
    });
    let storage_skin_bg = storage.clone();
    std::thread::spawn(move || {
        let _ = crate::skins::auto_sync_minecraft_launcher_skins_if_changed(&storage_skin_bg);
    });

    let browser_url = Arc::new(std::sync::Mutex::new("https://modrinth.com".to_string()));
    let spotify_state = Arc::new(std::sync::Mutex::new(SpotifyPlayerState::default()));
    let app_state = AppState {
        storage,
        http,
        procs,
        tasks,
        api_cache,
        gpus_cache,
        discord_rpc,
        browser_url,
        spotify_state,
        hardware,
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(app_state)
        .setup(|app| {
            let st_rpc_storage = app.state::<AppState>().storage.clone();
            let st_rpc_mgr = app.state::<AppState>().discord_rpc.clone();
            std::thread::spawn(move || loop {
                if let Ok(settings) = st_rpc_storage.get_settings() {
                    st_rpc_mgr.sync_presence(
                        settings.discord_rpc_enabled,
                        settings.privacy_share_server,
                    );
                }
                std::thread::sleep(std::time::Duration::from_secs(15));
            });
            let st_tel_http = app.state::<AppState>().http.clone();
            let st_tel_storage = app.state::<AppState>().storage.clone();
            let st_tel_procs = app.state::<AppState>().procs.clone();
            crate::telemetry::spawn_telemetry_loop(st_tel_http, st_tel_storage, st_tel_procs);

            let show_i = MenuItem::with_id(app, "show", "Open Conquest Launcher", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_i, &quit_i])?;
            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("Conquest Launcher");
            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _tray = tray_builder
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_window("main") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "quit" => {
                        if let Some(st) = app.try_state::<AppState>() {
                            st.discord_rpc.clear();
                            shutdown_spotify_webview(app, &st.spotify_state);
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::DoubleClick { .. } = event {
                        if let Some(w) = tray.app_handle().get_window("main") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        let mut minimized_to_tray = false;
                        if let Some(st) = window.try_state::<AppState>() {
                            if let Ok(s) = st.storage.get_settings() {
                                if s.minimize_to_tray {
                                    let _ = window.hide();
                                    api.prevent_close();
                                    minimized_to_tray = true;
                                    release_idle_webviews_and_trim(window.app_handle(), &st);
                                }
                            }
                            if !minimized_to_tray {
                                st.discord_rpc.clear();
                                if let Some(bw) = window.app_handle().get_webview(BROWSER_CONTENT_LABEL) {
                                    let _ = bw.close();
                                }
                                shutdown_spotify_webview(window.app_handle(), &st.spotify_state);
                            }
                        }
                    }
                    WindowEvent::Resized(_) => {
                        if window.is_minimized().unwrap_or(false) {
                            spawn_memory_trim_deferred(300);
                        }
                    }
                    WindowEvent::Destroyed => {
                        if let Some(st) = window.try_state::<AppState>() {
                            st.discord_rpc.clear();
                        }
                    }
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap_state,
            trim_launcher_memory,
            update_settings,
            detect_gpus,
            list_accounts,
            add_offline_account,
            set_active_account,
            delete_account,
            start_msa_webview_login,
            start_msa_login,
            poll_msa_login,
            cancel_download_task,
            list_mc_versions,
            list_loader_versions,
            list_instances,
            create_instance,
            update_instance,
            toggle_pin_instance,
            get_instance_pack_icon,
            duplicate_instance,
            repair_instance,
            delete_instance,
            scan_java_runtimes,
            pick_java_executable,
            add_custom_java_runtime,
            test_java_runtime,
            remove_java_runtime,
            install_java_runtime,
            search_content,
            get_project_detail,
            get_featured_content_hub,
            get_minecraft_news,
            get_project_discussions,
            get_installed_project_ids,
            get_content_versions,
            install_modrinth_content,
            install_curseforge_content,
            install_remote_modpack,
            quick_install_modrinth_project,
            list_instance_content,
            toggle_content_file,
            delete_content_file,
            get_instance_quick_counts,
            list_instance_worlds,
            delete_instance_world,
            backup_instance_world,
            open_world_folder,
            list_instance_screenshots,
            delete_instance_screenshot,
            inspect_pack_file,
            import_pack_file,
            scan_sklauncher_instances,
            pick_sklauncher_folder,
            import_sklauncher_instance,
            export_pack_file,
            launch_instance,
            launch_quick_play,
            launch_instance_world,
            stop_instance,
            get_instance_logs,
            fetch_conquest_hub,
            get_playtime_summary,
            get_storage_stats,
            get_instance_storage_breakdown,
            get_all_instances_sizes,
            list_storage_drives,
            set_storage_location,
            pick_storage_folder,
            list_friends,
            add_friend,
            respond_friend_request,
            update_friend_presence,
            remove_friend,
            sync_xbox_friends,
            clear_launcher_cache,
            get_horizon_status,
            install_horizon_runtime,
            prepare_horizon_resources,
            pick_official_minecraft_dir,
            get_realtime_weather,
            check_launcher_update,
            download_and_install_update,
            install_curseforge_modpack,
            pick_world_archive,
            install_world_from_local_zip,
            install_world_from_project,
            delete_storage_items,
            pick_custom_icon_file,
            pick_custom_background,
            get_custom_background,
            clear_custom_background,
            list_skins,
            pick_and_import_skin,
            lookup_skin_by_username,
            import_skin_from_data_url,
            delete_skin,
            read_skin_data_url,
            get_account_skin_data_url,
            get_msa_skin_profile,
            apply_skin_to_account,
            set_msa_cape,
            sync_minecraft_launcher_skins,
            get_minecraft_lobby_textures,
            pick_modpack_archive,
            pick_export_destination,
            add_local_content_files,
            import_dropped_content_files,
            open_folder_in_os,
            open_external_url,
            detect_installed_browsers,
            open_in_external_browser,
            open_in_app_browser,
            resize_in_app_browser,
            close_in_app_browser,
            browser_navigate,
            browser_back,
            browser_forward,
            browser_reload,
            browser_get_url,
            open_spotify_player,
            open_spotify_external,
            hide_spotify_player,
            resize_spotify_player,
            close_spotify_player,
            spotify_control,
            get_spotify_state,
            window_minimize,
            window_toggle_maximize,
            window_is_maximized,
            window_start_dragging,
            window_close,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Conquest Launcher");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_validates_browser_urls() {
        assert_eq!(
            normalize_browser_url("").unwrap().as_str(),
            "https://modrinth.com/"
        );
        assert_eq!(
            normalize_browser_url("curseforge.com/minecraft").unwrap().as_str(),
            "https://curseforge.com/minecraft"
        );
        assert_eq!(
            normalize_browser_url("localhost:3000/test").unwrap().as_str(),
            "https://localhost:3000/test"
        );
        assert_eq!(
            normalize_browser_url("sodium mod 1.20.1").unwrap().as_str(),
            "https://duckduckgo.com/?q=sodium+mod+1.20.1"
        );
        assert!(normalize_browser_url("javascript:alert(1)").is_err());
        assert!(normalize_browser_url("data:text/html,<script>alert(1)</script>").is_err());
        assert!(normalize_browser_url("file:///C:/Windows/System32").is_err());
    }

    #[test]
    fn parses_spotify_now_playing_titles() {
        assert_eq!(
            parse_spotify_document_title("Blinding Lights \u{2022} The Weeknd"),
            Some(("Blinding Lights".into(), "The Weeknd".into()))
        );
        assert_eq!(
            parse_spotify_document_title("Sweden \u{00B7} C418"),
            Some(("Sweden".into(), "C418".into()))
        );
        assert_eq!(
            parse_spotify_document_title("Spotify \u{2013} Web Player: Music for everyone"),
            None
        );
        assert_eq!(
            parse_spotify_document_title("Chill Mix - playlist by Spotify | Spotify"),
            None
        );
        assert_eq!(parse_spotify_document_title(""), None);
    }
}
