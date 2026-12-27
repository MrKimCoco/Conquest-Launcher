use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use base64::Engine;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::auth::new_random_id;
use crate::downloader::{
    compute_sha1_file, compute_sha512_file, download_file_verified_cancellable,
    http1_fallback_client, is_cancelled, safe_join_rel, ProgressCallback,
};
use crate::error::{AppResult, LauncherError};
use crate::models::{
    BlockedMod, DownloadProgressEvent, ImportPreview, InstallResult, Instance, ModLoader,
    SklauncherInstancePreview, TrackedFileRecord,
};
use crate::mods::{
    cf_candidate_download_urls, fetch_curseforge_files_batch, fetch_curseforge_mod_and_file,
    fetch_curseforge_mods_batch, normalize_download_url, CfFileObj, CfModObj, MrVersionObj,
};
use crate::storage::Storage;

// =========================================================
// Modrinth .mrpack schemas
// =========================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MrPackIndex {
    pub format_version: u32,
    pub game: String,
    pub version_id: String,
    pub name: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub files: Vec<MrPackFile>,
    #[serde(default)]
    pub dependencies: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MrPackFile {
    pub path: String,
    #[serde(default)]
    pub hashes: HashMap<String, String>,
    #[serde(default)]
    pub env: Option<HashMap<String, String>>,
    #[serde(default)]
    pub downloads: Vec<String>,
    #[serde(default)]
    pub file_size: u64,
}

// =========================================================
// CurseForge manifest.json schemas
// =========================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfManifest {
    pub minecraft: CfManifestMc,
    pub manifest_type: String,
    pub manifest_version: u32,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub files: Vec<CfManifestFile>,
    #[serde(default = "default_overrides_name")]
    pub overrides: String,
}

fn default_overrides_name() -> String {
    "overrides".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfManifestMc {
    pub version: String,
    #[serde(default)]
    pub mod_loaders: Vec<CfManifestLoader>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CfManifestLoader {
    pub id: String,
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfManifestFile {
    #[serde(rename = "projectID")]
    pub project_id: u64,
    #[serde(rename = "fileID")]
    pub file_id: u64,
    #[serde(default = "default_true")]
    pub required: bool,
}

fn default_true() -> bool {
    true
}

// =========================================================
// Prism / MultiMC mmc-pack.json schemas
// =========================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MmcPack {
    #[serde(rename = "formatVersion")]
    pub format_version: u32,
    #[serde(default)]
    pub components: Vec<MmcComponent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MmcComponent {
    pub uid: String,
    pub version: String,
    #[serde(default)]
    pub cached_name: Option<String>,
}

fn detect_loader_from_mr_deps(deps: &HashMap<String, String>) -> (String, String, Option<String>) {
    let mc = deps
        .get("minecraft")
        .cloned()
        .unwrap_or_else(|| "1.21.1".into());
    if let Some(v) = deps.get("fabric-loader") {
        return (mc, "fabric".into(), Some(v.clone()));
    }
    if let Some(v) = deps.get("quilt-loader") {
        return (mc, "quilt".into(), Some(v.clone()));
    }
    if let Some(v) = deps.get("neoforge") {
        return (mc, "neoforge".into(), Some(v.clone()));
    }
    if let Some(v) = deps.get("forge") {
        return (mc, "forge".into(), Some(v.clone()));
    }
    (mc, "vanilla".into(), None)
}

fn detect_loader_from_cf_id(raw: &str) -> (String, Option<String>) {
    let lower = raw.trim().to_ascii_lowercase();
    if let Some(ver) = lower.strip_prefix("fabric-") {
        return ("fabric".into(), Some(ver.to_string()));
    }
    if let Some(ver) = lower.strip_prefix("neoforge-") {
        return ("neoforge".into(), Some(ver.to_string()));
    }
    if let Some(ver) = lower.strip_prefix("forge-") {
        return ("forge".into(), Some(ver.to_string()));
    }
    if let Some(ver) = lower.strip_prefix("quilt-") {
        return ("quilt".into(), Some(ver.to_string()));
    }
    ("vanilla".into(), None)
}

fn normalize_zip_entry_name(raw: &str) -> String {
    raw.replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string()
}

fn zip_root_prefix(manifest_entry_name: &str) -> String {
    let norm = normalize_zip_entry_name(manifest_entry_name);
    if let Some((dir, _)) = norm.rsplit_once('/') {
        if !dir.is_empty() {
            return format!("{dir}/");
        }
    }
    String::new()
}

fn find_zip_entry_text(archive: &mut ZipArchive<std::fs::File>, target_names: &[&str]) -> Option<(String, String)> {
    let mut best: Option<(usize, String, String)> = None;
    for i in 0..archive.len() {
        if let Ok(mut entry) = archive.by_index(i) {
            if entry.is_dir() {
                continue;
            }
            let norm = normalize_zip_entry_name(entry.name());
            let matched = target_names.iter().any(|t| {
                norm.eq_ignore_ascii_case(t)
                    || norm
                        .to_ascii_lowercase()
                        .ends_with(&format!("/{}", t.to_ascii_lowercase()))
            });
            if matched {
                let depth = norm.matches('/').count();
                let should_take = best.as_ref().is_none_or(|(bd, _, _)| depth < *bd);
                if should_take {
                    let mut text = String::new();
                    if entry.read_to_string(&mut text).is_ok() {
                        best = Some((depth, norm, text));
                        if depth == 0 {
                            break;
                        }
                    }
                }
            }
        }
    }
    best.map(|(_, name, text)| (name, text))
}

fn parse_instance_cfg_name(cfg_text: &str) -> Option<String> {
    for line in cfg_text.lines() {
        if let Some(rest) = line.strip_prefix("name=") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub fn inspect_pack(zip_path: &Path) -> AppResult<ImportPreview> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;

    // 1. Modrinth .mrpack
    if let Some((_p, text)) = find_zip_entry_text(&mut archive, &["modrinth.index.json"]) {
        let idx: MrPackIndex = serde_json::from_str(&text)?;
        let (mc_version, loader, loader_version) = detect_loader_from_mr_deps(&idx.dependencies);
        return Ok(ImportPreview {
            format: "mrpack".into(),
            name: idx.name,
            version: Some(idx.version_id),
            mc_version,
            loader,
            loader_version,
            file_count: idx.files.len(),
            summary: idx.summary.unwrap_or_default(),
        });
    }

    // 2. CurseForge .zip
    if let Some((_p, text)) = find_zip_entry_text(&mut archive, &["manifest.json"]) {
        let mf: CfManifest = serde_json::from_str(&text)?;
        let primary_loader = mf
            .minecraft
            .mod_loaders
            .iter()
            .find(|l| l.primary)
            .or_else(|| mf.minecraft.mod_loaders.first());
        let (loader, loader_version) = primary_loader
            .map(|l| detect_loader_from_cf_id(&l.id))
            .unwrap_or_else(|| ("vanilla".into(), None));
        return Ok(ImportPreview {
            format: "curseforge".into(),
            name: mf.name,
            version: Some(mf.version),
            mc_version: mf.minecraft.version,
            loader,
            loader_version,
            file_count: mf.files.len(),
            summary: format!("CurseForge modpack by {}", mf.author),
        });
    }

    // 3. Prism / MultiMC .zip
    if let Some((_p, text)) = find_zip_entry_text(&mut archive, &["mmc-pack.json"]) {
        let mmc: MmcPack = serde_json::from_str(&text)?;
        let mut mc_ver = "1.21.1".to_string();
        let mut loader = "vanilla".to_string();
        let mut loader_ver: Option<String> = None;

        for c in &mmc.components {
            match c.uid.as_str() {
                "net.minecraft" => mc_ver = c.version.clone(),
                "net.fabricmc.fabric-loader" => {
                    loader = "fabric".into();
                    loader_ver = Some(c.version.clone());
                }
                "org.quiltmc.quilt-loader" => {
                    loader = "quilt".into();
                    loader_ver = Some(c.version.clone());
                }
                "net.neoforged" => {
                    loader = "neoforge".into();
                    loader_ver = Some(c.version.clone());
                }
                "net.minecraftforge" => {
                    loader = "forge".into();
                    loader_ver = Some(c.version.clone());
                }
                _ => {}
            }
        }

        let cfg_name = find_zip_entry_text(&mut archive, &["instance.cfg"])
            .and_then(|(_, t)| parse_instance_cfg_name(&t))
            .unwrap_or_else(|| {
                zip_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Imported Prism Pack")
                    .to_string()
            });

        return Ok(ImportPreview {
            format: "prism".into(),
            name: cfg_name,
            version: None,
            mc_version: mc_ver,
            loader,
            loader_version: loader_ver,
            file_count: archive.len(),
            summary: "Prism / MultiMC Archive".into(),
        });
    }

    // 4. SKLauncher exported archive (instance.json / sklauncher-instance.json)
    if let Some((_p, text)) =
        find_zip_entry_text(&mut archive, &["sklauncher-instance.json", "instance.json"])
    {
        if let Ok(sk) = serde_json::from_str::<SkInstanceJson>(&text) {
            let mc_version = resolve_sk_mc_version(&sk.minecraft_version, &sk.version_id);
            let loader = ModLoader::from_str_lossy(&sk.game_type).as_str().to_string();
            return Ok(ImportPreview {
                format: "sklauncher".into(),
                name: sk.name,
                version: Some(sk.version_id),
                mc_version,
                loader,
                loader_version: sk.loader_version,
                file_count: archive.len(),
                summary: "SKLauncher Archive".into(),
            });
        }
    }

    Err(LauncherError::Validation(
        "Unrecognized archive format. Expected Modrinth .mrpack, CurseForge manifest.json, Prism/MultiMC mmc-pack.json, or SKlauncher instance.json."
            .into(),
    ))
}

pub fn detect_image_mime(bytes: &[u8], header_ct: Option<&str>) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return "image/png";
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp";
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return "image/jpeg";
    }
    if bytes.starts_with(b"GIF8") {
        return "image/gif";
    }
    if let Some(ct) = header_ct.map(|s| s.to_ascii_lowercase()) {
        if ct.contains("webp") {
            return "image/webp";
        }
        if ct.contains("jpeg") || ct.contains("jpg") {
            return "image/jpeg";
        }
        if ct.contains("gif") {
            return "image/gif";
        }
    }
    "image/png"
}

fn image_ext_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/webp" => "webp",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        _ => "png",
    }
}

fn decode_data_url_image(data_url: &str) -> Option<(Vec<u8>, Option<String>)> {
    let trimmed = data_url.trim();
    let rest = trimmed.strip_prefix("data:")?;
    let (meta, b64) = rest.split_once(',')?;
    if !meta.to_ascii_lowercase().contains(";base64") {
        return None;
    }
    let mime = meta.split(';').next().map(|s| s.trim().to_string());
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    if bytes.is_empty() || bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    Some((bytes, mime))
}

async fn fetch_icon_bytes(client: &reqwest::Client, url: &str) -> Option<(Vec<u8>, Option<String>)> {
    let clean = url.trim();
    if !clean.starts_with("https://") && !clean.starts_with("http://") {
        return None;
    }
    let resp = client
        .get(clean)
        .timeout(std::time::Duration::from_secs(12))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let header_ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let bytes = resp.bytes().await.ok()?.to_vec();
    if bytes.is_empty() || bytes.len() > 1_572_864 {
        return None;
    }
    Some((bytes, header_ct))
}

pub async fn fetch_icon_as_data_url(client: &reqwest::Client, url: &str) -> Option<String> {
    let (bytes, header_ct) = fetch_icon_bytes(client, url).await?;
    let mime = detect_image_mime(&bytes, header_ct.as_deref());
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Some(format!("data:{mime};base64,{b64}"))
}

fn extract_pack_icon_bytes(zip_path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(zip_path).ok()?;
    let mut archive = ZipArchive::new(file).ok()?;
    let candidates = [
        "icon.png",
        "icon.webp",
        "icon.jpg",
        "icon.jpeg",
        "logo.png",
        "logo.webp",
        "logo.jpg",
        "instance.png",
        "overrides/icon.png",
        "overrides/icon.webp",
        "overrides/icon.jpg",
        "overrides/logo.png",
        "client-overrides/icon.png",
        "client-overrides/logo.png",
        "pack.png",
        "overrides/pack.png",
        "overrides/pack.webp",
        "overrides/pack.jpg",
        "client-overrides/pack.png",
    ];
    for candidate in candidates {
        for i in 0..archive.len() {
            if let Ok(mut entry) = archive.by_index(i) {
                if entry.is_dir() {
                    continue;
                }
                let norm = normalize_zip_entry_name(entry.name());
                let lower = norm.to_ascii_lowercase();
                if lower == candidate || lower.ends_with(&format!("/{candidate}")) {
                    if entry.size() > 0 && entry.size() <= 1_572_864 {
                        let mut buf = Vec::new();
                        if entry.read_to_end(&mut buf).is_ok() && !buf.is_empty() {
                            return Some(buf);
                        }
                    }
                }
            }
        }
    }
    None
}

fn persist_pack_icon(inst_dir: &Path, bytes: &[u8], header_ct: Option<&str>) -> Option<String> {
    if bytes.is_empty() || bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let mime = detect_image_mime(bytes, header_ct);
    let ext = image_ext_for_mime(mime);
    let _ = std::fs::create_dir_all(inst_dir);
    for old_ext in ["png", "webp", "jpg", "jpeg", "gif"] {
        let old = inst_dir.join(format!(".conquest-pack-icon.{old_ext}"));
        if old.is_file() {
            let _ = std::fs::remove_file(old);
        }
    }
    let target = inst_dir.join(format!(".conquest-pack-icon.{ext}"));
    if std::fs::write(&target, bytes).is_ok() {
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        return Some(format!("data:{mime};base64,{b64}"));
    }
    None
}

/// Reads the preserved original modpack icon for an instance as a `data:image/...;base64,...` URL.
/// Checks `.conquest-pack-icon.{png,webp,jpg,jpeg,gif}` first, then falls back to `icon.png` / `pack.png`.
pub fn get_instance_pack_icon(storage: &Storage, instance_id: &str) -> AppResult<Option<String>> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let inst_dir = Path::new(&inst.dir_path);
    let candidates = [
        ".conquest-pack-icon.png",
        ".conquest-pack-icon.webp",
        ".conquest-pack-icon.jpg",
        ".conquest-pack-icon.jpeg",
        ".conquest-pack-icon.gif",
        "icon.png",
        "pack.png",
    ];
    for name in candidates {
        let p = inst_dir.join(name);
        if p.is_file() {
            if let Ok(bytes) = std::fs::read(&p) {
                if !bytes.is_empty() && bytes.len() <= 2 * 1024 * 1024 {
                    let mime = detect_image_mime(&bytes, None);
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    return Ok(Some(format!("data:{mime};base64,{b64}")));
                }
            }
        }
    }
    Ok(None)
}

fn normalize_pack_title_key(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn pack_titles_match_closely(query: &str, candidate: &str) -> bool {
    let q = normalize_pack_title_key(query);
    let c = normalize_pack_title_key(candidate);
    if q.len() < 3 || c.len() < 3 {
        return false;
    }
    if q == c || c.starts_with(&q) || q.starts_with(&c) {
        return true;
    }
    let q_words: Vec<&str> = q.split_whitespace().filter(|w| w.len() >= 3).collect();
    if q_words.is_empty() {
        return false;
    }
    let c_words: HashSet<&str> = c.split_whitespace().collect();
    q_words.iter().all(|w| c_words.contains(w))
}

async fn lookup_modpack_catalog_icon(
    client: &reqwest::Client,
    storage: &Storage,
    pack_name: &str,
    preferred_format: Option<&str>,
) -> Option<(Vec<u8>, Option<String>)> {
    let query = pack_name.trim();
    if query.len() < 3 {
        return None;
    }
    let cf_key = storage
        .get_settings()
        .map(|s| s.curseforge_api_key)
        .unwrap_or_default();

    let cf_first = matches!(preferred_format, Some("curseforge"));
    let order = if cf_first {
        ["curseforge", "modrinth"]
    } else {
        ["modrinth", "curseforge"]
    };

    for platform in order {
        let hits = if platform == "curseforge" {
            crate::mods::search_curseforge(client, &cf_key, query, "modpack", None, None, 0, 6)
                .await
                .ok()
                .map(|r| r.hits)
                .unwrap_or_default()
        } else {
            crate::mods::search_modrinth(client, None, query, "modpack", None, None, &[], None, 0, 6)
                .await
                .ok()
                .map(|r| r.hits)
                .unwrap_or_default()
        };

        if let Some(best_url) = hits
            .iter()
            .filter_map(|h| {
                h.icon_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
                    .map(|u| (h.title.as_str(), u))
            })
            .find(|(title, _)| pack_titles_match_closely(query, title))
            .map(|(_, url)| url.to_string())
        {
            if let Some(fetched) = fetch_icon_bytes(client, &best_url).await {
                return Some(fetched);
            }
        }
    }
    None
}

pub async fn resolve_or_backfill_instance_pack_icon(
    client: &reqwest::Client,
    storage: &Storage,
    instance_id: &str,
) -> AppResult<Option<String>> {
    if let Some(disk_icon) = get_instance_pack_icon(storage, instance_id)? {
        return Ok(Some(disk_icon));
    }
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let inst_dir = PathBuf::from(&inst.dir_path);

    for local_name in ["icon.png", "icon.webp", "icon.jpg", "pack.png", "logo.png", "instance.png"] {
        let candidate = inst_dir.join(local_name);
        if candidate.is_file() {
            if let Ok(bytes) = std::fs::read(&candidate) {
                if let Some(data_url) = persist_pack_icon(&inst_dir, &bytes, None) {
                    let _ = storage.set_instance_pack_icon(&inst.id, Some(&data_url));
                    return Ok(Some(data_url));
                }
            }
        }
    }

    if let Some(pi) = inst.pack_icon.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((bytes, ct)) = decode_data_url_image(pi) {
            if let Some(data_url) = persist_pack_icon(&inst_dir, &bytes, ct.as_deref()) {
                return Ok(Some(data_url));
            }
        } else if pi.starts_with("https://") || pi.starts_with("http://") {
            if let Some((bytes, ct)) = fetch_icon_bytes(client, pi).await {
                if let Some(data_url) = persist_pack_icon(&inst_dir, &bytes, ct.as_deref()) {
                    let _ = storage.set_instance_pack_icon(&inst.id, Some(&data_url));
                    return Ok(Some(data_url));
                }
            }
        }
        return Ok(Some(pi.to_string()));
    }

    if let Some(ic) = inst.icon.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((bytes, ct)) = decode_data_url_image(ic) {
            if let Some(data_url) = persist_pack_icon(&inst_dir, &bytes, ct.as_deref()) {
                let _ = storage.set_instance_pack_icon(&inst.id, Some(&data_url));
                return Ok(Some(data_url));
            }
        } else if ic.starts_with("https://") || ic.starts_with("http://") {
            if let Some((bytes, ct)) = fetch_icon_bytes(client, ic).await {
                if let Some(data_url) = persist_pack_icon(&inst_dir, &bytes, ct.as_deref()) {
                    let _ = storage.set_instance_pack_icon(&inst.id, Some(&data_url));
                    return Ok(Some(data_url));
                }
            }
        }
    }

    let has_tracked_cf_or_mr = storage
        .list_tracked_files(&inst.id)
        .map(|list| !list.is_empty())
        .unwrap_or(false);
    let has_mods = std::fs::read_dir(inst_dir.join("mods"))
        .map(|rd| rd.flatten().take(3).count() >= 2)
        .unwrap_or(false);
    if has_tracked_cf_or_mr || has_mods {
        if let Ok(Some((bytes, ct))) =
            tokio::time::timeout(Duration::from_secs(4), lookup_modpack_catalog_icon(client, storage, &inst.name, None)).await
        {
            if let Some(data_url) = persist_pack_icon(&inst_dir, &bytes, ct.as_deref()) {
                let _ = storage.set_instance_pack_icon(&inst.id, Some(&data_url));
                return Ok(Some(data_url));
            }
        }
    }

    Ok(None)
}

fn prune_stale_pack_staging(staging_root: &Path) {
    let Ok(rd) = std::fs::read_dir(staging_root) else {
        return;
    };
    let max_age = Duration::from_secs(24 * 3600);
    for entry in rd.flatten() {
        let path = entry.path();
        let is_old = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age > max_age);
        if is_old {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

fn dir_has_any_files(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file() {
            return true;
        }
        if p.is_dir() && dir_has_any_files(&p) {
            return true;
        }
    }
    false
}

pub async fn import_pack(
    client: &reqwest::Client,
    storage: &Storage,
    zip_path: &Path,
    custom_name: Option<&str>,
    icon_override: Option<String>,
    default_ram_mb: u32,
    default_preset: &str,
    concurrency: usize,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<InstallResult> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    let preview = inspect_pack(zip_path)?;
    let inst_id = new_random_id("inst");
    let inst_name = custom_name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| preview.name.clone());

    let mut original_icon_bytes: Option<(Vec<u8>, Option<String>)> = None;
    let resolved_icon: Option<String> = match icon_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(ov) if ov.starts_with("data:") => {
            if let Some(decoded) = decode_data_url_image(&ov) {
                original_icon_bytes = Some(decoded);
            }
            Some(ov)
        }
        Some(ov) if ov.starts_with("https://") || ov.starts_with("http://") => {
            if let Some((bytes, ct)) = fetch_icon_bytes(client, &ov).await {
                let mime = detect_image_mime(&bytes, ct.as_deref());
                let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                original_icon_bytes = Some((bytes, ct));
                Some(format!("data:{mime};base64,{b64}"))
            } else {
                if let Some(zip_bytes) = extract_pack_icon_bytes(zip_path) {
                    original_icon_bytes = Some((zip_bytes, None));
                }
                Some(ov)
            }
        }
        Some(ov) => Some(ov),
        None => extract_pack_icon_bytes(zip_path).map(|bytes| {
            let mime = detect_image_mime(&bytes, None);
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            original_icon_bytes = Some((bytes, None));
            format!("data:{mime};base64,{b64}")
        }),
    };

    let inst_dir = storage.instances_root().join(&inst_id);
    let staging_root = storage.instances_root().join(".staging");
    prune_stale_pack_staging(&staging_root);
    let pack_key = compute_sha1_file(zip_path)
        .map(|h| h.chars().take(16).collect::<String>())
        .unwrap_or_else(|_| new_random_id("stg"));
    let staging_dir = staging_root.join(&pack_key);

    // Resume from preserved partial modpack staging folder on Retry (skips already-verified mods!)
    if staging_dir.is_dir() {
        if let Some(parent) = inst_dir.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::rename(&staging_dir, &inst_dir);
    }

    let inst = Instance {
        id: inst_id.clone(),
        name: inst_name,
        mc_version: preview.mc_version.clone(),
        loader: preview.loader.clone(),
        loader_version: preview.loader_version.clone(),
        java_path: None,
        ram_mb: default_ram_mb,
        jvm_preset: default_preset.to_string(),
        jvm_args: String::new(),
        quick_play_server: None,
        dir_path: inst_dir.to_string_lossy().to_string(),
        icon: resolved_icon.clone(),
        playtime_seconds: 0,
        last_played: None,
        created_at: Utc::now().to_rfc3339(),
        gpu_preference: None,
        window_width: None,
        window_height: None,
        fullscreen: false,
        pinned: false,
        pack_icon: resolved_icon,
        engine: "java".into(),
    };
    storage.insert_instance(&inst)?;

    if let Some((bytes, ct)) = &original_icon_bytes {
        let _ = persist_pack_icon(&inst_dir, bytes, ct.as_deref());
    }

    let res = match preview.format.as_str() {
        "mrpack" => {
            import_mrpack_contents(
                client,
                storage,
                zip_path,
                &inst,
                concurrency,
                task_id,
                progress,
                cancel.clone(),
            )
            .await
        }
        "curseforge" => {
            let api_key = storage.get_settings()?.curseforge_api_key;
            import_curseforge_contents(
                client,
                &api_key,
                storage,
                zip_path,
                &inst,
                concurrency,
                task_id,
                progress,
                cancel.clone(),
            )
            .await
        }
        "prism" => import_prism_contents(storage, zip_path, &inst, task_id, progress, cancel.clone()),
        "sklauncher" => {
            import_sklauncher_zip_contents(zip_path, &inst, task_id, progress, cancel.clone())
        }
        other => Err(LauncherError::Validation(format!(
            "Unsupported pack format: {other}"
        ))),
    };

    if res.is_err() {
        let _ = storage.delete_instance_row(&inst.id);
        let was_cancelled = matches!(res, Err(LauncherError::Cancelled));
        if was_cancelled {
            let _ = std::fs::remove_dir_all(&inst_dir);
            let _ = std::fs::remove_dir_all(&staging_dir);
        } else if inst_dir.is_dir() && dir_has_any_files(&inst_dir) {
            // Preserve already-downloaded verified mods in `.staging/<pack_hash>` so clicking Retry resumes instantly!
            let _ = std::fs::create_dir_all(&staging_root);
            let _ = std::fs::remove_dir_all(&staging_dir);
            if std::fs::rename(&inst_dir, &staging_dir).is_err() {
                let _ = std::fs::remove_dir_all(&inst_dir);
            }
        } else {
            let _ = std::fs::remove_dir_all(&inst_dir);
        }
        return res;
    }

    // If no icon was saved before extraction, preserve any icon/pack/logo extracted by overrides
    // or fall back to catalog modpack icon lookup by pack name.
    let mut persisted_data_url: Option<String> = None;
    if original_icon_bytes.is_none() {
        for fallback in ["icon.png", "icon.webp", "icon.jpg", "pack.png", "logo.png", "instance.png"] {
            let candidate = inst_dir.join(fallback);
            if candidate.is_file() {
                if let Ok(bytes) = std::fs::read(&candidate) {
                    if let Some(data_url) = persist_pack_icon(&inst_dir, &bytes, None) {
                        persisted_data_url = Some(data_url);
                        break;
                    }
                }
            }
        }
        if persisted_data_url.is_none() {
            if let Ok(Some((bytes, ct))) = tokio::time::timeout(
                Duration::from_secs(5),
                lookup_modpack_catalog_icon(client, storage, &inst.name, Some(preview.format.as_str())),
            )
            .await
            {
                persisted_data_url = persist_pack_icon(&inst_dir, &bytes, ct.as_deref());
            }
        }
        if let Some(data_url) = persisted_data_url {
            let mut updated = inst.clone();
            if updated.icon.as_deref().is_none_or(|s| s.trim().is_empty()) {
                updated.icon = Some(data_url.clone());
            }
            updated.pack_icon = Some(data_url.clone());
            let _ = storage.update_instance(&updated);
            let _ = storage.set_instance_pack_icon(&inst.id, Some(&data_url));
        }
    }

    res
}

struct MultiUrlDownloadItem {
    urls: Vec<String>,
    dest: PathBuf,
    rel_path: String,
    display_name: String,
    sha1: Option<String>,
    sha512: Option<String>,
    file_size: u64,
    source_platform: &'static str,
    project_id: Option<String>,
    version_id: Option<String>,
    blocked_fallback: Option<BlockedMod>,
}

enum MultiUrlItemOutcome {
    Succeeded((TrackedFileRecord, String)),
    Blocked(BlockedMod),
    Failed(Box<(MultiUrlDownloadItem, LauncherError)>),
}

async fn run_multi_url_pass(
    client: &reqwest::Client,
    items: Vec<MultiUrlDownloadItem>,
    concurrency: usize,
    total_overall: usize,
    done: Arc<AtomicUsize>,
    task_id: &str,
    stage: &str,
    base_percent: f64,
    span: f64,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<(
    Vec<(TrackedFileRecord, String)>,
    Vec<BlockedMod>,
    Vec<(MultiUrlDownloadItem, LauncherError)>,
)> {
    let sem = Arc::new(Semaphore::new(concurrency.clamp(1, 24)));
    let mut handles = Vec::with_capacity(items.len());

    for item in items {
        let client = client.clone();
        let sem = sem.clone();
        let done = done.clone();
        let progress = progress.clone();
        let cancel = cancel.clone();
        let task_id = task_id.to_string();
        let stage = stage.to_string();

        handles.push(tokio::spawn(async move {
            if is_cancelled(cancel.as_ref()) {
                return Err(LauncherError::Cancelled);
            }
            let _permit = sem
                .acquire_owned()
                .await
                .map_err(|_| LauncherError::Other("Download semaphore closed".into()))?;
            if is_cancelled(cancel.as_ref()) {
                return Err(LauncherError::Cancelled);
            }

            let mut succeeded_url: Option<String> = None;
            let mut last_err: Option<LauncherError> = None;

            for url in &item.urls {
                match download_file_verified_cancellable(
                    &client,
                    url,
                    &item.dest,
                    item.sha1.as_deref(),
                    item.sha512.as_deref(),
                    None,
                    cancel.as_ref(),
                )
                .await
                {
                    Ok(()) => {
                        succeeded_url = Some(url.clone());
                        break;
                    }
                    Err(LauncherError::Cancelled) => return Err(LauncherError::Cancelled),
                    Err(e) => last_err = Some(e),
                }
            }

            if let Some(url) = succeeded_url {
                let c = done.fetch_add(1, Ordering::Relaxed) + 1;
                if let Some(cb) = &progress {
                    if c == total_overall || c % 4 == 0 || total_overall <= 12 {
                        cb(DownloadProgressEvent {
                            task_id,
                            stage,
                            completed: c,
                            total: total_overall,
                            current_file: item.display_name.clone(),
                            percent: (base_percent
                                + (c as f64 / total_overall.max(1) as f64) * span)
                                .min(100.0),
                        });
                    }
                }
                let real_size = std::fs::metadata(&item.dest)
                    .map(|m| m.len())
                    .unwrap_or(item.file_size);
                Ok(MultiUrlItemOutcome::Succeeded((
                    TrackedFileRecord {
                        instance_id: String::new(),
                        rel_path: item.rel_path,
                        sha1: item.sha1,
                        sha512: item.sha512,
                        file_size: real_size,
                        source_platform: Some(item.source_platform.to_string()),
                        project_id: item.project_id,
                        version_id: item.version_id,
                        download_url: Some(url),
                    },
                    item.display_name,
                )))
            } else if let Some(bm) = item.blocked_fallback {
                let c = done.fetch_add(1, Ordering::Relaxed) + 1;
                if let Some(cb) = &progress {
                    if c == total_overall || c % 4 == 0 || total_overall <= 12 {
                        cb(DownloadProgressEvent {
                            task_id,
                            stage,
                            completed: c,
                            total: total_overall,
                            current_file: item.display_name.clone(),
                            percent: (base_percent
                                + (c as f64 / total_overall.max(1) as f64) * span)
                                .min(100.0),
                        });
                    }
                }
                Ok(MultiUrlItemOutcome::Blocked(bm))
            } else {
                let err = last_err.unwrap_or_else(|| {
                    LauncherError::Other(format!(
                        "Failed to download {} from all mirror URLs",
                        item.display_name
                    ))
                });
                Ok(MultiUrlItemOutcome::Failed(Box::new((item, err))))
            }
        }));
    }

    let mut cancelled = false;
    let mut panic_err: Option<LauncherError> = None;
    let mut succeeded = Vec::new();
    let mut blocked = Vec::new();
    let mut failed = Vec::new();

    for h in handles {
        match h.await {
            Ok(Ok(MultiUrlItemOutcome::Succeeded(pair))) => succeeded.push(pair),
            Ok(Ok(MultiUrlItemOutcome::Blocked(bm))) => blocked.push(bm),
            Ok(Ok(MultiUrlItemOutcome::Failed(boxed))) => failed.push(*boxed),
            Ok(Err(LauncherError::Cancelled)) => cancelled = true,
            Ok(Err(e)) => {
                if panic_err.is_none() {
                    panic_err = Some(e);
                }
            }
            Err(e) => {
                if panic_err.is_none() {
                    panic_err = Some(LauncherError::Other(format!("Download task panicked: {e}")));
                }
            }
        }
    }

    if cancelled || is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    if let Some(e) = panic_err {
        return Err(e);
    }
    Ok((succeeded, blocked, failed))
}

async fn download_multi_url_batch(
    client: &reqwest::Client,
    items: Vec<MultiUrlDownloadItem>,
    concurrency: usize,
    task_id: &str,
    stage: &str,
    base_percent: f64,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<(Vec<(TrackedFileRecord, String)>, Vec<BlockedMod>)> {
    let total = items.len();
    if total == 0 {
        return Ok((vec![], vec![]));
    }
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }

    let done = Arc::new(AtomicUsize::new(0));
    let span = (100.0 - base_percent).max(1.0);

    let (mut succeeded, mut blocked, failed_pass1) = run_multi_url_pass(
        client,
        items,
        concurrency,
        total,
        done.clone(),
        task_id,
        stage,
        base_percent,
        span,
        progress.clone(),
        cancel.clone(),
    )
    .await?;

    if failed_pass1.is_empty() {
        return Ok((succeeded, blocked));
    }

    // Second pass: safe-mode low-concurrency HTTP/1.1 rescue for any files dropped by burst congestion.
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    let rescue_count = failed_pass1.len();
    let rescue_stage = format!("Retrying {rescue_count} file(s) in safe mode");
    if let Some(cb) = &progress {
        let cur_done = done.load(Ordering::Relaxed);
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: rescue_stage.clone(),
            completed: cur_done,
            total,
            current_file: failed_pass1[0].0.display_name.clone(),
            percent: (base_percent + (cur_done as f64 / total.max(1) as f64) * span).min(99.0),
        });
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }

    let rescue_items: Vec<MultiUrlDownloadItem> =
        failed_pass1.into_iter().map(|(item, _)| item).collect();
    let safe_client = http1_fallback_client().unwrap_or(client);
    let (rescued, rescued_blocked, still_failed) = run_multi_url_pass(
        safe_client,
        rescue_items,
        2,
        total,
        done,
        task_id,
        &rescue_stage,
        base_percent,
        span,
        progress,
        cancel,
    )
    .await?;

    succeeded.extend(rescued);
    blocked.extend(rescued_blocked);

    if let Some((item, err)) = still_failed.into_iter().next() {
        return Err(LauncherError::Other(format!(
            "Failed to download {}: {}",
            item.display_name, err
        )));
    }
    Ok((succeeded, blocked))
}

fn should_include_mrpack_client_file(env: Option<&HashMap<String, String>>) -> bool {
    let Some(map) = env else {
        return true;
    };
    match map.get("client").map(|s| s.trim().to_ascii_lowercase()) {
        Some(v) if v == "unsupported" => false,
        _ => true,
    }
}

async fn import_mrpack_contents(
    client: &reqwest::Client,
    storage: &Storage,
    zip_path: &Path,
    inst: &Instance,
    concurrency: usize,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<InstallResult> {
    let inst_dir = Path::new(&inst.dir_path);
    let (root_prefix, idx): (String, MrPackIndex) = {
        let mut arch = ZipArchive::new(std::fs::File::open(zip_path)?)?;
        let (entry_name, text) = find_zip_entry_text(&mut arch, &["modrinth.index.json"])
            .ok_or_else(|| LauncherError::NotFound("modrinth.index.json missing".into()))?;
        (zip_root_prefix(&entry_name), serde_json::from_str(&text)?)
    };

    // Extract overrides/ first, then client-overrides/ so client-overrides wins (supports wrapper root folder!)
    let mut installed = extract_prefixed_zip_dirs(
        zip_path,
        inst_dir,
        &root_prefix,
        &["overrides/", "client-overrides/"],
    )?;
    let mut installed_set: HashSet<String> = installed.iter().cloned().collect();
    let mut blocked = Vec::new();
    let mut items = Vec::new();

    for f in &idx.files {
        if !should_include_mrpack_client_file(f.env.as_ref()) {
            continue;
        }
        let rel_path = normalize_zip_entry_name(&f.path);
        if rel_path.is_empty() {
            continue;
        }
        let dest = safe_join_rel(inst_dir, &rel_path)?;

        let mut urls = Vec::new();
        let mut seen_urls = HashSet::new();
        for raw_u in &f.downloads {
            if let Some(norm_u) = normalize_download_url(raw_u) {
                if seen_urls.insert(norm_u.clone()) {
                    urls.push(norm_u);
                }
            }
        }
        if urls.is_empty() {
            if !dest.is_file() {
                blocked.push(BlockedMod {
                    name: rel_path.clone(),
                    manual_url: "https://modrinth.com".into(),
                    file_name: Path::new(&rel_path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(String::from),
                });
            }
            continue;
        }

        let sha1 = f.hashes.get("sha1").cloned().filter(|s| !s.trim().is_empty());
        let sha512 = f.hashes.get("sha512").cloned().filter(|s| !s.trim().is_empty());

        items.push(MultiUrlDownloadItem {
            urls,
            dest,
            rel_path: rel_path.clone(),
            display_name: rel_path,
            sha1,
            sha512,
            file_size: f.file_size,
            source_platform: "modrinth",
            project_id: None,
            version_id: None,
            blocked_fallback: None,
        });
    }

    if !items.is_empty() {
        let (succeeded, batch_blocked) = download_multi_url_batch(
            client,
            items,
            concurrency,
            task_id,
            &format!("Installing {}", inst.name),
            10.0,
            progress,
            cancel,
        )
        .await?;
        blocked.extend(batch_blocked);
        for (mut rec, display_name) in succeeded {
            rec.instance_id = inst.id.clone();
            storage.upsert_tracked_file(&rec)?;
            if installed_set.insert(display_name.clone()) {
                installed.push(display_name);
            }
        }
    } else if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Installed {}", inst.name),
            completed: 1,
            total: 1,
            current_file: inst.name.clone(),
            percent: 100.0,
        });
    }

    Ok(InstallResult {
        installed_files: installed,
        blocked_mods: blocked,
        instance_id: Some(inst.id.clone()),
    })
}

fn cf_target_subdir(mod_obj: Option<&CfModObj>, file_name: &str) -> &'static str {
    match mod_obj.and_then(|m| m.class_id) {
        Some(6552) => "shaderpacks",
        Some(12) => "resourcepacks",
        Some(6945) => "datapacks",
        Some(6) => "mods",
        _ => {
            if file_name.to_ascii_lowercase().ends_with(".zip") {
                "resourcepacks"
            } else {
                "mods"
            }
        }
    }
}

async fn import_curseforge_contents(
    client: &reqwest::Client,
    api_key: &str,
    storage: &Storage,
    zip_path: &Path,
    inst: &Instance,
    concurrency: usize,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<InstallResult> {
    let inst_dir = Path::new(&inst.dir_path);
    let (root_prefix, mf): (String, CfManifest) = {
        let mut arch = ZipArchive::new(std::fs::File::open(zip_path)?)?;
        let (entry_name, text) = find_zip_entry_text(&mut arch, &["manifest.json"])
            .ok_or_else(|| LauncherError::NotFound("manifest.json missing".into()))?;
        (zip_root_prefix(&entry_name), serde_json::from_str(&text)?)
    };

    let ov_clean = mf.overrides.trim().trim_matches('/').trim_matches('\\');
    let mut installed = if !ov_clean.is_empty() && ov_clean != "." {
        let ov_prefix = format!("{ov_clean}/");
        extract_prefixed_zip_dirs(zip_path, inst_dir, &root_prefix, &[&ov_prefix])?
    } else {
        vec![]
    };
    let mut installed_set: HashSet<String> = installed.iter().cloned().collect();
    let mut blocked = Vec::new();

    if mf.files.is_empty() {
        if let Some(cb) = &progress {
            cb(DownloadProgressEvent {
                task_id: task_id.to_string(),
                stage: format!("Installed {}", inst.name),
                completed: 1,
                total: 1,
                current_file: inst.name.clone(),
                percent: 100.0,
            });
        }
        return Ok(InstallResult {
            installed_files: installed,
            blocked_mods: blocked,
            instance_id: Some(inst.id.clone()),
        });
    }

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Resolving {} CurseForge mods", mf.files.len()),
            completed: 0,
            total: mf.files.len(),
            current_file: inst.name.clone(),
            percent: 10.0,
        });
    }

    // Batch-resolve CurseForge files and mod metadata (works zero-config via api.curse.tools or user API key!)
    let file_ids: Vec<u64> = mf.files.iter().map(|f| f.file_id).collect();
    let mod_ids: Vec<u64> = mf.files.iter().map(|f| f.project_id).collect();
    let (files_res, mods_res) = tokio::join!(
        fetch_curseforge_files_batch(client, api_key, &file_ids),
        fetch_curseforge_mods_batch(client, api_key, &mod_ids),
    );
    let mut files_map: HashMap<u64, CfFileObj> = files_res.unwrap_or_default();
    let mut mods_map: HashMap<u64, CfModObj> = mods_res.unwrap_or_default();

    // Concurrent individual fallback for any files/mods missed by batch endpoints
    use futures_util::StreamExt;
    let missing_refs: Vec<(u64, u64)> = mf
        .files
        .iter()
        .filter(|f| !files_map.contains_key(&f.file_id))
        .map(|f| (f.project_id, f.file_id))
        .collect();
    if !missing_refs.is_empty() {
        let total_missing = missing_refs.len();
        let done_missing = Arc::new(AtomicUsize::new(0));
        let fetched_missing = futures_util::stream::iter(missing_refs)
            .map(|(pid, fid)| {
                let done_ref = done_missing.clone();
                let progress_ref = progress.clone();
                let cancel_ref = cancel.clone();
                let task_id_owned = task_id.to_string();
                async move {
                    if is_cancelled(cancel_ref.as_ref()) {
                        return None;
                    }
                    let res = fetch_curseforge_mod_and_file(client, api_key, pid, fid).await.ok();
                    let done = done_ref.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Some(cb) = &progress_ref {
                        if done == total_missing || done % 4 == 0 {
                            cb(DownloadProgressEvent {
                                task_id: task_id_owned,
                                stage: format!("Resolving CurseForge mods ({done}/{total_missing})"),
                                completed: done,
                                total: total_missing,
                                current_file: format!("project:{pid}"),
                                percent: 15.0 + (done as f64 / total_missing.max(1) as f64) * 15.0,
                            });
                        }
                    }
                    res.map(|(m, f)| (pid, fid, m, f))
                }
            })
            .buffer_unordered(12)
            .collect::<Vec<_>>()
            .await;

        if is_cancelled(cancel.as_ref()) {
            return Err(LauncherError::Cancelled);
        }
        for (pid, fid, m_obj, f_obj) in fetched_missing.into_iter().flatten() {
            files_map.insert(fid, f_obj);
            mods_map.entry(pid).or_insert(m_obj);
        }
    }

    // Batch-resolve Modrinth SHA1 mirrors for CurseForge files missing a direct downloadUrl
    // (rescues opted-out 3rd-party mods common in big packs like Chocolate Edition!)
    let mut modrinth_sha1_urls: HashMap<String, String> = HashMap::new();
    let missing_dl_sha1s: Vec<String> = mf
        .files
        .iter()
        .filter_map(|f| files_map.get(&f.file_id))
        .filter(|fo| fo.download_url.as_deref().map(str::trim).unwrap_or("").is_empty())
        .filter_map(|fo| fo.hashes.iter().find(|h| h.algo == 1).map(|h| h.value.to_ascii_lowercase()))
        .collect();
    if !missing_dl_sha1s.is_empty() {
        let hash_chunks: Vec<Vec<String>> = missing_dl_sha1s.chunks(100).map(|c| c.to_vec()).collect();
        let mr_batches = futures_util::stream::iter(hash_chunks)
            .map(|chunk| async move {
                let resp = client
                    .post("https://api.modrinth.com/v2/version_files")
                    .json(&serde_json::json!({ "hashes": chunk, "algorithm": "sha1" }))
                    .send()
                    .await
                    .ok()?;
                if !resp.status().is_success() {
                    return None;
                }
                resp.json::<HashMap<String, MrVersionObj>>().await.ok()
            })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
        for batch in mr_batches.into_iter().flatten() {
            for (sha, ver) in batch {
                if let Some(url) = ver
                    .files
                    .iter()
                    .find(|fl| fl.primary)
                    .or_else(|| ver.files.first())
                    .and_then(|fl| normalize_download_url(&fl.url))
                {
                    modrinth_sha1_urls.insert(sha.to_ascii_lowercase(), url);
                }
            }
        }
    }

    let mut download_items = Vec::with_capacity(mf.files.len());

    for f in &mf.files {
        if is_cancelled(cancel.as_ref()) {
            return Err(LauncherError::Cancelled);
        }

        let Some(f_obj) = files_map.get(&f.file_id) else {
            blocked.push(BlockedMod {
                name: mods_map
                    .get(&f.project_id)
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| format!("CurseForge Mod #{}", f.project_id)),
                manual_url: format!(
                    "https://www.curseforge.com/projects/{}/files/{}",
                    f.project_id, f.file_id
                ),
                file_name: None,
            });
            continue;
        };

        let m_obj = mods_map.get(&f.project_id);
        let sub = cf_target_subdir(m_obj, &f_obj.file_name);
        let sha1 = f_obj
            .hashes
            .iter()
            .find(|h| h.algo == 1)
            .map(|h| h.value.clone());
        let mut candidate_urls = cf_candidate_download_urls(f_obj);
        if let Some(mr_url) = sha1
            .as_deref()
            .and_then(|h| modrinth_sha1_urls.get(&h.to_ascii_lowercase()))
        {
            if !candidate_urls.iter().any(|u| u == mr_url) {
                candidate_urls.insert(0, mr_url.clone());
            }
        }
        let site = m_obj
            .and_then(|m| m.links.as_ref())
            .and_then(|l| l.website_url.clone())
            .unwrap_or_else(|| format!("https://www.curseforge.com/projects/{}", f.project_id));
        let manual_url = format!("{}/files/{}", site.trim_end_matches('/'), f.file_id);
        let mod_name = m_obj
            .map(|m| m.name.clone())
            .unwrap_or_else(|| format!("CurseForge Mod #{}", f.project_id));

        if candidate_urls.is_empty() {
            blocked.push(BlockedMod {
                name: mod_name,
                manual_url,
                file_name: Some(f_obj.file_name.clone()),
            });
            continue;
        }

        let rel_path = format!("{sub}/{}", f_obj.file_name);
        let dest = safe_join_rel(inst_dir, &rel_path)?;

        download_items.push(MultiUrlDownloadItem {
            urls: candidate_urls,
            dest,
            rel_path,
            display_name: f_obj.file_name.clone(),
            sha1,
            sha512: None,
            file_size: f_obj.file_length,
            source_platform: "curseforge",
            project_id: Some(f.project_id.to_string()),
            version_id: Some(f.file_id.to_string()),
            blocked_fallback: Some(BlockedMod {
                name: mod_name,
                manual_url,
                file_name: Some(f_obj.file_name.clone()),
            }),
        });
    }

    if !download_items.is_empty() {
        let (succeeded, batch_blocked) = download_multi_url_batch(
            client,
            download_items,
            concurrency,
            task_id,
            &format!("Downloading {}", inst.name),
            35.0,
            progress,
            cancel,
        )
        .await?;
        blocked.extend(batch_blocked);
        for (mut rec, display_name) in succeeded {
            rec.instance_id = inst.id.clone();
            storage.upsert_tracked_file(&rec)?;
            if installed_set.insert(display_name.clone()) {
                installed.push(display_name);
            }
        }
    }

    Ok(InstallResult {
        installed_files: installed,
        blocked_mods: blocked,
        instance_id: Some(inst.id.clone()),
    })
}

fn import_prism_contents(
    storage: &Storage,
    zip_path: &Path,
    inst: &Instance,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<InstallResult> {
    let inst_dir = Path::new(&inst.dir_path);
    let mut arch = ZipArchive::new(std::fs::File::open(zip_path)?)?;
    let total = arch.len().max(1);
    let mut extracted = Vec::new();

    for i in 0..arch.len() {
        if is_cancelled(cancel.as_ref()) {
            return Err(LauncherError::Cancelled);
        }
        let mut entry = arch.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = normalize_zip_entry_name(entry.name());
        let mc_rel = if let Some((_before, after)) = raw_name.split_once(".minecraft/") {
            after
        } else if let Some((_before, after)) = raw_name.split_once("minecraft/") {
            after
        } else {
            continue;
        };
        if mc_rel.is_empty() {
            continue;
        }
        let dest = safe_join_rel(inst_dir, mc_rel)?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out_f = std::fs::File::create(&dest)?;
        std::io::copy(&mut entry, &mut out_f)?;
        extracted.push(mc_rel.to_string());

        if let Some(cb) = &progress {
            if i == total - 1 || i % 20 == 0 {
                cb(DownloadProgressEvent {
                    task_id: task_id.to_string(),
                    stage: format!("Extracting Prism pack ({}/{})", i + 1, total),
                    completed: i + 1,
                    total,
                    current_file: mc_rel.to_string(),
                    percent: ((i + 1) as f64 / total as f64) * 100.0,
                });
            }
        }
    }

    // Track extracted mods locally
    let _ = storage;
    Ok(InstallResult {
        installed_files: extracted,
        blocked_mods: vec![],
        instance_id: Some(inst.id.clone()),
    })
}

fn strip_prefix_ignore_ascii_case<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    if input.len() < prefix.len() {
        return None;
    }
    let head = input.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        input.get(prefix.len()..)
    } else {
        None
    }
}

fn extract_prefixed_zip_dirs(
    zip_path: &Path,
    dest_root: &Path,
    root_prefix: &str,
    prefixes: &[&str],
) -> AppResult<Vec<String>> {
    let mut arch = ZipArchive::new(std::fs::File::open(zip_path)?)?;
    let mut extracted = Vec::new();
    let mut seen = HashSet::new();

    // Process each prefix in order so later prefixes (e.g. client-overrides/) override earlier ones.
    for pref in prefixes {
        if pref.is_empty() {
            continue;
        }
        for i in 0..arch.len() {
            let mut entry = arch.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let norm = normalize_zip_entry_name(entry.name());
            let after_root = if root_prefix.is_empty() {
                norm.as_str()
            } else if let Some(rest) = strip_prefix_ignore_ascii_case(&norm, root_prefix) {
                rest
            } else {
                continue;
            };
            if let Some(rel) = strip_prefix_ignore_ascii_case(after_root, pref) {
                let clean_rel = rel.trim_start_matches('/');
                if clean_rel.is_empty() {
                    continue;
                }
                let out_path = safe_join_rel(dest_root, clean_rel)?;
                if let Some(p) = out_path.parent() {
                    std::fs::create_dir_all(p)?;
                }
                let mut out_f = std::fs::File::create(&out_path)?;
                std::io::copy(&mut entry, &mut out_f)?;
                if seen.insert(clean_rel.to_string()) {
                    extracted.push(clean_rel.to_string());
                }
            }
        }
    }
    Ok(extracted)
}

// =========================================================
// Modpack Export (.mrpack, CurseForge .zip, Prism .zip)
// =========================================================

pub async fn export_pack(
    client: &reqwest::Client,
    storage: &Storage,
    instance_id: &str,
    format: &str,
    dest_path: &Path,
) -> AppResult<String> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let tracked = storage.list_tracked_files(instance_id)?;
    let mut tracked_by_path: HashMap<String, TrackedFileRecord> = HashMap::new();
    for tf in tracked {
        tracked_by_path.insert(tf.rel_path.replace('\\', "/"), tf);
    }

    match format.trim().to_ascii_lowercase().as_str() {
        "mrpack" => {
            export_mrpack(client, &inst, &tracked_by_path, dest_path).await?;
        }
        "curseforge" => {
            export_curseforge(&inst, &tracked_by_path, dest_path)?;
        }
        "prism" => {
            export_prism(&inst, dest_path)?;
        }
        other => {
            return Err(LauncherError::Validation(format!(
                "Unsupported export format: {other}"
            )));
        }
    }

    Ok(dest_path.to_string_lossy().to_string())
}

async fn export_mrpack(
    client: &reqwest::Client,
    inst: &Instance,
    tracked_by_path: &HashMap<String, TrackedFileRecord>,
    dest_path: &Path,
) -> AppResult<()> {
    let inst_dir = Path::new(&inst.dir_path);
    let content_files = collect_content_rel_paths(inst_dir)?;

    // Batch-resolve unknown Modrinth files by SHA-1 hash cleanly via Modrinth v2 version_files
    let mut sha1_to_rel: HashMap<String, String> = HashMap::new();
    for (rel, abs) in &content_files {
        if let Some(tf) = tracked_by_path.get(rel) {
            if tf.download_url.is_some() {
                continue;
            }
        }
        if let Ok(h) = compute_sha1_file(abs) {
            sha1_to_rel.insert(h, rel.clone());
        }
    }

    let mut resolved_mr: HashMap<String, MrVersionObj> = HashMap::new();
    if !sha1_to_rel.is_empty() {
        let hashes: Vec<String> = sha1_to_rel.keys().cloned().collect();
        let body = serde_json::json!({
            "hashes": hashes,
            "algorithm": "sha1"
        });
        if let Ok(resp) = client
            .post("https://api.modrinth.com/v2/version_files")
            .json(&body)
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(map) = resp.json::<HashMap<String, MrVersionObj>>().await {
                    resolved_mr = map;
                }
            }
        }
    }

    let mut mr_files: Vec<MrPackFile> = Vec::new();
    let mut overrides_paths: Vec<(String, std::path::PathBuf)> = Vec::new();

    for (rel, abs) in content_files {
        let sha1 = compute_sha1_file(&abs)?;
        let sha512 = compute_sha512_file(&abs)?;
        let size = std::fs::metadata(&abs)?.len();

        let matched_url = tracked_by_path
            .get(&rel)
            .filter(|tf| tf.source_platform.as_deref() == Some("modrinth"))
            .and_then(|tf| tf.download_url.clone())
            .or_else(|| {
                resolved_mr.get(&sha1).and_then(|ver| {
                    ver.files
                        .iter()
                        .find(|f| f.primary)
                        .or_else(|| ver.files.first())
                        .map(|f| f.url.clone())
                })
            });

        if let Some(url) = matched_url {
            mr_files.push(MrPackFile {
                path: rel,
                hashes: HashMap::from([("sha1".into(), sha1), ("sha512".into(), sha512)]),
                env: None,
                downloads: vec![url],
                file_size: size,
            });
        } else {
            overrides_paths.push((rel, abs));
        }
    }

    let mut deps = HashMap::new();
    deps.insert("minecraft".into(), inst.mc_version.clone());
    if let Some(lv) = &inst.loader_version {
        match inst.loader.as_str() {
            "fabric" => {
                deps.insert("fabric-loader".into(), lv.clone());
            }
            "quilt" => {
                deps.insert("quilt-loader".into(), lv.clone());
            }
            "neoforge" => {
                deps.insert("neoforge".into(), lv.clone());
            }
            "forge" => {
                deps.insert("forge".into(), lv.clone());
            }
            _ => {}
        }
    }

    let index = MrPackIndex {
        format_version: 1,
        game: "minecraft".into(),
        version_id: "1.0.0".into(),
        name: inst.name.clone(),
        summary: Some("Exported with Conquest Launcher".into()),
        files: mr_files,
        dependencies: deps,
    };

    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(dest_path)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zip.start_file("modrinth.index.json", opts)?;
    zip.write_all(serde_json::to_string_pretty(&index)?.as_bytes())?;

    for (rel, abs) in overrides_paths {
        write_file_into_zip(&mut zip, &format!("overrides/{rel}"), &abs, opts)?;
    }
    add_dir_into_zip(&mut zip, &inst_dir.join("config"), "overrides/config", opts)?;
    zip.finish()?;
    Ok(())
}

fn export_curseforge(
    inst: &Instance,
    tracked_by_path: &HashMap<String, TrackedFileRecord>,
    dest_path: &Path,
) -> AppResult<()> {
    let inst_dir = Path::new(&inst.dir_path);
    let content_files = collect_content_rel_paths(inst_dir)?;
    let mut manifest_files = Vec::new();
    let mut override_files = Vec::new();

    for (rel, abs) in content_files {
        if let Some(tf) = tracked_by_path.get(&rel) {
            if tf.source_platform.as_deref() == Some("curseforge") {
                if let (Ok(pid), Ok(fid)) = (
                    tf.project_id.as_deref().unwrap_or("").parse::<u64>(),
                    tf.version_id.as_deref().unwrap_or("").parse::<u64>(),
                ) {
                    manifest_files.push(CfManifestFile {
                        project_id: pid,
                        file_id: fid,
                        required: true,
                    });
                    continue;
                }
            }
        }
        override_files.push((rel, abs));
    }

    let mut loaders = Vec::new();
    if let Some(lv) = &inst.loader_version {
        if inst.loader != "vanilla" {
            loaders.push(CfManifestLoader {
                id: format!("{}-{lv}", inst.loader),
                primary: true,
            });
        }
    }

    let mf = CfManifest {
        minecraft: CfManifestMc {
            version: inst.mc_version.clone(),
            mod_loaders: loaders,
        },
        manifest_type: "minecraftModpack".into(),
        manifest_version: 1,
        name: inst.name.clone(),
        version: "1.0.0".into(),
        author: "Conquest Launcher User".into(),
        files: manifest_files,
        overrides: "overrides".into(),
    };

    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(dest_path)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zip.start_file("manifest.json", opts)?;
    zip.write_all(serde_json::to_string_pretty(&mf)?.as_bytes())?;

    for (rel, abs) in override_files {
        write_file_into_zip(&mut zip, &format!("overrides/{rel}"), &abs, opts)?;
    }
    add_dir_into_zip(&mut zip, &inst_dir.join("config"), "overrides/config", opts)?;
    zip.finish()?;
    Ok(())
}

fn export_prism(inst: &Instance, dest_path: &Path) -> AppResult<()> {
    let inst_dir = Path::new(&inst.dir_path);
    let mut components = vec![MmcComponent {
        uid: "net.minecraft".into(),
        version: inst.mc_version.clone(),
        cached_name: Some("Minecraft".into()),
    }];
    if let Some(lv) = &inst.loader_version {
        let uid = match inst.loader.as_str() {
            "fabric" => Some("net.fabricmc.fabric-loader"),
            "quilt" => Some("org.quiltmc.quilt-loader"),
            "neoforge" => Some("net.neoforged"),
            "forge" => Some("net.minecraftforge"),
            _ => None,
        };
        if let Some(u) = uid {
            components.push(MmcComponent {
                uid: u.into(),
                version: lv.clone(),
                cached_name: Some(inst.loader.clone()),
            });
        }
    }

    let mmc = MmcPack {
        format_version: 1,
        components,
    };
    let instance_cfg = format!(
        "[General]\nConfigVersion=1.2\nInstanceType=OneSix\nname={}\nOverrideMemory=true\nMaxMemAlloc={}\n",
        inst.name, inst.ram_mb
    );

    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(dest_path)?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zip.start_file("instance.cfg", opts)?;
    zip.write_all(instance_cfg.as_bytes())?;

    zip.start_file("mmc-pack.json", opts)?;
    zip.write_all(serde_json::to_string_pretty(&mmc)?.as_bytes())?;

    for sub in ["mods", "resourcepacks", "shaderpacks", "config"] {
        add_dir_into_zip(&mut zip, &inst_dir.join(sub), &format!(".minecraft/{sub}"), opts)?;
    }
    if inst_dir.join("options.txt").is_file() {
        write_file_into_zip(
            &mut zip,
            ".minecraft/options.txt",
            &inst_dir.join("options.txt"),
            opts,
        )?;
    }
    zip.finish()?;
    Ok(())
}

fn collect_content_rel_paths(inst_dir: &Path) -> AppResult<Vec<(String, std::path::PathBuf)>> {
    let mut out = Vec::new();
    let seen = HashSet::<String>::new();
    let _ = seen;
    for sub in ["mods", "resourcepacks", "shaderpacks"] {
        let dir = inst_dir.join(sub);
        if !dir.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().to_string();
            if fname.ends_with(".disabled") {
                continue;
            }
            out.push((format!("{sub}/{fname}"), path));
        }
    }
    Ok(out)
}

fn write_file_into_zip(
    zip: &mut ZipWriter<std::fs::File>,
    zip_rel: &str,
    src_path: &Path,
    opts: SimpleFileOptions,
) -> AppResult<()> {
    if !src_path.is_file() {
        return Ok(());
    }
    zip.start_file(zip_rel.replace('\\', "/"), opts)?;
    let bytes = std::fs::read(src_path)?;
    zip.write_all(&bytes)?;
    Ok(())
}

fn add_dir_into_zip(
    zip: &mut ZipWriter<std::fs::File>,
    dir: &Path,
    zip_prefix: &str,
    opts: SimpleFileOptions,
) -> AppResult<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let next_zip = format!("{zip_prefix}/{name}");
        if path.is_dir() {
            add_dir_into_zip(zip, &path, &next_zip, opts)?;
        } else if path.is_file() {
            write_file_into_zip(zip, &next_zip, &path, opts)?;
        }
    }
    Ok(())
}

// =========================================================
// SKLauncher Reader & Importer (.sklauncher/instances.json + zip)
// =========================================================

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkInstancesFile {
    #[serde(default)]
    instances: Vec<SkInstanceJson>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkInstanceJson {
    id: String,
    name: String,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    version_id: String,
    #[serde(default)]
    game_type: String,
    #[serde(default)]
    minecraft_version: String,
    #[serde(default)]
    loader_version: Option<String>,
    #[serde(default)]
    directory: String,
    #[serde(default)]
    last_played: Option<String>,
    #[serde(default)]
    memory_max: Option<u32>,
    #[serde(default)]
    use_dedicated_gpu: Option<bool>,
}

fn resolve_sk_mc_version(raw_mc: &str, version_id: &str) -> String {
    let trimmed = raw_mc.trim();
    if !trimmed.is_empty() && trimmed != "latest-release" && trimmed != "latest-snapshot" {
        return trimmed.to_string();
    }
    if let Some((_, tail)) = version_id.rsplit_once('-') {
        if tail.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return tail.to_string();
        }
    }
    "26.3".to_string()
}

fn resolve_sklauncher_icon(sk_root: &Path, raw_icon: Option<&str>) -> Option<String> {
    let icon = raw_icon?.trim();
    if icon.is_empty() {
        return None;
    }
    if let Some(rel) = icon.strip_prefix("starship-icon://") {
        let clean = rel.trim_start_matches('/');
        let candidates = [
            sk_root.join(clean),
            sk_root.join("instance-icons").join(clean.trim_start_matches("icons/")),
        ];
        for cand in candidates {
            if cand.is_file() {
                if let Ok(bytes) = std::fs::read(&cand) {
                    if !bytes.is_empty() && bytes.len() <= 512 * 1024 {
                        let mime = detect_image_mime(&bytes, None);
                        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                        return Some(format!("data:{mime};base64,{b64}"));
                    }
                }
            }
        }
        return None;
    }
    let lower = icon.to_ascii_lowercase();
    match lower.as_str() {
        "grass" => Some("block:grass_block".into()),
        "dirt" => Some("block:dirt".into()),
        "stone" => Some("block:stone".into()),
        "diamond" | "diamond_block" => Some("block:diamond_block".into()),
        _ => None,
    }
}

pub fn default_sklauncher_dir() -> Option<std::path::PathBuf> {
    dirs::data_dir().map(|d| d.join(".sklauncher"))
}

pub fn scan_sklauncher_instances(
    custom_dir: Option<&Path>,
) -> AppResult<(String, Vec<SklauncherInstancePreview>)> {
    let sk_root = custom_dir
        .map(|p| p.to_path_buf())
        .or_else(default_sklauncher_dir)
        .ok_or_else(|| LauncherError::NotFound("Cannot locate default .sklauncher directory".into()))?;
    let root_str = sk_root.to_string_lossy().to_string();
    let idx_path = sk_root.join("instances.json");
    if !idx_path.is_file() {
        return Ok((root_str, vec![]));
    }
    let raw = std::fs::read_to_string(&idx_path)?;
    let parsed: SkInstancesFile = serde_json::from_str(&raw)?;
    let mut out = Vec::new();
    for entry in parsed.instances {
        let inst_dir = if !entry.directory.trim().is_empty() {
            std::path::PathBuf::from(entry.directory.trim())
        } else {
            sk_root.join("instances").join(&entry.id)
        };
        if !inst_dir.is_dir() {
            continue;
        }
        let mods_dir = inst_dir.join("mods");
        let mod_count = if mods_dir.is_dir() {
            std::fs::read_dir(&mods_dir)
                .ok()
                .map(|rd| {
                    rd.flatten()
                        .filter(|e| {
                            let p = e.path();
                            p.is_file()
                                && p.file_name()
                                    .and_then(|n| n.to_str())
                                    .is_some_and(|n| n.ends_with(".jar") || n.ends_with(".jar.disabled"))
                        })
                        .count()
                })
                .unwrap_or(0)
        } else {
            0
        };
        out.push(SklauncherInstancePreview {
            id: entry.id.clone(),
            name: entry.name.clone(),
            mc_version: resolve_sk_mc_version(&entry.minecraft_version, &entry.version_id),
            loader: ModLoader::from_str_lossy(&entry.game_type).as_str().to_string(),
            loader_version: entry.loader_version.clone(),
            directory: inst_dir.to_string_lossy().to_string(),
            mod_count,
            icon_data_url: resolve_sklauncher_icon(&sk_root, entry.icon.as_deref()),
            memory_max: entry.memory_max,
            use_dedicated_gpu: entry.use_dedicated_gpu.unwrap_or(false),
            last_played: entry.last_played.clone(),
        });
    }
    Ok((root_str, out))
}

fn copy_sk_tree_with_progress(
    src_root: &Path,
    dst_root: &Path,
    rel_prefix: &str,
    copied: &mut Vec<String>,
    cancel: Option<&Arc<AtomicBool>>,
) -> AppResult<()> {
    if !src_root.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(dst_root)?;
    for entry in std::fs::read_dir(src_root)? {
        if is_cancelled(cancel) {
            return Err(LauncherError::Cancelled);
        }
        let entry = entry?;
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".sklauncher" || name == "crash-reports" || name == "logs" {
            continue;
        }
        let next_rel = if rel_prefix.is_empty() {
            name.clone()
        } else {
            format!("{rel_prefix}/{name}")
        };
        let dst = dst_root.join(&name);
        if p.is_dir() {
            copy_sk_tree_with_progress(&p, &dst, &next_rel, copied, cancel)?;
        } else if p.is_file() {
            std::fs::copy(&p, &dst)?;
            copied.push(next_rel);
        }
    }
    Ok(())
}

pub fn import_sklauncher_instance(
    storage: &Storage,
    sk_dir: Option<&Path>,
    instance_id: &str,
    custom_name: Option<&str>,
    default_ram_mb: u32,
    default_preset: &str,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<InstallResult> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    let (_root_str, list) = scan_sklauncher_instances(sk_dir)?;
    let src = list
        .into_iter()
        .find(|i| i.id == instance_id)
        .ok_or_else(|| LauncherError::NotFound(format!("SKlauncher profile '{instance_id}' not found")))?;

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Importing {} from SKLauncher", src.name),
            completed: 0,
            total: 2,
            current_file: src.name.clone(),
            percent: 15.0,
        });
    }

    let new_id = new_random_id("inst");
    let inst_name = custom_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| src.name.clone());
    let dst_dir = storage.instances_root().join(&new_id);
    let inst = Instance {
        id: new_id.clone(),
        name: inst_name,
        mc_version: src.mc_version.clone(),
        loader: src.loader.clone(),
        loader_version: src.loader_version.clone(),
        java_path: None,
        ram_mb: src.memory_max.unwrap_or(default_ram_mb),
        jvm_preset: default_preset.to_string(),
        jvm_args: String::new(),
        quick_play_server: None,
        dir_path: dst_dir.to_string_lossy().to_string(),
        icon: src.icon_data_url.clone(),
        playtime_seconds: 0,
        last_played: None,
        created_at: Utc::now().to_rfc3339(),
        gpu_preference: Some(
            if src.use_dedicated_gpu {
                "high_performance"
            } else {
                "inherit"
            }
            .into(),
        ),
        window_width: None,
        window_height: None,
        fullscreen: false,
        pinned: false,
        pack_icon: src.icon_data_url.clone(),
        engine: "java".into(),
    };
    storage.insert_instance(&inst)?;

    let src_dir = Path::new(&src.directory);
    std::fs::create_dir_all(&dst_dir)?;
    let mut copied = Vec::new();
    let copy_res = (|| -> AppResult<()> {
        for entry in std::fs::read_dir(src_dir)? {
            if is_cancelled(cancel.as_ref()) {
                return Err(LauncherError::Cancelled);
            }
            let entry = entry?;
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if p.is_dir() {
                if matches!(
                    lower.as_str(),
                    "logs"
                        | "crash-reports"
                        | ".sklauncher"
                        | "natives"
                        | "bin"
                        | ".fabric"
                        | ".mixin.out"
                        | "downloads"
                        | "debug"
                        | "cache"
                        | "resourcify-temp"
                        | "server-resource-packs"
                ) {
                    continue;
                }
                copy_sk_tree_with_progress(
                    &p,
                    &dst_dir.join(&name),
                    &name,
                    &mut copied,
                    cancel.as_ref(),
                )?;
            } else if p.is_file() {
                if matches!(
                    lower.as_str(),
                    "debug-profile.json" | "usercache.json" | "realms_persistence.json"
                ) || lower.starts_with("hs_err_pid")
                    || lower.starts_with("replay_pid")
                    || lower.starts_with("win_event")
                {
                    continue;
                }
                std::fs::copy(&p, dst_dir.join(&name))?;
                copied.push(name);
            }
        }
        Ok(())
    })();

    if let Err(err) = copy_res {
        let _ = storage.delete_instance_row(&new_id);
        let _ = std::fs::remove_dir_all(&dst_dir);
        return Err(err);
    }

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: "SKlauncher import complete".into(),
            completed: 2,
            total: 2,
            current_file: inst.name.clone(),
            percent: 100.0,
        });
    }

    Ok(InstallResult {
        installed_files: copied,
        blocked_mods: vec![],
        instance_id: Some(new_id),
    })
}

fn import_sklauncher_zip_contents(
    zip_path: &Path,
    inst: &Instance,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<InstallResult> {
    let inst_dir = Path::new(&inst.dir_path);
    let mut arch = ZipArchive::new(std::fs::File::open(zip_path)?)?;
    let root_prefix = find_zip_entry_text(&mut arch, &["sklauncher-instance.json", "instance.json"])
        .map(|(entry_name, _)| zip_root_prefix(&entry_name))
        .unwrap_or_default();
    let total = arch.len().max(1);
    let mut extracted = Vec::new();

    for i in 0..arch.len() {
        if is_cancelled(cancel.as_ref()) {
            return Err(LauncherError::Cancelled);
        }
        let mut entry = arch.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = normalize_zip_entry_name(entry.name());
        let after_root = if root_prefix.is_empty() {
            raw_name.as_str()
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(&raw_name, &root_prefix) {
            rest
        } else {
            continue;
        };
        if after_root.eq_ignore_ascii_case("sklauncher-instance.json")
            || after_root.eq_ignore_ascii_case("instance.json")
        {
            continue;
        }
        let rel = after_root
            .strip_prefix("minecraft/")
            .or_else(|| after_root.strip_prefix(".minecraft/"))
            .unwrap_or(after_root);
        if rel.is_empty() {
            continue;
        }
        let dest = safe_join_rel(inst_dir, rel)?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out_f = std::fs::File::create(&dest)?;
        std::io::copy(&mut entry, &mut out_f)?;
        extracted.push(rel.to_string());

        if i % 8 == 0 || i + 1 == total {
            if let Some(cb) = &progress {
                cb(DownloadProgressEvent {
                    task_id: task_id.to_string(),
                    stage: format!("Extracting {}", inst.name),
                    completed: i + 1,
                    total,
                    current_file: rel.to_string(),
                    percent: ((i + 1) as f64 / total as f64) * 100.0,
                });
            }
        }
    }

    Ok(InstallResult {
        installed_files: extracted,
        blocked_mods: vec![],
        instance_id: Some(inst.id.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn prism_and_curseforge_pack_export_inspect_and_import_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("conq_pack_test_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let client = crate::downloader::build_http_client().unwrap();

        let inst_id = "inst_src";
        let inst_dir = db.instances_root().join(inst_id);
        let inst = Instance {
            id: inst_id.into(),
            name: "ConquestPackTest".into(),
            mc_version: "1.21.1".into(),
            loader: "fabric".into(),
            loader_version: Some("0.16.10".into()),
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
        std::fs::write(inst_dir.join("mods").join("demo-mod.jar"), b"PK\x03\x04demo").unwrap();
        std::fs::write(inst_dir.join("config").join("conquest.toml"), b"fast = true").unwrap();

        // 1. Export & Inspect Prism .zip + Import
        let prism_zip = tmp.join("out-prism.zip");
        export_pack(&client, &db, inst_id, "prism", &prism_zip)
            .await
            .unwrap();
        let preview_prism = inspect_pack(&prism_zip).unwrap();
        assert_eq!(preview_prism.format, "prism");
        assert_eq!(preview_prism.mc_version, "1.21.1");
        assert_eq!(preview_prism.loader, "fabric");
        assert_eq!(preview_prism.loader_version.as_deref(), Some("0.16.10"));

        let imported = import_pack(
            &client,
            &db,
            &prism_zip,
            Some("Reimported Prism"),
            Some("https://cdn.modrinth.com/data/test/icon.png".into()),
            4096,
            "modpack_g1gc",
            4,
            "t1",
            None,
            None,
        )
        .await
        .unwrap();
        let new_id = imported.instance_id.unwrap();
        let new_inst = db.get_instance(&new_id).unwrap().unwrap();
        assert_eq!(new_inst.name, "Reimported Prism");
        assert_eq!(
            new_inst.icon.as_deref(),
            Some("https://cdn.modrinth.com/data/test/icon.png")
        );
        assert!(Path::new(&new_inst.dir_path)
            .join("mods")
            .join("demo-mod.jar")
            .is_file());
        assert!(Path::new(&new_inst.dir_path)
            .join("config")
            .join("conquest.toml")
            .is_file());

        // 2. Export & Inspect CurseForge .zip
        let cf_zip = tmp.join("out-cf.zip");
        export_pack(&client, &db, inst_id, "curseforge", &cf_zip)
            .await
            .unwrap();
        let preview_cf = inspect_pack(&cf_zip).unwrap();
        assert_eq!(preview_cf.format, "curseforge");
        assert_eq!(preview_cf.loader, "fabric");

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn scans_and_imports_sklauncher_4_instance_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("conq_sk_test_{}", uuid::Uuid::new_v4()));
        let sk_root = tmp.join(".sklauncher");
        let sk_inst = sk_root.join("instances").join("fabulously-optimized");
        std::fs::create_dir_all(sk_inst.join("mods")).unwrap();
        std::fs::create_dir_all(sk_inst.join("config")).unwrap();
        std::fs::create_dir_all(sk_inst.join("defaultconfigs")).unwrap();
        std::fs::create_dir_all(sk_inst.join("kubejs")).unwrap();
        std::fs::create_dir_all(sk_inst.join("logs")).unwrap();
        std::fs::create_dir_all(sk_root.join("icons").join("fabulously-optimized")).unwrap();
        std::fs::write(sk_inst.join("mods").join("sodium.jar"), b"PK\x03\x04").unwrap();
        std::fs::write(sk_inst.join("config").join("sodium.json"), b"{}").unwrap();
        std::fs::write(sk_inst.join("defaultconfigs").join("forge.toml"), b"ok = true").unwrap();
        std::fs::write(sk_inst.join("kubejs").join("init.js"), b"// script").unwrap();
        std::fs::write(sk_inst.join("logs").join("latest.log"), b"ignored").unwrap();
        std::fs::write(sk_inst.join("hs_err_pid123.log"), b"ignored").unwrap();
        std::fs::write(
            sk_root.join("icons").join("fabulously-optimized").join("fo.png"),
            b"\x89PNG\r\n\x1a\nxxxx",
        )
        .unwrap();

        let idx = serde_json::json!({
            "instances": [{
                "id": "fabulously-optimized",
                "name": "Fabulously Optimized",
                "icon": "starship-icon://icons/fabulously-optimized/fo.png",
                "versionId": "fabric-loader-0.19.5-26.3",
                "gameType": "fabric",
                "minecraftVersion": "26.3",
                "loaderVersion": "0.19.5",
                "directory": sk_inst.to_string_lossy().to_string(),
                "memoryMax": 4096,
                "useDedicatedGpu": true
            }]
        });
        std::fs::write(sk_root.join("instances.json"), idx.to_string()).unwrap();

        let (_, found) = scan_sklauncher_instances(Some(&sk_root)).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].mod_count, 1);
        assert!(found[0].icon_data_url.as_deref().unwrap_or("").starts_with("data:image/png;base64,"));

        let db = Storage::open(tmp.join("conquest_db"), 4096, "modpack_g1gc").unwrap();
        let res = import_sklauncher_instance(
            &db,
            Some(&sk_root),
            "fabulously-optimized",
            Some("Imported FO"),
            4096,
            "modpack_g1gc",
            "t_sk",
            None,
            None,
        )
        .unwrap();
        let imported = db.get_instance(res.instance_id.as_deref().unwrap()).unwrap().unwrap();
        assert_eq!(imported.name, "Imported FO");
        assert_eq!(imported.mc_version, "26.3");
        assert_eq!(imported.loader, "fabric");
        assert!(Path::new(&imported.dir_path).join("mods").join("sodium.jar").is_file());
        assert!(Path::new(&imported.dir_path).join("defaultconfigs").join("forge.toml").is_file());
        assert!(Path::new(&imported.dir_path).join("kubejs").join("init.js").is_file());
        assert!(!Path::new(&imported.dir_path).join("logs").join("latest.log").exists());
        assert!(!Path::new(&imported.dir_path).join("hs_err_pid123.log").exists());
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn detect_image_mime_handles_png_webp_jpeg() {
        assert_eq!(
            detect_image_mime(b"\x89PNG\r\n\x1a\nxxxx", None),
            "image/png"
        );
        assert_eq!(
            detect_image_mime(b"RIFF1234WEBPVP8 ", None),
            "image/webp"
        );
        assert_eq!(detect_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0], None), "image/jpeg");
        assert_eq!(
            detect_image_mime(b"unknown", Some("image/webp; charset=utf-8")),
            "image/webp"
        );
    }

    async fn start_mock_file_server(
        routes: HashMap<String, Vec<u8>>,
    ) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let routes = Arc::new(routes);
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let routes = routes.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    if let Some(body) = routes.get(path) {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(body).await;
                    } else {
                        let _ = socket
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    }
                });
            }
        });
        (addr, handle)
    }

    #[tokio::test]
    async fn mrpack_import_wrapper_folder_url_fallback_env_filter_and_pack_icon_persistence() {
        let mod_a_bytes = b"PK\x03\x04mod-a-payload".to_vec();
        let mod_b_bytes = b"PK\x03\x04mod-b-optional".to_vec();
        let mut routes = HashMap::new();
        routes.insert("/mirror/mod%20a.jar".to_string(), mod_a_bytes.clone());
        routes.insert("/ok/mod-b.jar".to_string(), mod_b_bytes.clone());
        let (addr, server_handle) = start_mock_file_server(routes).await;

        let tmp = std::env::temp_dir().join(format!("conq_mrpack_test_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let client = crate::downloader::build_http_client().unwrap();

        let mrpack_path = tmp.join("wrapped-pack.mrpack");
        {
            let f = std::fs::File::create(&mrpack_path).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

            let idx = serde_json::json!({
                "formatVersion": 1,
                "game": "minecraft",
                "versionId": "1.2.0",
                "name": "Wrapped Pack",
                "summary": "Tests wrapper root, fallback mirrors, env filtering, and icon preservation",
                "dependencies": {
                    "minecraft": "1.21.4",
                    "fabric-loader": "0.16.10"
                },
                "files": [
                    {
                        "path": "mods/mod-a.jar",
                        "hashes": {},
                        "downloads": [
                            format!("http://{addr}/missing/404.jar"),
                            format!("http://{addr}/mirror/mod a.jar")
                        ],
                        "fileSize": mod_a_bytes.len()
                    },
                    {
                        "path": "mods/mod-b.jar",
                        "hashes": {},
                        "env": { "client": "optional", "server": "unsupported" },
                        "downloads": [
                            format!("http://{addr}/ok/mod-b.jar")
                        ],
                        "fileSize": mod_b_bytes.len()
                    },
                    {
                        "path": "mods/server-only.jar",
                        "hashes": {},
                        "env": { "client": "unsupported", "server": "required" },
                        "downloads": [
                            format!("http://{addr}/missing/server-only.jar")
                        ],
                        "fileSize": 10
                    }
                ]
            });

            zw.start_file("WrappedRoot/modrinth.index.json", opts).unwrap();
            zw.write_all(idx.to_string().as_bytes()).unwrap();
            zw.start_file("WrappedRoot/overrides/config/base.toml", opts).unwrap();
            zw.write_all(b"mode = \"base\"").unwrap();
            zw.start_file("WrappedRoot/client-overrides/config/base.toml", opts).unwrap();
            zw.write_all(b"mode = \"client\"").unwrap();
            zw.start_file("WrappedRoot/icon.png", opts).unwrap();
            zw.write_all(b"\x89PNG\r\n\x1a\nPACKICONDATA").unwrap();
            zw.finish().unwrap();
        }

        let res = import_pack(
            &client,
            &db,
            &mrpack_path,
            None,
            None,
            4096,
            "modpack_g1gc",
            4,
            "t_mr",
            None,
            None,
        )
        .await
        .unwrap();

        let inst_id = res.instance_id.unwrap();
        let inst = db.get_instance(&inst_id).unwrap().unwrap();
        let inst_dir = Path::new(&inst.dir_path);

        assert_eq!(std::fs::read(inst_dir.join("mods/mod-a.jar")).unwrap(), mod_a_bytes);
        assert_eq!(std::fs::read(inst_dir.join("mods/mod-b.jar")).unwrap(), mod_b_bytes);
        assert!(!inst_dir.join("mods/server-only.jar").exists());
        assert_eq!(
            std::fs::read_to_string(inst_dir.join("config/base.toml")).unwrap(),
            "mode = \"client\""
        );

        // Original modpack icon persisted to .conquest-pack-icon.png and survives user icon change
        assert!(inst_dir.join(".conquest-pack-icon.png").is_file());
        let mut modified = inst.clone();
        modified.icon = Some("block:diamond_block".into());
        db.update_instance(&modified).unwrap();
        let preserved = get_instance_pack_icon(&db, &inst_id).unwrap();
        assert!(preserved
            .as_deref()
            .is_some_and(|u| u.starts_with("data:image/png;base64,")));

        server_handle.abort();
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn mrpack_failed_download_returns_error_and_rolls_back_empty_instance() {
        let (addr, server_handle) = start_mock_file_server(HashMap::new()).await;
        let tmp = std::env::temp_dir().join(format!("conq_mrpack_fail_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let client = crate::downloader::build_http_client().unwrap();

        let mrpack_path = tmp.join("broken.mrpack");
        {
            let f = std::fs::File::create(&mrpack_path).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            let idx = serde_json::json!({
                "formatVersion": 1,
                "game": "minecraft",
                "versionId": "1.0.0",
                "name": "Broken Pack",
                "dependencies": { "minecraft": "1.21.4", "fabric-loader": "0.16.10" },
                "files": [{
                    "path": "mods/broken.jar",
                    "hashes": {},
                    "downloads": [format!("http://{addr}/does-not-exist.jar")],
                    "fileSize": 100
                }]
            });
            zw.start_file("modrinth.index.json", opts).unwrap();
            zw.write_all(idx.to_string().as_bytes()).unwrap();
            zw.finish().unwrap();
        }

        let err = import_pack(
            &client,
            &db,
            &mrpack_path,
            None,
            None,
            4096,
            "modpack_g1gc",
            4,
            "t_fail",
            None,
            None,
        )
        .await;
        assert!(err.is_err());
        assert!(db.list_instances().unwrap().is_empty());

        server_handle.abort();
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    #[ignore = "hits live api.curse.tools and ForgeCDN; run with -- --ignored"]
    async fn live_curseforge_zip_import_zero_config_downloads_real_mod() {
        let tmp = std::env::temp_dir().join(format!("conq_cf_live_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let client = crate::downloader::build_http_client().unwrap();

        let cf_zip = tmp.join("jei-pack.zip");
        {
            let f = std::fs::File::create(&cf_zip).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            let mf = serde_json::json!({
                "minecraft": {
                    "version": "1.20.1",
                    "modLoaders": [{ "id": "forge-47.2.0", "primary": true }]
                },
                "manifestType": "minecraftModpack",
                "manifestVersion": 1,
                "name": "Live CF ZeroConfig Pack",
                "version": "1.0.0",
                "author": "Test",
                "overrides": "overrides",
                "files": [{
                    "projectID": 238222,
                    "fileID": 5101366,
                    "required": true
                }]
            });
            zw.start_file("manifest.json", opts).unwrap();
            zw.write_all(mf.to_string().as_bytes()).unwrap();
            zw.start_file("overrides/config/sample.txt", opts).unwrap();
            zw.write_all(b"hello").unwrap();
            zw.finish().unwrap();
        }

        // Note: curseforge_api_key in db settings is EMPTY!
        let res = import_pack(
            &client,
            &db,
            &cf_zip,
            None,
            None,
            4096,
            "modpack_g1gc",
            4,
            "t_cf_live",
            None,
            None,
        )
        .await
        .unwrap();

        let inst_id = res.instance_id.unwrap();
        let inst = db.get_instance(&inst_id).unwrap().unwrap();
        let inst_dir = Path::new(&inst.dir_path);
        assert!(inst_dir.join("mods/jei-1.20.1-forge-15.3.0.4.jar").is_file());
        assert!(inst_dir.join("config/sample.txt").is_file());
        assert!(res.blocked_mods.is_empty());

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn mrpack_preserves_staging_on_network_error_and_skips_verified_mods_on_retry() {
        use std::sync::atomic::AtomicBool;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let mod_a_bytes = b"verified-mod-a-jar-payload-1234567890".to_vec();
        let mod_b_bytes = b"verified-mod-b-jar-payload-abcdefghij".to_vec();
        let mod_a_sha1 = {
            use sha1::{Digest as _, Sha1};
            hex::encode(Sha1::digest(&mod_a_bytes))
        };
        let mod_b_sha1 = {
            use sha1::{Digest as _, Sha1};
            hex::encode(Sha1::digest(&mod_b_bytes))
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let allow_b = Arc::new(AtomicBool::new(false));
        let mod_a_hits = Arc::new(AtomicUsize::new(0));
        let allow_b_srv = allow_b.clone();
        let mod_a_hits_srv = mod_a_hits.clone();
        let a_srv = mod_a_bytes.clone();
        let b_srv = mod_b_bytes.clone();

        let srv = tokio::spawn(async move {
            for _ in 0..16 {
                let Ok((mut sock, _)) =
                    tokio::time::timeout(Duration::from_secs(5), listener.accept()).await.unwrap_or(Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "done")))
                else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                if first_line.contains("/mod-a.jar") {
                    mod_a_hits_srv.fetch_add(1, Ordering::Relaxed);
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        a_srv.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&a_srv).await;
                } else if first_line.contains("/mod-b.jar") {
                    if allow_b_srv.load(Ordering::Relaxed) {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            b_srv.len()
                        );
                        let _ = sock.write_all(hdr.as_bytes()).await;
                        let _ = sock.write_all(&b_srv).await;
                    } else {
                        let _ = sock
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    }
                }
                let _ = sock.shutdown().await;
            }
        });

        let tmp = std::env::temp_dir().join(format!("conq_stage_resume_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let client = crate::downloader::build_http_client().unwrap();

        let mrpack = tmp.join("resume-test.mrpack");
        {
            let f = std::fs::File::create(&mrpack).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            let idx = serde_json::json!({
                "formatVersion": 1,
                "game": "minecraft",
                "versionId": "1.0.0",
                "name": "Resume Pack",
                "dependencies": { "minecraft": "1.21.1", "fabric-loader": "0.16.10" },
                "files": [
                    {
                        "path": "mods/mod-a.jar",
                        "hashes": { "sha1": mod_a_sha1 },
                        "downloads": [format!("http://{addr}/mod-a.jar")],
                        "fileSize": mod_a_bytes.len()
                    },
                    {
                        "path": "mods/mod-b.jar",
                        "hashes": { "sha1": mod_b_sha1 },
                        "downloads": [format!("http://{addr}/mod-b.jar")],
                        "fileSize": mod_b_bytes.len()
                    }
                ]
            });
            zw.start_file("modrinth.index.json", opts).unwrap();
            zw.write_all(idx.to_string().as_bytes()).unwrap();
            zw.finish().unwrap();
        }

        // Pass 1: mod-a succeeds, mod-b fails (404). Profile must NOT pollute DB, and mod-a must be staged!
        let err1 = import_pack(
            &client,
            &db,
            &mrpack,
            None,
            None,
            4096,
            "modpack_g1gc",
            2,
            "t_stage_1",
            None,
            None,
        )
        .await;
        assert!(err1.is_err());
        assert!(db.list_instances().unwrap().is_empty());
        assert_eq!(mod_a_hits.load(Ordering::Relaxed), 1);

        // Pass 2 (Retry): mod-b becomes reachable; mod-a MUST be reused from staging without re-fetching!
        allow_b.store(true, Ordering::Relaxed);
        let ok2 = import_pack(
            &client,
            &db,
            &mrpack,
            None,
            None,
            4096,
            "modpack_g1gc",
            2,
            "t_stage_2",
            None,
            None,
        )
        .await
        .expect("retry should resume from staging and finish cleanly");

        let inst = db.get_instance(ok2.instance_id.as_deref().unwrap()).unwrap().unwrap();
        let inst_dir = Path::new(&inst.dir_path);
        assert_eq!(std::fs::read(inst_dir.join("mods/mod-a.jar")).unwrap(), mod_a_bytes);
        assert_eq!(std::fs::read(inst_dir.join("mods/mod-b.jar")).unwrap(), mod_b_bytes);
        assert_eq!(
            mod_a_hits.load(Ordering::Relaxed),
            1,
            "mod-a.jar must not be re-downloaded when already verified in staging"
        );

        srv.abort();
        let _ = std::fs::remove_dir_all(tmp);
    }
}
