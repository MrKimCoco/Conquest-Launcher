use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::auth::new_random_id;
use crate::downloader::{
    compute_sha1_file, compute_sha512_file, download_file_verified_cancellable, is_cancelled,
    safe_join_rel, ProgressCallback,
};
use crate::error::{AppResult, LauncherError};
use crate::models::{
    BlockedMod, ContentFileItem, DownloadProgressEvent, InstallResult, MinecraftNewsItem,
    ProjectDetail, ProjectDiscussionItem, ProjectDiscussionsResponse, ProjectGalleryItem,
    ProjectVersionInfo, SearchHit, SearchResponse, TrackedFileRecord,
};
use crate::storage::Storage;

pub struct ApiCache {
    inner: Mutex<HashMap<String, (Instant, serde_json::Value)>>,
}

impl Default for ApiCache {
    fn default() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
        }
    }
}

impl ApiCache {
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let mut map = self.inner.lock().ok()?;
        let now = Instant::now();
        if let Some((expires_at, val)) = map.get(key) {
            if *expires_at > now {
                if let Ok(parsed) = serde_json::from_value::<T>(val.clone()) {
                    return Some(parsed);
                }
            } else {
                map.remove(key);
            }
        }
        None
    }

    pub fn set<T: Serialize>(&self, key: &str, value: &T, ttl_secs: u64) {
        if let Ok(json_val) = serde_json::to_value(value) {
            if let Ok(mut map) = self.inner.lock() {
                let now = Instant::now();
                map.retain(|_, (exp, _)| *exp > now);
                if map.len() >= 96 {
                    if let Some(oldest_key) = map
                        .iter()
                        .min_by_key(|(_, (exp, _))| *exp)
                        .map(|(k, _)| k.clone())
                    {
                        map.remove(&oldest_key);
                    }
                }
                map.insert(
                    key.to_string(),
                    (now + Duration::from_secs(ttl_secs), json_val),
                );
            }
        }
    }

    pub fn clear(&self) {
        if let Ok(mut map) = self.inner.lock() {
            map.clear();
        }
    }
}

pub fn is_retryable_status(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

pub async fn get_json_with_retry<T: DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    attempts: usize,
) -> AppResult<T> {
    let tries = attempts.max(1);
    let mut last_err: Option<LauncherError> = None;

    for idx in 0..tries {
        let active_client = if idx >= 1 {
            crate::downloader::http1_fallback_client().unwrap_or(client)
        } else {
            client
        };
        match active_client.get(url).send().await {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    match resp.json::<T>().await {
                        Ok(parsed) => return Ok(parsed),
                        Err(e) => {
                            last_err = Some(LauncherError::Http(e));
                        }
                    }
                } else if is_retryable_status(status) && idx + 1 < tries {
                    last_err = Some(LauncherError::Other(format!("HTTP {status} from {url}")));
                } else {
                    return Err(resp.error_for_status().unwrap_err().into());
                }
            }
            Err(e) => {
                let retryable =
                    e.is_connect() || e.is_timeout() || e.is_request() || e.is_body() || e.is_decode();
                last_err = Some(LauncherError::Http(e));
                if !retryable || idx + 1 >= tries {
                    return Err(last_err.unwrap());
                }
            }
        }
        if idx + 1 < tries {
            let delay_ms = 250 * (idx as u64 + 1) * (idx as u64 + 1);
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
    }

    Err(last_err.unwrap_or_else(|| LauncherError::Other("Request failed after retries".into())))
}

pub fn content_kind_dir(kind: &str) -> &'static str {
    match kind.trim().to_ascii_lowercase().as_str() {
        "resourcepack" | "resourcepacks" => "resourcepacks",
        "shader" | "shaderpack" | "shaderpacks" => "shaderpacks",
        "datapack" | "datapacks" => "datapacks",
        _ => "mods",
    }
}

pub fn modrinth_type_path(kind: &str) -> &'static str {
    match kind.trim().to_ascii_lowercase().as_str() {
        "modpack" | "modpacks" => "modpack",
        "resourcepack" | "resourcepacks" => "resourcepack",
        "shader" | "shaderpack" | "shaderpacks" => "shader",
        "datapack" | "datapacks" => "datapack",
        _ => "mod",
    }
}

pub fn resolve_content_dir(
    inst_dir: &Path,
    kind: &str,
    world_name: Option<&str>,
) -> AppResult<PathBuf> {
    let sub = content_kind_dir(kind);
    if sub == "datapacks" {
        if let Some(w) = world_name.map(str::trim).filter(|s| !s.is_empty()) {
            let world_dir = safe_join_rel(&inst_dir.join("saves"), w)?;
            return Ok(world_dir.join("datapacks"));
        }
    }
    Ok(inst_dir.join(sub))
}

pub fn content_tracked_prefix(kind: &str, world_name: Option<&str>) -> String {
    let sub = content_kind_dir(kind);
    if sub == "datapacks" {
        if let Some(w) = world_name.map(str::trim).filter(|s| !s.is_empty()) {
            return format!("saves/{w}/datapacks");
        }
    }
    sub.to_string()
}

#[derive(Debug, Default)]
struct LocalContentMeta {
    display_name: Option<String>,
    version: Option<String>,
    author: Option<String>,
    description: Option<String>,
    icon_data_url: Option<String>,
    project_url: Option<String>,
}

fn sanitize_https_url(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| s.starts_with("https://"))
        .map(String::from)
}

fn encode_image_data_url(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 12 || bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let mime = if bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
        "image/png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else {
        return None;
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(format!("data:{mime};base64,{b64}"))
}

fn strip_mc_formatting(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '§' {
            let _ = chars.next();
            continue;
        }
        out.push(c);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_mc_text(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(arr) => arr.iter().map(extract_mc_text).collect::<String>(),
        serde_json::Value::Object(map) => {
            let mut s = map
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if let Some(extra) = map.get("extra") {
                s.push_str(&extract_mc_text(extra));
            }
            s
        }
        _ => String::new(),
    }
}

fn read_zip_entry_bytes(archive: &mut ZipArchive<std::fs::File>, rel_path: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let clean = rel_path.trim().trim_start_matches("./").trim_start_matches('/');
    if clean.is_empty() {
        return None;
    }
    let mut entry = archive.by_name(clean).ok()?;
    if entry.size() > max_bytes as u64 {
        return None;
    }
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn read_zip_entry_text(archive: &mut ZipArchive<std::fs::File>, rel_path: &str) -> Option<String> {
    let bytes = read_zip_entry_bytes(archive, rel_path, 512 * 1024)?;
    String::from_utf8(bytes).ok()
}

fn extract_icon_path_from_json(val: &serde_json::Value) -> Option<String> {
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    } else if let Some(map) = val.as_object() {
        let best = map
            .iter()
            .filter_map(|(k, v)| v.as_str().map(|p| (k.parse::<u32>().unwrap_or(0), p)))
            .max_by_key(|(sz, _)| *sz)
            .map(|(_, p)| p.trim().to_string());
        if best.as_ref().is_some_and(|s| !s.is_empty()) {
            return best;
        }
    }
    None
}

fn extract_manifest_impl_version(archive: &mut ZipArchive<std::fs::File>) -> Option<String> {
    let raw = read_zip_entry_text(archive, "META-INF/MANIFEST.MF")?;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("Implementation-Version:") {
            let v = rest.trim();
            if !v.is_empty() && !v.contains("${") {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn unquote_toml_str(val: &str) -> Option<String> {
    let t = val.trim_start();
    if let Some(rest) = t.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            if c == '"' {
                return Some(out.trim().to_string());
            }
            if c == '\\' {
                match chars.next() {
                    Some('n') | Some('r') | Some('t') => out.push(' '),
                    Some(esc) => out.push(esc),
                    None => break,
                }
            } else {
                out.push(c);
            }
        }
        return None;
    }
    if let Some(rest) = t.strip_prefix('\'') {
        if let Some(end_idx) = rest.find('\'') {
            return Some(rest[..end_idx].trim().to_string());
        }
        return None;
    }
    None
}

fn parse_mods_toml_inner(raw: &str, manifest_ver: Option<&str>) -> (LocalContentMeta, Option<String>) {
    let mut meta = LocalContentMeta::default();
    let mut mod_id: Option<String> = None;
    let mut in_deps = false;
    let mut multiline_key: Option<String> = None;
    let mut multiline_delim: &str = "";
    let mut multiline_buf = String::new();
    let mut logo_path: Option<String> = None;

    for raw_line in raw.trim_start_matches('\u{feff}').lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(key) = multiline_key.as_ref() {
            if let Some(idx) = line.find(multiline_delim) {
                multiline_buf.push_str(&line[..idx]);
                let text = multiline_buf.split_whitespace().collect::<Vec<_>>().join(" ");
                if key == "description" && !text.is_empty() && meta.description.is_none() {
                    meta.description = Some(text);
                }
                multiline_key = None;
                multiline_buf.clear();
            } else {
                multiline_buf.push_str(line);
                multiline_buf.push(' ');
            }
            continue;
        }

        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') {
            in_deps = trimmed.to_ascii_lowercase().contains("dependencies");
            continue;
        }
        if in_deps {
            continue;
        }
        let Some((k, v_raw)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v_raw.trim();
        if val.starts_with("'''") || val.starts_with("\"\"\"") {
            let delim = if val.starts_with("'''") { "'''" } else { "\"\"\"" };
            let after = &val[3..];
            if let Some(end_idx) = after.find(delim) {
                let text = after[..end_idx].split_whitespace().collect::<Vec<_>>().join(" ");
                if key == "description" && !text.is_empty() && meta.description.is_none() {
                    meta.description = Some(text);
                }
            } else {
                multiline_key = Some(key.to_string());
                multiline_delim = delim;
                multiline_buf.clear();
                multiline_buf.push_str(after);
                multiline_buf.push(' ');
            }
            continue;
        }

        let Some(clean) = unquote_toml_str(val) else {
            continue;
        };
        if clean.is_empty() {
            continue;
        }
        match key {
            "modId" if mod_id.is_none() => mod_id = Some(clean),
            "displayName" if meta.display_name.is_none() => meta.display_name = Some(clean),
            "version" if meta.version.is_none() => {
                if clean.contains("${") {
                    if let Some(mv) = manifest_ver {
                        meta.version = Some(mv.to_string());
                    }
                } else {
                    meta.version = Some(clean);
                }
            }
            "authors" if meta.author.is_none() => meta.author = Some(clean),
            "logoFile" if logo_path.is_none() => logo_path = Some(clean),
            "displayURL" if meta.project_url.is_none() => {
                meta.project_url = sanitize_https_url(Some(&clean));
            }
            "description" if meta.description.is_none() => {
                let compact = clean.split_whitespace().collect::<Vec<_>>().join(" ");
                if !compact.is_empty() {
                    meta.description = Some(compact);
                }
            }
            _ => {}
        }
    }

    if let Some(lp) = logo_path {
        // Stash logo path temporarily in icon_data_url only to resolve right inside caller
        meta.icon_data_url = Some(lp);
    }
    (meta, mod_id)
}

fn inspect_local_content_meta(path: &Path, sub: &str) -> LocalContentMeta {
    let mut meta = LocalContentMeta::default();
    if path.is_dir() {
        let mcmeta = path.join("pack.mcmeta");
        if let Ok(raw) = std::fs::read_to_string(&mcmeta) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(desc) = json.get("pack").and_then(|p| p.get("description")) {
                    let clean = strip_mc_formatting(&extract_mc_text(desc));
                    if !clean.is_empty() {
                        meta.description = Some(clean);
                    }
                }
            }
        }
        for icon_name in ["pack.png", "icon.png", "logo.png"] {
            let p = path.join(icon_name);
            if p.is_file() {
                if let Ok(bytes) = std::fs::read(&p) {
                    if let Some(data_url) = encode_image_data_url(&bytes) {
                        meta.icon_data_url = Some(data_url);
                        break;
                    }
                }
            }
        }
        return meta;
    }

    let Ok(file) = std::fs::File::open(path) else {
        return meta;
    };
    let Ok(mut archive) = ZipArchive::new(file) else {
        return meta;
    };

    if sub == "mods" {
        if let Some(raw) = read_zip_entry_text(&mut archive, "fabric.mod.json") {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
                meta.display_name = json
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                meta.version = json
                    .get("version")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.contains("${"))
                    .map(String::from);
                meta.description = json
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
                    .filter(|s| !s.is_empty());
                if let Some(authors) = json.get("authors").and_then(|v| v.as_array()) {
                    let names: Vec<String> = authors
                        .iter()
                        .filter_map(|a| {
                            a.as_str()
                                .map(String::from)
                                .or_else(|| a.get("name").and_then(|n| n.as_str()).map(String::from))
                        })
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !names.is_empty() {
                        meta.author = Some(names.join(", "));
                    }
                }
                if let Some(contact) = json.get("contact") {
                    meta.project_url = sanitize_https_url(contact.get("homepage").and_then(|v| v.as_str()))
                        .or_else(|| sanitize_https_url(contact.get("sources").and_then(|v| v.as_str())));
                }
                if let Some(icon_path) = json.get("icon").and_then(extract_icon_path_from_json) {
                    if let Some(bytes) = read_zip_entry_bytes(&mut archive, &icon_path, 2 * 1024 * 1024) {
                        meta.icon_data_url = encode_image_data_url(&bytes);
                    }
                }
            }
        } else if let Some(raw) = read_zip_entry_text(&mut archive, "quilt.mod.json") {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
                let ql = json.get("quilt_loader");
                meta.version = ql
                    .and_then(|q| q.get("version"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(md) = ql.and_then(|q| q.get("metadata")) {
                    meta.display_name = md
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from);
                    meta.description = md
                        .get("description")
                        .and_then(|v| v.as_str())
                        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
                        .filter(|s| !s.is_empty());
                    if let Some(contribs) = md.get("contributors") {
                        let names: Vec<String> = if let Some(obj) = contribs.as_object() {
                            obj.keys().cloned().collect()
                        } else if let Some(arr) = contribs.as_array() {
                            arr.iter().filter_map(|v| v.as_str().map(String::from)).collect()
                        } else {
                            vec![]
                        };
                        if !names.is_empty() {
                            meta.author = Some(names.join(", "));
                        }
                    }
                    if let Some(contact) = md.get("contact") {
                        meta.project_url =
                            sanitize_https_url(contact.get("homepage").and_then(|v| v.as_str()))
                                .or_else(|| sanitize_https_url(contact.get("sources").and_then(|v| v.as_str())));
                    }
                    if let Some(icon_path) = md.get("icon").and_then(extract_icon_path_from_json) {
                        if let Some(bytes) = read_zip_entry_bytes(&mut archive, &icon_path, 2 * 1024 * 1024) {
                            meta.icon_data_url = encode_image_data_url(&bytes);
                        }
                    }
                }
            }
        } else if let Some(raw) = read_zip_entry_text(&mut archive, "META-INF/neoforge.mods.toml")
            .or_else(|| read_zip_entry_text(&mut archive, "META-INF/mods.toml"))
        {
            let manifest_ver = extract_manifest_impl_version(&mut archive);
            let (parsed, mod_id) = parse_mods_toml_inner(&raw, manifest_ver.as_deref());
            meta.display_name = parsed.display_name;
            meta.version = parsed.version;
            meta.author = parsed.author;
            meta.description = parsed.description;
            meta.project_url = parsed.project_url;
            if let Some(icon_path) = parsed.icon_data_url {
                let rel = icon_path.trim_start_matches('/');
                let mut candidates = vec![rel.to_string(), format!("META-INF/{rel}")];
                if let Some(mid) = mod_id.as_deref().filter(|s| !s.is_empty()) {
                    candidates.push(format!("assets/{mid}/{rel}"));
                    candidates.push(format!("assets/{mid}/textures/{rel}"));
                }
                for cand in candidates {
                    if let Some(bytes) = read_zip_entry_bytes(&mut archive, &cand, 2 * 1024 * 1024) {
                        if let Some(u) = encode_image_data_url(&bytes) {
                            meta.icon_data_url = Some(u);
                            break;
                        }
                    }
                }
            }
            if meta.icon_data_url.is_none() {
                if let Some(mid) = mod_id.as_deref().filter(|s| !s.is_empty()) {
                    for cand in [
                        format!("assets/{mid}/icon.png"),
                        format!("assets/{mid}/logo.png"),
                        format!("assets/{mid}/textures/logo.png"),
                    ] {
                        if let Some(bytes) = read_zip_entry_bytes(&mut archive, &cand, 2 * 1024 * 1024) {
                            if let Some(u) = encode_image_data_url(&bytes) {
                                meta.icon_data_url = Some(u);
                                break;
                            }
                        }
                    }
                }
            }
        } else if let Some(raw) = read_zip_entry_text(&mut archive, "mcmod.info") {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
                let entry = json.as_array().and_then(|arr| arr.first()).unwrap_or(&json);
                meta.display_name = entry
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                meta.version = entry
                    .get("version")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.contains("${"))
                    .map(String::from);
                meta.description = entry
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
                    .filter(|s| !s.is_empty());
                if let Some(authors) = entry.get("authorList").and_then(|v| v.as_array()) {
                    let names: Vec<String> = authors
                        .iter()
                        .filter_map(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect();
                    if !names.is_empty() {
                        meta.author = Some(names.join(", "));
                    }
                }
                meta.project_url = sanitize_https_url(entry.get("url").and_then(|v| v.as_str()));
                if let Some(logo) = entry
                    .get("logoFile")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim_start_matches('/').trim())
                    .filter(|s| !s.is_empty())
                {
                    if let Some(bytes) = read_zip_entry_bytes(&mut archive, logo, 2 * 1024 * 1024) {
                        meta.icon_data_url = encode_image_data_url(&bytes);
                    }
                }
            }
        }

        if meta.icon_data_url.is_none() {
            for fallback_icon in [
                "icon.png",
                "logo.png",
                "pack.png",
                "META-INF/icon.png",
                "META-INF/logo.png",
            ] {
                if let Some(bytes) = read_zip_entry_bytes(&mut archive, fallback_icon, 2 * 1024 * 1024) {
                    if let Some(u) = encode_image_data_url(&bytes) {
                        meta.icon_data_url = Some(u);
                        break;
                    }
                }
            }
        }
        return meta;
    }

    if let Some(raw) = read_zip_entry_text(&mut archive, "pack.mcmeta") {
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(desc) = json.get("pack").and_then(|p| p.get("description")) {
                let clean = strip_mc_formatting(&extract_mc_text(desc));
                if !clean.is_empty() {
                    meta.description = Some(clean);
                }
            }
        }
    }
    for icon_name in ["pack.png", "icon.png", "logo.png"] {
        if let Some(bytes) = read_zip_entry_bytes(&mut archive, icon_name, 2 * 1024 * 1024) {
            if let Some(u) = encode_image_data_url(&bytes) {
                meta.icon_data_url = Some(u);
                break;
            }
        }
    }
    meta
}

fn dir_size_bounded(dir: &Path, depth: usize) -> u64 {
    if depth > 6 {
        return 0;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(ft) = entry.file_type() {
            if ft.is_dir() {
                total = total.saturating_add(dir_size_bounded(&p, depth + 1));
            } else if ft.is_file() {
                total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
            }
        }
    }
    total
}

fn list_instance_content_scan(
    inst_dir: &Path,
    tracked: Vec<TrackedFileRecord>,
    kind: &str,
    world_name: Option<&str>,
) -> AppResult<Vec<ContentFileItem>> {
    let sub = content_kind_dir(kind);
    let target_dir = resolve_content_dir(inst_dir, kind, world_name)?;
    let tracked_prefix = content_tracked_prefix(kind, world_name);
    std::fs::create_dir_all(&target_dir)?;
    let mut tracked_map = std::collections::HashMap::new();
    for tf in tracked {
        tracked_map.insert(tf.rel_path.clone(), tf);
    }

    let mut out = Vec::new();
    for entry in std::fs::read_dir(&target_dir)? {
        let entry = entry?;
        let path = entry.path();
        let is_dir = path.is_dir();
        if !path.is_file() && !(is_dir && sub != "mods") {
            continue;
        }
        let filename = entry.file_name().to_string_lossy().to_string();
        let enabled = !filename.ends_with(".disabled");
        let base_name = filename.trim_end_matches(".disabled");
        let rel_enabled = format!("{tracked_prefix}/{base_name}");
        let size_bytes = if is_dir {
            dir_size_bounded(&path, 0)
        } else {
            entry.metadata().map(|m| m.len()).unwrap_or(0)
        };
        let tf = tracked_map
            .get(&format!("{tracked_prefix}/{filename}"))
            .or_else(|| tracked_map.get(&rel_enabled))
            .or_else(|| tracked_map.get(&format!("{sub}/{base_name}")));

        let local_meta = inspect_local_content_meta(&path, sub);
        let fallback_url = tf
            .filter(|x| x.source_platform.as_deref() == Some("modrinth"))
            .and_then(|x| x.project_id.as_deref())
            .map(|pid| format!("https://modrinth.com/{}/{pid}", modrinth_type_path(sub)));

        out.push(ContentFileItem {
            filename,
            enabled,
            size_bytes,
            sha1: tf.and_then(|x| x.sha1.clone()),
            source_platform: tf.and_then(|x| x.source_platform.clone()),
            project_id: tf.and_then(|x| x.project_id.clone()),
            version_id: tf.and_then(|x| x.version_id.clone()),
            display_name: local_meta.display_name,
            version: local_meta.version,
            author: local_meta.author,
            description: local_meta.description,
            icon_data_url: local_meta.icon_data_url,
            project_url: local_meta.project_url.or(fallback_url),
            is_dir,
            full_path: path.to_string_lossy().to_string(),
        });
    }
    out.sort_by(|a, b| {
        let la = a.display_name.as_deref().unwrap_or(&a.filename).to_lowercase();
        let lb = b.display_name.as_deref().unwrap_or(&b.filename).to_lowercase();
        la.cmp(&lb)
    });
    Ok(out)
}

pub fn list_instance_content_local(
    storage: &Storage,
    instance_id: &str,
    kind: &str,
    world_name: Option<&str>,
) -> AppResult<Vec<ContentFileItem>> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let tracked = storage.list_tracked_files(instance_id)?;
    list_instance_content_scan(Path::new(&inst.dir_path), tracked, kind, world_name)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedVersionLookup {
    project_id: String,
    version_number: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct MrProjectMini {
    id: String,
    slug: String,
    title: String,
    #[serde(default)]
    description: String,
    project_type: String,
    icon_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CfProjectMini {
    name: String,
    summary: String,
    icon_url: Option<String>,
    author: Option<String>,
    website_url: Option<String>,
}

pub async fn list_instance_content_enriched(
    client: &reqwest::Client,
    cache: &ApiCache,
    storage: &Storage,
    instance_id: &str,
    kind: &str,
    world_name: Option<&str>,
) -> AppResult<Vec<ContentFileItem>> {
    let sub = content_kind_dir(kind);
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let cf_api_key = storage
        .get_settings()
        .map(|s| s.curseforge_api_key)
        .unwrap_or_default();
    let tracked = storage.list_tracked_files(instance_id)?;
    let inst_dir_bg = PathBuf::from(&inst.dir_path);
    let kind_bg = kind.to_string();
    let world_bg = world_name.map(String::from);

    let mut items = tokio::task::spawn_blocking(move || -> AppResult<Vec<ContentFileItem>> {
        let list = list_instance_content_scan(&inst_dir_bg, tracked, &kind_bg, world_bg.as_deref())?;
        Ok(list)
    })
    .await
    .map_err(|e| LauncherError::Other(e.to_string()))??;

    // Resolve missing SHA1s using persistent SQLite file_hashes cache (mtime + size)
    let mut to_hash: Vec<(usize, PathBuf, i64, u64)> = Vec::new();
    for (idx, item) in items.iter_mut().enumerate() {
        if item.sha1.is_some() || item.is_dir || item.size_bytes > 100 * 1024 * 1024 {
            continue;
        }
        let mtime = std::fs::metadata(&item.full_path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        if let Some(cached_sha) = storage.get_cached_file_sha1(&item.full_path, mtime, item.size_bytes) {
            item.sha1 = Some(cached_sha);
        } else if to_hash.len() < 250 {
            to_hash.push((idx, PathBuf::from(&item.full_path), mtime, item.size_bytes));
        }
    }
    if !to_hash.is_empty() {
        let computed = tokio::task::spawn_blocking(move || {
            to_hash
                .into_iter()
                .filter_map(|(idx, p, mtime, sz)| {
                    let h = compute_sha1_file(&p).ok()?;
                    Some((idx, p.to_string_lossy().to_string(), mtime, sz, h))
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        for (idx, full_path, mtime, sz, h) in computed {
            storage.put_cached_file_sha1(&full_path, mtime, sz, &h);
            if let Some(item) = items.get_mut(idx) {
                item.sha1 = Some(h);
            }
        }
    }

    // Enrich missing project metadata via Modrinth & CurseForge batch endpoints (backed by SQLite persistent cache)
    let _ = tokio::time::timeout(Duration::from_secs(6), async {
        let mut uncached_hashes = Vec::new();
        for item in &mut items {
            if item.project_id.is_some() {
                continue;
            }
            if let Some(sha1) = item.sha1.as_deref() {
                let ck = format!("mr_vf|{sha1}");
                if let Some(cached) = cache
                    .get::<CachedVersionLookup>(&ck)
                    .or_else(|| storage.cache_get::<CachedVersionLookup>(&ck))
                {
                    cache.set(&ck, &cached, 900);
                    item.project_id = Some(cached.project_id);
                    item.source_platform.get_or_insert_with(|| "modrinth".into());
                    if item.version.is_none() && !cached.version_number.is_empty() {
                        item.version = Some(cached.version_number);
                    }
                } else if uncached_hashes.len() < 250 {
                    uncached_hashes.push(sha1.to_string());
                }
            }
        }

        if !uncached_hashes.is_empty() {
            for hash_chunk in uncached_hashes.chunks(100) {
                if let Ok(resp) = client
                    .post("https://api.modrinth.com/v2/version_files")
                    .json(&serde_json::json!({
                        "hashes": hash_chunk,
                        "algorithm": "sha1"
                    }))
                    .send()
                    .await
                {
                    if resp.status().is_success() {
                        if let Ok(map) = resp.json::<HashMap<String, MrVersionObj>>().await {
                            for item in &mut items {
                                if let Some(sha1) = item.sha1.as_deref() {
                                    if let Some(ver) = map.get(sha1) {
                                        let lookup = CachedVersionLookup {
                                            project_id: ver.project_id.clone(),
                                            version_number: ver.version_number.clone(),
                                        };
                                        let ck = format!("mr_vf|{sha1}");
                                        cache.set(&ck, &lookup, 900);
                                        storage.cache_set(&ck, &lookup, 86_400);
                                        item.project_id = Some(ver.project_id.clone());
                                        item.source_platform.get_or_insert_with(|| "modrinth".into());
                                        if item.version.is_none() && !ver.version_number.is_empty() {
                                            item.version = Some(ver.version_number.clone());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut proj_map: HashMap<String, MrProjectMini> = HashMap::new();
        let mut missing_pids: Vec<String> = Vec::new();
        let mut seen_pids = HashSet::new();
        let mut cf_map: HashMap<u64, CfProjectMini> = HashMap::new();
        let mut missing_cf_ids: Vec<u64> = Vec::new();
        let mut seen_cf_ids = HashSet::new();

        for item in &items {
            if item.source_platform.as_deref() == Some("curseforge") {
                if let Some(cf_id) = item
                    .project_id
                    .as_deref()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                {
                    if seen_cf_ids.insert(cf_id) {
                        let ck = format!("cf_mod_mini|{cf_id}");
                        if let Some(cached) = cache
                            .get::<CfProjectMini>(&ck)
                            .or_else(|| storage.cache_get::<CfProjectMini>(&ck))
                        {
                            cache.set(&ck, &cached, 900);
                            cf_map.insert(cf_id, cached);
                        } else {
                            missing_cf_ids.push(cf_id);
                        }
                    }
                }
                continue;
            }
            if let Some(pid) = item.project_id.as_deref().filter(|s| !s.is_empty()) {
                if !seen_pids.insert(pid.to_string()) {
                    continue;
                }
                let ck = format!("mr_proj_mini|{pid}");
                if let Some(cached) = cache
                    .get::<MrProjectMini>(&ck)
                    .or_else(|| storage.cache_get::<MrProjectMini>(&ck))
                {
                    cache.set(&ck, &cached, 900);
                    proj_map.insert(pid.to_string(), cached);
                } else {
                    missing_pids.push(pid.to_string());
                }
            }
        }

        let mr_fut = async {
            let mut fetched = Vec::new();
            for pid_chunk in missing_pids.chunks(100) {
                if let Ok(ids_json) = serde_json::to_string(&pid_chunk) {
                    let url = format!(
                        "https://api.modrinth.com/v2/projects?ids={}",
                        urlencoding::encode(&ids_json)
                    );
                    if let Ok(list) = get_json_with_retry::<Vec<MrProjectMini>>(client, &url, 2).await {
                        fetched.extend(list);
                    }
                }
            }
            fetched
        };
        let cf_fut = async {
            if missing_cf_ids.is_empty() {
                HashMap::new()
            } else {
                fetch_curseforge_mods_batch(client, &cf_api_key, &missing_cf_ids)
                    .await
                    .unwrap_or_default()
            }
        };
        let (mr_list, cf_mods) = tokio::join!(mr_fut, cf_fut);

        for proj in mr_list {
            let ck = format!("mr_proj_mini|{}", proj.id);
            cache.set(&ck, &proj, 900);
            storage.cache_set(&ck, &proj, 86_400);
            proj_map.insert(proj.id.clone(), proj);
        }

        for (cf_id, m) in cf_mods {
            let author = if m.authors.is_empty() {
                None
            } else {
                Some(
                    m.authors
                        .iter()
                        .map(|a| a.name.trim())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(", "),
                )
                .filter(|s| !s.is_empty())
            };
            let mini = CfProjectMini {
                name: m.name.trim().to_string(),
                summary: m.summary.trim().to_string(),
                icon_url: m
                    .logo
                    .and_then(|l| l.url)
                    .map(|u| u.trim().to_string())
                    .filter(|u| !u.is_empty()),
                author,
                website_url: m
                    .links
                    .and_then(|l| l.website_url)
                    .and_then(|u| sanitize_https_url(Some(&u))),
            };
            let ck = format!("cf_mod_mini|{cf_id}");
            cache.set(&ck, &mini, 900);
            storage.cache_set(&ck, &mini, 86_400);
            cf_map.insert(cf_id, mini);
        }

        for item in &mut items {
            if item.source_platform.as_deref() == Some("curseforge") {
                if let Some(cf_id) = item
                    .project_id
                    .as_deref()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                {
                    if let Some(cf) = cf_map.get(&cf_id) {
                        if item.display_name.as_deref().is_none_or(|s| s.is_empty()) && !cf.name.is_empty() {
                            item.display_name = Some(cf.name.clone());
                        }
                        if item.author.as_deref().is_none_or(|s| s.is_empty()) {
                            item.author = cf.author.clone();
                        }
                        if cf.icon_url.as_deref().is_some_and(|s| !s.is_empty()) {
                            item.icon_data_url = cf.icon_url.clone();
                        }
                        if item.description.as_deref().is_none_or(|s| s.is_empty()) && !cf.summary.is_empty() {
                            item.description = Some(cf.summary.clone());
                        }
                        if item.project_url.is_none() {
                            item.project_url = cf
                                .website_url
                                .clone()
                                .or_else(|| Some(format!("https://www.curseforge.com/projects/{cf_id}")));
                        }
                    } else if item.project_url.is_none() {
                        item.project_url = Some(format!("https://www.curseforge.com/projects/{cf_id}"));
                    }
                }
                continue;
            }
            if let Some(pid) = item.project_id.as_deref() {
                if let Some(proj) = proj_map.get(pid) {
                    if item.display_name.as_deref().is_none_or(|s| s.is_empty()) {
                        item.display_name = Some(proj.title.clone());
                    }
                    if proj.icon_url.as_deref().is_some_and(|s| !s.is_empty()) {
                        item.icon_data_url = proj.icon_url.clone();
                    }
                    if item.description.as_deref().is_none_or(|s| s.is_empty()) && !proj.description.is_empty() {
                        item.description = Some(proj.description.clone());
                    }
                    item.project_url = Some(format!(
                        "https://modrinth.com/{}/{}",
                        modrinth_type_path(&proj.project_type),
                        proj.slug
                    ));
                } else if item.project_url.is_none() && item.source_platform.as_deref() == Some("modrinth") {
                    item.project_url = Some(format!(
                        "https://modrinth.com/{}/{}",
                        modrinth_type_path(sub),
                        pid
                    ));
                }
            }
        }
    })
    .await;

    Ok(items)
}

pub fn toggle_content_file(
    storage: &Storage,
    instance_id: &str,
    kind: &str,
    world_name: Option<&str>,
    filename: &str,
) -> AppResult<String> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let base_dir = resolve_content_dir(Path::new(&inst.dir_path), kind, world_name)?;
    let src = safe_join_rel(&base_dir, filename)?;
    if !src.exists() {
        return Err(LauncherError::NotFound(format!("Item not found: {filename}")));
    }
    let next_name = if let Some(stripped) = filename.strip_suffix(".disabled") {
        stripped.to_string()
    } else {
        format!("{filename}.disabled")
    };
    let dst = safe_join_rel(&base_dir, &next_name)?;
    std::fs::rename(src, dst)?;
    Ok(next_name)
}

pub fn delete_content_file(
    storage: &Storage,
    instance_id: &str,
    kind: &str,
    world_name: Option<&str>,
    filename: &str,
) -> AppResult<()> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let base_dir = resolve_content_dir(Path::new(&inst.dir_path), kind, world_name)?;
    let prefix = content_tracked_prefix(kind, world_name);
    let target = safe_join_rel(&base_dir, filename)?;
    if target.is_dir() {
        std::fs::remove_dir_all(target)?;
    } else if target.is_file() {
        std::fs::remove_file(target)?;
    }
    let _ = storage.remove_tracked_file(instance_id, &format!("{prefix}/{filename}"));
    let _ = storage.remove_tracked_file(
        instance_id,
        &format!("{prefix}/{}", filename.trim_end_matches(".disabled")),
    );
    Ok(())
}

fn copy_dir_recursive_bounded(src: &Path, dst: &Path, depth: usize) -> AppResult<()> {
    if depth > 10 {
        return Ok(());
    }
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        let out = dst.join(entry.file_name());
        let ft = entry.file_type()?;
        if ft.is_dir() {
            copy_dir_recursive_bounded(&p, &out, depth + 1)?;
        } else if ft.is_file() {
            std::fs::copy(&p, &out)?;
        }
    }
    Ok(())
}

pub fn import_dropped_content_files(
    storage: &Storage,
    instance_id: &str,
    kind: &str,
    world_name: Option<&str>,
    paths: &[String],
) -> AppResult<Vec<String>> {
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let sub = content_kind_dir(kind);
    let target_dir = resolve_content_dir(Path::new(&inst.dir_path), kind, world_name)?;
    std::fs::create_dir_all(&target_dir)?;

    let mut copied = Vec::new();
    for raw_path in paths {
        let src = Path::new(raw_path.trim());
        if !src.exists() {
            continue;
        }
        let Some(fname) = src.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = fname.to_ascii_lowercase();
        let allowed = if src.is_dir() {
            sub != "mods"
        } else if sub == "mods" {
            lower.ends_with(".jar") || lower.ends_with(".jar.disabled")
        } else {
            lower.ends_with(".zip") || lower.ends_with(".zip.disabled")
        };
        if !allowed {
            continue;
        }
        let dst = safe_join_rel(&target_dir, fname)?;
        if src == dst {
            continue;
        }
        if src.is_dir() {
            copy_dir_recursive_bounded(src, &dst, 0)?;
        } else {
            std::fs::copy(src, &dst)?;
        }
        copied.push(fname.to_string());
    }
    Ok(copied)
}

// =========================================================
// Modrinth v2 API
// =========================================================

#[derive(Debug, Deserialize)]
struct MrSearchResp {
    total_hits: u64,
    hits: Vec<MrSearchHit>,
}

#[derive(Debug, Deserialize)]
struct MrSearchHit {
    project_id: String,
    slug: String,
    title: String,
    description: String,
    author: String,
    icon_url: Option<String>,
    #[serde(default)]
    featured_gallery: Option<String>,
    #[serde(default)]
    gallery: Vec<String>,
    #[serde(default)]
    color: Option<u32>,
    downloads: u64,
    project_type: String,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    display_categories: Vec<String>,
    #[serde(default)]
    latest_version: Option<String>,
}

fn mr_hit_to_search_hit(h: MrSearchHit) -> SearchHit {
    let banner_url = h
        .featured_gallery
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            h.gallery
                .into_iter()
                .map(|s| s.trim().to_string())
                .find(|s| !s.is_empty())
        });
    let theme_color = h
        .color
        .filter(|&c| c > 0)
        .map(|c| format!("#{:06x}", c & 0x00FF_FFFF));
    SearchHit {
        platform: "modrinth".into(),
        id: h.project_id,
        slug: h.slug,
        title: h.title,
        description: h.description,
        author: h.author,
        icon_url: h.icon_url,
        banner_url,
        theme_color,
        downloads: h.downloads,
        project_type: h.project_type,
        categories: h.categories,
        display_categories: h.display_categories,
        latest_version: h.latest_version,
    }
}

#[derive(Debug, Deserialize)]
pub struct MrVersionObj {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub version_number: String,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub date_published: String,
    #[serde(default)]
    pub changelog: Option<String>,
    #[serde(default)]
    pub files: Vec<MrFileObj>,
    #[serde(default)]
    pub dependencies: Vec<MrDependencyObj>,
}

#[derive(Debug, Deserialize)]
pub struct MrFileObj {
    pub hashes: Option<MrHashes>,
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Deserialize)]
pub struct MrHashes {
    pub sha1: Option<String>,
    pub sha512: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct MrDependencyObj {
    pub version_id: Option<String>,
    pub project_id: Option<String>,
    pub dependency_type: String,
}

pub async fn search_modrinth(
    client: &reqwest::Client,
    cache: Option<&ApiCache>,
    query: &str,
    project_type: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    categories: &[String],
    sort: Option<&str>,
    offset: u32,
    limit: u32,
) -> AppResult<SearchResponse> {
    let pt_norm = match project_type.trim().to_ascii_lowercase().as_str() {
        "modpack" => "modpack",
        "resourcepack" => "resourcepack",
        "shader" | "shaderpack" => "shader",
        "datapack" => "datapack",
        _ => "mod",
    };
    let index = match sort.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("relevance") => "relevance",
        Some("follows") => "follows",
        Some("newest") => "newest",
        Some("updated") => "updated",
        _ => "downloads",
    };

    let mut clean_cats: Vec<String> = categories
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    clean_cats.sort();
    clean_cats.dedup();

    let mc_trim = mc_version.map(|s| s.trim()).filter(|s| !s.is_empty());
    let loader_norm = loader
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "vanilla");

    let cache_key = format!(
        "mr_search|{}|{}|{}|{}|{}|{}|{}|{}",
        pt_norm,
        index,
        query.trim(),
        mc_trim.unwrap_or(""),
        loader_norm.as_deref().unwrap_or(""),
        clean_cats.join(","),
        offset,
        limit.clamp(1, 50)
    );
    if let Some(c) = cache {
        if let Some(hit) = c.get::<SearchResponse>(&cache_key) {
            return Ok(hit);
        }
    }

    let mut facets: Vec<Vec<String>> = vec![vec![format!("project_type:{pt_norm}")]];
    if let Some(mc) = mc_trim {
        facets.push(vec![format!("versions:{mc}")]);
    }
    if pt_norm == "mod" || pt_norm == "modpack" {
        if let Some(ld) = &loader_norm {
            facets.push(vec![format!("categories:{ld}")]);
        }
    }
    for cat in &clean_cats {
        facets.push(vec![format!("categories:{cat}")]);
    }

    let facets_json = serde_json::to_string(&facets)?;
    let url = format!(
        "https://api.modrinth.com/v2/search?query={}&facets={}&index={index}&offset={offset}&limit={}",
        urlencoding::encode(query.trim()),
        urlencoding::encode(&facets_json),
        limit.clamp(1, 50)
    );

    let parsed: MrSearchResp = get_json_with_retry(client, &url, 3).await?;
    let resp = SearchResponse {
        total_hits: parsed.total_hits,
        hits: parsed.hits.into_iter().map(mr_hit_to_search_hit).collect(),
    };
    if let Some(c) = cache {
        c.set(&cache_key, &resp, 180);
    }
    Ok(resp)
}

pub async fn get_modrinth_versions(
    client: &reqwest::Client,
    cache: Option<&ApiCache>,
    project_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
) -> AppResult<Vec<ProjectVersionInfo>> {
    let mc_trim = mc_version.map(|s| s.trim()).filter(|s| !s.is_empty());
    let loader_norm = loader
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "vanilla");

    let cache_key = format!(
        "mr_versions|{}|{}|{}",
        project_id,
        mc_trim.unwrap_or(""),
        loader_norm.as_deref().unwrap_or("")
    );
    if let Some(c) = cache {
        if let Some(cached) = c.get::<Vec<ProjectVersionInfo>>(&cache_key) {
            return Ok(cached);
        }
    }

    let mut query_parts = Vec::new();
    if let Some(mc) = mc_trim {
        query_parts.push(format!(
            "game_versions={}",
            urlencoding::encode(&serde_json::to_string(&vec![mc])?)
        ));
    }
    if let Some(ld) = &loader_norm {
        query_parts.push(format!(
            "loaders={}",
            urlencoding::encode(&serde_json::to_string(&vec![ld])?)
        ));
    }

    let qs = if query_parts.is_empty() {
        String::new()
    } else {
        format!("?{}", query_parts.join("&"))
    };
    let url = format!(
        "https://api.modrinth.com/v2/project/{}/version{qs}",
        urlencoding::encode(project_id)
    );
    let versions: Vec<MrVersionObj> = get_json_with_retry(client, &url, 3).await?;

    let mapped: Vec<ProjectVersionInfo> = versions
        .into_iter()
        .filter_map(|v| {
            let primary = v
                .files
                .iter()
                .find(|f| f.primary)
                .or_else(|| v.files.first())?;
            Some(ProjectVersionInfo {
                platform: "modrinth".into(),
                id: v.id,
                name: v.name,
                version_number: v.version_number,
                game_versions: v.game_versions,
                loaders: v.loaders,
                date_published: v.date_published,
                file_name: primary.filename.clone(),
                file_size: primary.size,
                download_url: Some(primary.url.clone()),
                manual_url: None,
                changelog: v.changelog,
            })
        })
        .collect();

    if let Some(c) = cache {
        c.set(&cache_key, &mapped, 180);
    }
    Ok(mapped)
}

pub async fn install_modrinth_version(
    client: &reqwest::Client,
    storage: &Storage,
    instance_id: &str,
    version_id: &str,
    kind: &str,
    world_name: Option<&str>,
    install_deps: bool,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<InstallResult> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let sub = content_kind_dir(kind);
    let inst_dir = Path::new(&inst.dir_path).to_path_buf();
    let target_dir = resolve_content_dir(&inst_dir, kind, world_name)?;
    let tracked_prefix = content_tracked_prefix(kind, world_name);
    std::fs::create_dir_all(&target_dir)?;

    let mut visited_projects: HashSet<String> = HashSet::new();
    let mut visited_versions: HashSet<String> = HashSet::new();
    let mut queue = vec![version_id.to_string()];
    let mut installed = Vec::new();

    while let Some(vid) = queue.pop() {
        if is_cancelled(cancel.as_ref()) {
            return Err(LauncherError::Cancelled);
        }
        if !visited_versions.insert(vid.clone()) {
            continue;
        }
        let url = format!("https://api.modrinth.com/v2/version/{}", urlencoding::encode(&vid));
        let ver: MrVersionObj = client.get(url).send().await?.error_for_status()?.json().await?;
        visited_projects.insert(ver.project_id.clone());

        let file_obj = ver
            .files
            .iter()
            .find(|f| f.primary)
            .or_else(|| ver.files.first())
            .ok_or_else(|| LauncherError::NotFound("No downloadable file on Modrinth version".into()))?;

        let rel_path = format!("{tracked_prefix}/{}", file_obj.filename);
        let dest = safe_join_rel(&target_dir, &file_obj.filename)?;
        let sha1 = file_obj.hashes.as_ref().and_then(|h| h.sha1.as_deref());
        let sha512 = file_obj.hashes.as_ref().and_then(|h| h.sha512.as_deref());
        download_file_verified_cancellable(
            client,
            &file_obj.url,
            &dest,
            sha1,
            sha512,
            None,
            cancel.as_ref(),
        )
        .await?;

        let real_sha1 = compute_sha1_file(&dest)?;
        let real_sha512 = compute_sha512_file(&dest)?;
        let size = std::fs::metadata(&dest)?.len();

        storage.upsert_tracked_file(&TrackedFileRecord {
            instance_id: instance_id.to_string(),
            rel_path: rel_path.clone(),
            sha1: Some(real_sha1),
            sha512: Some(real_sha512),
            file_size: size,
            source_platform: Some("modrinth".into()),
            project_id: Some(ver.project_id.clone()),
            version_id: Some(ver.id.clone()),
            download_url: Some(file_obj.url.clone()),
        })?;
        installed.push(file_obj.filename.clone());

        if install_deps && sub == "mods" {
            for dep in ver.dependencies {
                if dep.dependency_type != "required" {
                    continue;
                }
                if let Some(dep_vid) = dep.version_id {
                    if !visited_versions.contains(&dep_vid) {
                        queue.push(dep_vid);
                    }
                } else if let Some(dep_pid) = dep.project_id {
                    if !visited_projects.insert(dep_pid.clone()) {
                        continue;
                    }
                    let compatible = get_modrinth_versions(
                        client,
                        None,
                        &dep_pid,
                        Some(&inst.mc_version),
                        Some(&inst.loader),
                    )
                    .await?;
                    if let Some(best) = compatible.first() {
                        queue.push(best.id.clone());
                    }
                }
            }
        }
    }

    Ok(InstallResult {
        installed_files: installed,
        blocked_mods: vec![],
        instance_id: Some(instance_id.to_string()),
    })
}

// =========================================================
// CurseForge v1 API
// =========================================================

#[derive(Debug, Deserialize)]
struct CfSearchResp {
    data: Vec<CfModObj>,
    pagination: Option<CfPagination>,
}

#[derive(Debug, Deserialize)]
struct CfPagination {
    #[serde(rename = "totalCount")]
    total_count: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct CfModObj {
    pub id: u64,
    pub slug: String,
    pub name: String,
    pub summary: String,
    #[serde(rename = "downloadCount")]
    pub download_count: u64,
    #[serde(default, rename = "classId")]
    pub class_id: Option<u32>,
    #[serde(default, rename = "dateModified")]
    pub date_modified: Option<String>,
    pub logo: Option<CfLogo>,
    #[serde(default)]
    pub authors: Vec<CfAuthor>,
    #[serde(default)]
    pub categories: Vec<CfCategory>,
    pub links: Option<CfLinks>,
    #[serde(default)]
    pub screenshots: Vec<CfScreenshot>,
}

#[derive(Debug, Deserialize)]
pub struct CfScreenshot {
    pub url: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CfLogo {
    pub url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CfAuthor {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct CfCategory {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct CfLinks {
    #[serde(rename = "websiteUrl")]
    pub website_url: Option<String>,
    #[serde(rename = "wikiUrl")]
    pub wiki_url: Option<String>,
    #[serde(rename = "issuesUrl")]
    pub issues_url: Option<String>,
    #[serde(rename = "sourceUrl")]
    pub source_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CfFilesResp {
    data: Vec<CfFileObj>,
}

#[derive(Debug, Deserialize)]
struct CfSingleFileResp {
    data: CfFileObj,
}

#[derive(Debug, Deserialize)]
struct CfSingleModResp {
    data: CfModObj,
}

#[derive(Debug, Deserialize)]
pub struct CfFileObj {
    pub id: u64,
    #[serde(rename = "modId")]
    pub mod_id: u64,
    #[serde(rename = "displayName")]
    pub display_name: String,
    #[serde(rename = "fileName")]
    pub file_name: String,
    #[serde(rename = "fileDate")]
    pub file_date: String,
    #[serde(rename = "fileLength")]
    pub file_length: u64,
    #[serde(rename = "downloadUrl")]
    pub download_url: Option<String>,
    #[serde(default)]
    pub hashes: Vec<CfHashObj>,
    #[serde(default, rename = "gameVersions")]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<CfDepObj>,
}

#[derive(Debug, Deserialize)]
pub struct CfHashObj {
    pub value: String,
    pub algo: u32, // 1 = sha1, 2 = md5
}

#[derive(Debug, Deserialize)]
pub struct CfDepObj {
    #[serde(rename = "modId")]
    pub mod_id: u64,
    #[serde(rename = "relationType")]
    pub relation_type: u32, // 3 = RequiredDependency
}

fn cf_class_id(project_type: &str) -> u32 {
    match project_type.trim().to_ascii_lowercase().as_str() {
        "modpack" | "modpacks" => 4471,
        "resourcepack" | "resourcepacks" => 12,
        "shader" | "shaderpack" | "shaderpacks" => 6552,
        "datapack" | "datapacks" => 6945,
        "world" | "worlds" => 17,
        _ => 6, // Mods
    }
}

fn cf_loader_type(loader: Option<&str>) -> Option<u32> {
    match loader.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("forge") => Some(1),
        Some("fabric") => Some(4),
        Some("quilt") => Some(5),
        Some("neoforge") => Some(6),
        _ => None,
    }
}

/// Resolves CurseForge API base URL and required HTTP headers.
/// - Non-empty user `api_key`: official `https://api.curseforge.com/v1` with `x-api-key`.
/// - Empty `api_key`: built-in zero-config public proxy `https://api.curse.tools/v1`
///   with `User-Agent: ConquestLauncher/2.4`.
pub(crate) fn cf_api_base_and_headers(api_key: &str) -> (&'static str, Vec<(&'static str, String)>) {
    let trimmed = api_key.trim();
    if !trimmed.is_empty() {
        (
            "https://api.curseforge.com/v1",
            vec![
                ("x-api-key", trimmed.to_string()),
                ("Accept", "application/json".to_string()),
            ],
        )
    } else {
        (
            "https://api.curse.tools/v1",
            vec![
                ("User-Agent", "ConquestLauncher/2.4".to_string()),
                ("Accept", "application/json".to_string()),
            ],
        )
    }
}

pub(crate) fn cf_apply_headers(
    mut req: reqwest::RequestBuilder,
    headers: &[(&'static str, String)],
) -> reqwest::RequestBuilder {
    for (k, v) in headers {
        req = req.header(*k, v.as_str());
    }
    req
}

/// Normalizes a raw download URL so spaces/reserved characters don't break HTTP requests.
pub(crate) fn normalize_download_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return None;
    }
    let normalized = trimmed
        .replace(' ', "%20")
        .replace('[', "%5B")
        .replace(']', "%5D");
    Some(normalized)
}

/// Builds CurseForge CDN fallback URLs when `downloadUrl` is null or unreachable.
pub(crate) fn cf_cdn_fallback_urls(file_id: u64, file_name: &str) -> Vec<String> {
    let clean_name = file_name.trim();
    if file_id == 0 || clean_name.is_empty() {
        return Vec::new();
    }
    let major = file_id / 1000;
    let minor = file_id % 1000;
    let soft_encoded = clean_name
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('?', "%3F")
        .replace('[', "%5B")
        .replace(']', "%5D");
    let full_encoded = urlencoding::encode(clean_name).into_owned();

    let mut urls = Vec::with_capacity(4);
    urls.push(format!(
        "https://mediafilez.forgecdn.net/files/{major}/{minor}/{soft_encoded}"
    ));
    urls.push(format!(
        "https://edge.forgecdn.net/files/{major}/{minor}/{soft_encoded}"
    ));
    if full_encoded != soft_encoded {
        urls.push(format!(
            "https://mediafilez.forgecdn.net/files/{major}/{minor}/{full_encoded}"
        ));
        urls.push(format!(
            "https://edge.forgecdn.net/files/{major}/{minor}/{full_encoded}"
        ));
    }
    urls
}

/// Builds deduplicated download URL candidates for a CurseForge file:
/// official `downloadUrl` first (if present), then ForgeCDN mirrors.
pub(crate) fn cf_candidate_download_urls(f: &CfFileObj) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(primary) = f.download_url.as_deref().and_then(normalize_download_url) {
        if seen.insert(primary.clone()) {
            out.push(primary);
        }
    }
    for fb in cf_cdn_fallback_urls(f.id, &f.file_name) {
        if seen.insert(fb.clone()) {
            out.push(fb);
        }
    }
    out
}

pub(crate) async fn cf_get_json_with_retry<T: DeserializeOwned>(
    client: &reqwest::Client,
    api_key: &str,
    path_and_query: &str,
    attempts: usize,
) -> AppResult<T> {
    let (base, headers) = cf_api_base_and_headers(api_key);
    let url = format!("{base}/{}", path_and_query.trim_start_matches('/'));
    let tries = attempts.max(1);
    let mut last_err: Option<LauncherError> = None;

    for idx in 0..tries {
        let req = cf_apply_headers(client.get(&url), &headers);
        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    match resp.json::<T>().await {
                        Ok(parsed) => return Ok(parsed),
                        Err(e) => last_err = Some(LauncherError::Http(e)),
                    }
                } else if is_retryable_status(status) && idx + 1 < tries {
                    last_err = Some(LauncherError::Other(format!("HTTP {status} from {url}")));
                } else {
                    return Err(resp.error_for_status().unwrap_err().into());
                }
            }
            Err(e) => {
                let retryable = e.is_connect() || e.is_timeout() || e.is_request();
                last_err = Some(LauncherError::Http(e));
                if !retryable || idx + 1 >= tries {
                    return Err(last_err.unwrap());
                }
            }
        }
        if idx + 1 < tries {
            let delay_ms = 250 * (idx as u64 + 1) * (idx as u64 + 1);
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
    }

    Err(last_err.unwrap_or_else(|| LauncherError::Other("CurseForge request failed".into())))
}

pub(crate) async fn cf_post_json_with_retry<T: DeserializeOwned, B: Serialize>(
    client: &reqwest::Client,
    api_key: &str,
    path: &str,
    body: &B,
    attempts: usize,
) -> AppResult<T> {
    let (base, headers) = cf_api_base_and_headers(api_key);
    let url = format!("{base}/{}", path.trim_start_matches('/'));
    let tries = attempts.max(1);
    let mut last_err: Option<LauncherError> = None;

    for idx in 0..tries {
        let req = cf_apply_headers(client.post(&url).json(body), &headers);
        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    match resp.json::<T>().await {
                        Ok(parsed) => return Ok(parsed),
                        Err(e) => last_err = Some(LauncherError::Http(e)),
                    }
                } else if is_retryable_status(status) && idx + 1 < tries {
                    last_err = Some(LauncherError::Other(format!("HTTP {status} from {url}")));
                } else {
                    return Err(resp.error_for_status().unwrap_err().into());
                }
            }
            Err(e) => {
                let retryable = e.is_connect() || e.is_timeout() || e.is_request();
                last_err = Some(LauncherError::Http(e));
                if !retryable || idx + 1 >= tries {
                    return Err(last_err.unwrap());
                }
            }
        }
        if idx + 1 < tries {
            let delay_ms = 250 * (idx as u64 + 1) * (idx as u64 + 1);
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
    }

    Err(last_err.unwrap_or_else(|| LauncherError::Other("CurseForge POST request failed".into())))
}

#[derive(Debug, Deserialize)]
struct CfModsBatchResp {
    data: Vec<CfModObj>,
}

/// Batch-fetches CurseForge file metadata concurrently via `POST /mods/files` in chunks of 50,
/// retrying failed chunks in smaller groups of 20 so large modpacks resolve cleanly.
pub(crate) async fn fetch_curseforge_files_batch(
    client: &reqwest::Client,
    api_key: &str,
    file_ids: &[u64],
) -> AppResult<HashMap<u64, CfFileObj>> {
    use futures_util::stream::{self, StreamExt};

    let mut unique: Vec<u64> = file_ids.iter().copied().filter(|id| *id > 0).collect();
    unique.sort_unstable();
    unique.dedup();
    if unique.is_empty() {
        return Ok(HashMap::new());
    }
    let chunks: Vec<Vec<u64>> = unique.chunks(50).map(|c| c.to_vec()).collect();
    let results = stream::iter(chunks)
        .map(|chunk| async move {
            let body = serde_json::json!({ "fileIds": chunk });
            if let Ok(resp) = cf_post_json_with_retry::<CfFilesResp, _>(
                client,
                api_key,
                "mods/files",
                &body,
                3,
            )
            .await
            {
                return resp.data;
            }
            let mut sub_out = Vec::new();
            for sub in chunk.chunks(20) {
                let sub_body = serde_json::json!({ "fileIds": sub });
                if let Ok(resp) = cf_post_json_with_retry::<CfFilesResp, _>(
                    client,
                    api_key,
                    "mods/files",
                    &sub_body,
                    2,
                )
                .await
                {
                    sub_out.extend(resp.data);
                }
            }
            sub_out
        })
        .buffer_unordered(6)
        .collect::<Vec<_>>()
        .await;

    let mut out = HashMap::with_capacity(unique.len());
    for batch in results {
        for f in batch {
            out.insert(f.id, f);
        }
    }
    Ok(out)
}

/// Batch-fetches CurseForge mod metadata concurrently via `POST /mods` in chunks of 50.
pub(crate) async fn fetch_curseforge_mods_batch(
    client: &reqwest::Client,
    api_key: &str,
    mod_ids: &[u64],
) -> AppResult<HashMap<u64, CfModObj>> {
    use futures_util::stream::{self, StreamExt};

    let mut unique: Vec<u64> = mod_ids.iter().copied().filter(|id| *id > 0).collect();
    unique.sort_unstable();
    unique.dedup();
    if unique.is_empty() {
        return Ok(HashMap::new());
    }
    let chunks: Vec<Vec<u64>> = unique.chunks(50).map(|c| c.to_vec()).collect();
    let results = stream::iter(chunks)
        .map(|chunk| async move {
            let body = serde_json::json!({ "modIds": chunk });
            if let Ok(resp) = cf_post_json_with_retry::<CfModsBatchResp, _>(
                client,
                api_key,
                "mods",
                &body,
                3,
            )
            .await
            {
                return resp.data;
            }
            let mut sub_out = Vec::new();
            for sub in chunk.chunks(20) {
                let sub_body = serde_json::json!({ "modIds": sub });
                if let Ok(resp) = cf_post_json_with_retry::<CfModsBatchResp, _>(
                    client,
                    api_key,
                    "mods",
                    &sub_body,
                    2,
                )
                .await
                {
                    sub_out.extend(resp.data);
                }
            }
            sub_out
        })
        .buffer_unordered(6)
        .collect::<Vec<_>>()
        .await;

    let mut out = HashMap::with_capacity(unique.len());
    for batch in results {
        for m in batch {
            out.insert(m.id, m);
        }
    }
    Ok(out)
}

pub async fn search_curseforge(
    client: &reqwest::Client,
    api_key: &str,
    query: &str,
    project_type: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    offset: u32,
    limit: u32,
) -> AppResult<SearchResponse> {
    let mut path = format!(
        "mods/search?gameId=432&classId={}&searchFilter={}&index={offset}&pageSize={}&sortField=2&sortOrder=desc",
        cf_class_id(project_type),
        urlencoding::encode(query.trim()),
        limit.clamp(1, 50)
    );
    if let Some(mc) = mc_version.filter(|s| !s.trim().is_empty()) {
        path.push_str(&format!("&gameVersion={}", urlencoding::encode(mc.trim())));
    }
    if project_type.eq_ignore_ascii_case("mod") || project_type.eq_ignore_ascii_case("modpack") {
        if let Some(lt) = cf_loader_type(loader) {
            path.push_str(&format!("&modLoaderType={lt}"));
        }
    }

    let parsed: CfSearchResp = cf_get_json_with_retry(client, api_key, &path, 3).await?;

    Ok(SearchResponse {
        total_hits: parsed
            .pagination
            .and_then(|p| p.total_count)
            .unwrap_or(parsed.data.len() as u64),
        hits: parsed
            .data
            .into_iter()
            .map(|m| {
                let banner_url = m
                    .screenshots
                    .into_iter()
                    .filter_map(|s| s.url)
                    .find(|u| !u.trim().is_empty());
                let cats: Vec<String> = m.categories.into_iter().map(|c| c.name).collect();
                SearchHit {
                    platform: "curseforge".into(),
                    id: m.id.to_string(),
                    slug: m.slug,
                    title: m.name,
                    description: m.summary,
                    author: m
                        .authors
                        .first()
                        .map(|a| a.name.clone())
                        .unwrap_or_else(|| "CurseForge Author".into()),
                    icon_url: m.logo.and_then(|l| l.url),
                    banner_url,
                    theme_color: None,
                    downloads: m.download_count,
                    project_type: project_type.into(),
                    display_categories: cats.iter().take(4).cloned().collect(),
                    categories: cats,
                    latest_version: None,
                }
            })
            .collect(),
    })
}

fn extract_cf_loaders_from_versions(game_versions: &[String]) -> Vec<String> {
    let mut loaders = Vec::new();
    for gv in game_versions {
        let lower = gv.trim().to_ascii_lowercase();
        let norm = match lower.as_str() {
            "fabric" => Some("fabric"),
            "forge" => Some("forge"),
            "neoforge" => Some("neoforge"),
            "quilt" => Some("quilt"),
            _ => None,
        };
        if let Some(l) = norm {
            if !loaders.iter().any(|x| x == l) {
                loaders.push(l.to_string());
            }
        }
    }
    loaders
}

pub async fn get_curseforge_files(
    client: &reqwest::Client,
    api_key: &str,
    mod_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
) -> AppResult<Vec<ProjectVersionInfo>> {
    let mut path = format!(
        "mods/{}/files?pageSize=25",
        urlencoding::encode(mod_id.trim())
    );
    if let Some(mc) = mc_version.filter(|s| !s.trim().is_empty()) {
        path.push_str(&format!("&gameVersion={}", urlencoding::encode(mc.trim())));
    }
    if let Some(lt) = cf_loader_type(loader) {
        path.push_str(&format!("&modLoaderType={lt}"));
    }

    let files_resp: CfFilesResp = cf_get_json_with_retry(client, api_key, &path, 3).await?;

    Ok(files_resp
        .data
        .into_iter()
        .map(|f| {
            let loaders = extract_cf_loaders_from_versions(&f.game_versions);
            let resolved_url = cf_candidate_download_urls(&f).into_iter().next();
            ProjectVersionInfo {
                platform: "curseforge".into(),
                id: format!("{}:{}", f.mod_id, f.id),
                name: f.display_name.clone(),
                version_number: f.file_name.clone(),
                game_versions: f.game_versions,
                loaders,
                date_published: f.file_date,
                file_name: f.file_name,
                file_size: f.file_length,
                download_url: resolved_url,
                manual_url: Some(format!(
                    "https://www.curseforge.com/projects/{}/files/{}",
                    f.mod_id, f.id
                )),
                changelog: None,
            }
        })
        .collect())
}

pub async fn fetch_curseforge_mod_and_file(
    client: &reqwest::Client,
    api_key: &str,
    mod_id: u64,
    file_id: u64,
) -> AppResult<(CfModObj, CfFileObj)> {
    let file_path = format!("mods/{mod_id}/files/{file_id}");
    let mod_path = format!("mods/{mod_id}");
    let (f_res, m_res) = tokio::join!(
        cf_get_json_with_retry::<CfSingleFileResp>(client, api_key, &file_path, 3),
        cf_get_json_with_retry::<CfSingleModResp>(client, api_key, &mod_path, 3)
    );
    Ok((m_res?.data, f_res?.data))
}

pub async fn install_curseforge_file(
    client: &reqwest::Client,
    api_key: &str,
    storage: &Storage,
    instance_id: &str,
    mod_id: u64,
    file_id: u64,
    kind: &str,
    install_deps: bool,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<InstallResult> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }

    let inst = storage
        .get_instance(instance_id)?
        .ok_or_else(|| LauncherError::NotFound("Instance not found".into()))?;
    let sub = content_kind_dir(kind);
    let inst_dir = Path::new(&inst.dir_path).to_path_buf();

    let mut installed = Vec::new();
    let mut blocked = Vec::new();
    let mut visited_mods = HashSet::new();
    let mut queue = vec![(mod_id, Some(file_id))];

    while let Some((mid, fid_opt)) = queue.pop() {
        if is_cancelled(cancel.as_ref()) {
            return Err(LauncherError::Cancelled);
        }
        if !visited_mods.insert(mid) {
            continue;
        }
        let target_fid = if let Some(fid) = fid_opt {
            fid
        } else {
            let candidates = get_curseforge_files(
                client,
                api_key,
                &mid.to_string(),
                Some(&inst.mc_version),
                Some(&inst.loader),
            )
            .await?;
            let Some(first) = candidates.first() else {
                continue;
            };
            first
                .id
                .split_once(':')
                .and_then(|(_, f)| f.parse::<u64>().ok())
                .unwrap_or(0)
        };
        if target_fid == 0 {
            continue;
        }

        let (m_obj, f_obj) = fetch_curseforge_mod_and_file(client, api_key, mid, target_fid).await?;
        let candidate_urls = cf_candidate_download_urls(&f_obj);
        if candidate_urls.is_empty() {
            let site = m_obj
                .links
                .and_then(|l| l.website_url)
                .unwrap_or_else(|| format!("https://www.curseforge.com/projects/{mid}"));
            blocked.push(BlockedMod {
                name: m_obj.name,
                manual_url: format!("{}/files/{}", site.trim_end_matches('/'), target_fid),
                file_name: Some(f_obj.file_name),
            });
            continue;
        }

        let rel_path = format!("{sub}/{}", f_obj.file_name);
        let dest = safe_join_rel(&inst_dir, &rel_path)?;
        let sha1 = f_obj
            .hashes
            .iter()
            .find(|h| h.algo == 1)
            .map(|h| h.value.as_str());

        let mut downloaded_url: Option<String> = None;
        for candidate in &candidate_urls {
            match download_file_verified_cancellable(
                client,
                candidate,
                &dest,
                sha1,
                None,
                None,
                cancel.as_ref(),
            )
            .await
            {
                Ok(()) => {
                    downloaded_url = Some(candidate.clone());
                    break;
                }
                Err(LauncherError::Cancelled) => return Err(LauncherError::Cancelled),
                Err(_) => continue,
            }
        }

        let Some(dl_url) = downloaded_url else {
            let site = m_obj
                .links
                .and_then(|l| l.website_url)
                .unwrap_or_else(|| format!("https://www.curseforge.com/projects/{mid}"));
            blocked.push(BlockedMod {
                name: m_obj.name,
                manual_url: format!("{}/files/{}", site.trim_end_matches('/'), target_fid),
                file_name: Some(f_obj.file_name),
            });
            continue;
        };

        let real_sha1 = compute_sha1_file(&dest)?;
        let real_sha512 = compute_sha512_file(&dest)?;
        let size = std::fs::metadata(&dest)?.len();
        storage.upsert_tracked_file(&TrackedFileRecord {
            instance_id: instance_id.to_string(),
            rel_path: rel_path.clone(),
            sha1: Some(real_sha1),
            sha512: Some(real_sha512),
            file_size: size,
            source_platform: Some("curseforge".into()),
            project_id: Some(mid.to_string()),
            version_id: Some(target_fid.to_string()),
            download_url: Some(dl_url),
        })?;
        installed.push(f_obj.file_name);

        if install_deps && sub == "mods" {
            for dep in f_obj.dependencies {
                if dep.relation_type == 3 && !visited_mods.contains(&dep.mod_id) {
                    queue.push((dep.mod_id, None));
                }
            }
        }
    }

    Ok(InstallResult {
        installed_files: installed,
        blocked_mods: blocked,
        instance_id: Some(instance_id.to_string()),
    })
}

/// Downloads a Modrinth modpack `.mrpack` and unpacks it into a new instance via `pack_io::import_pack`.
pub async fn install_modpack_from_modrinth(
    client: &reqwest::Client,
    cache: Option<&ApiCache>,
    storage: &Storage,
    project_id: &str,
    version_id: Option<&str>,
    mc_version: Option<&str>,
    loader: Option<&str>,
    custom_name: Option<&str>,
    icon_url: Option<String>,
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

    let (download_url, sha1, sha512, fallback_name) = if let Some(vid) =
        version_id.map(str::trim).filter(|s| !s.is_empty())
    {
        let ver_url = format!("https://api.modrinth.com/v2/version/{}", urlencoding::encode(vid));
        let ver: MrVersionObj = get_json_with_retry(client, &ver_url, 3).await?;
        let file = ver
            .files
            .iter()
            .find(|f| f.primary)
            .or_else(|| ver.files.first())
            .ok_or_else(|| LauncherError::NotFound("No downloadable .mrpack file on Modrinth version".into()))?;
        (
            file.url.clone(),
            file.hashes.as_ref().and_then(|h| h.sha1.clone()),
            file.hashes.as_ref().and_then(|h| h.sha512.clone()),
            ver.name,
        )
    } else {
        let mut versions =
            get_modrinth_versions(client, cache, project_id, mc_version, loader).await?;
        if versions.is_empty() && (mc_version.is_some() || loader.is_some()) {
            versions = get_modrinth_versions(client, cache, project_id, None, None).await?;
        }
        let ver = versions
            .into_iter()
            .find(|v| v.download_url.as_ref().is_some_and(|u| !u.trim().is_empty()))
            .ok_or_else(|| {
                LauncherError::NotFound(format!(
                    "No downloadable Modrinth modpack build found for {project_id}"
                ))
            })?;
        (ver.download_url.unwrap_or_default(), None, None, ver.name)
    };

    let pack_label = custom_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&fallback_name);

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Downloading {pack_label}"),
            completed: 0,
            total: 1,
            current_file: pack_label.to_string(),
            percent: 5.0,
        });
    }

    let resolved_icon_url = match icon_url.filter(|s| !s.trim().is_empty()) {
        Some(u) => Some(u),
        None => get_project_detail(client, cache, "modrinth", project_id, "")
            .await
            .ok()
            .and_then(|d| d.icon_url),
    };

    let tmp_pack = storage
        .meta_root()
        .join(format!("dl-mrpack-{}.mrpack", new_random_id("tmp")));
    let (dl_res, fetched_icon) = tokio::join!(
        download_file_verified_cancellable(
            client,
            &download_url,
            &tmp_pack,
            sha1.as_deref(),
            sha512.as_deref(),
            None,
            cancel.as_ref(),
        ),
        async {
            if let Some(u) = resolved_icon_url.as_deref() {
                if u.starts_with("data:image/") {
                    Some(u.to_string())
                } else {
                    crate::pack_io::fetch_icon_as_data_url(client, u).await
                }
            } else {
                None
            }
        }
    );

    if let Err(e) = dl_res {
        let _ = std::fs::remove_file(&tmp_pack);
        return Err(e);
    }

    let import_res = crate::pack_io::import_pack(
        client,
        storage,
        &tmp_pack,
        custom_name,
        fetched_icon.or(resolved_icon_url),
        default_ram_mb,
        default_preset,
        concurrency,
        task_id,
        progress,
        cancel,
    )
    .await;

    let _ = std::fs::remove_file(&tmp_pack);
    import_res
}

/// Downloads a CurseForge modpack `.zip` (works with or without a user API key!)
/// and unpacks + resolves all its mods into a new instance via `pack_io::import_pack`.
pub async fn install_modpack_from_curseforge(
    client: &reqwest::Client,
    api_key: &str,
    storage: &Storage,
    mod_id: u64,
    file_id: Option<u64>,
    mc_version: Option<&str>,
    loader: Option<&str>,
    custom_name: Option<&str>,
    icon_url: Option<String>,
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

    let resolved_fid = if let Some(fid) = file_id.filter(|id| *id > 0) {
        fid
    } else {
        let mut files =
            get_curseforge_files(client, api_key, &mod_id.to_string(), mc_version, loader).await?;
        if files.is_empty() && (mc_version.is_some() || loader.is_some()) {
            files = get_curseforge_files(client, api_key, &mod_id.to_string(), None, None).await?;
        }
        let first = files.first().ok_or_else(|| {
            LauncherError::NotFound(format!(
                "No downloadable CurseForge modpack file found for project #{mod_id}"
            ))
        })?;
        first
            .id
            .split_once(':')
            .and_then(|(_, fid)| fid.parse::<u64>().ok())
            .ok_or_else(|| LauncherError::Other("Invalid CurseForge file identifier".into()))?
    };

    let (m_obj, f_obj) = fetch_curseforge_mod_and_file(client, api_key, mod_id, resolved_fid).await?;
    let candidate_urls = cf_candidate_download_urls(&f_obj);
    if candidate_urls.is_empty() {
        return Err(LauncherError::NotFound(format!(
            "No download URL available for CurseForge modpack {}",
            m_obj.name
        )));
    }

    let pack_label = custom_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&m_obj.name);

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Downloading {pack_label}"),
            completed: 0,
            total: 1,
            current_file: f_obj.file_name.clone(),
            percent: 5.0,
        });
    }

    let resolved_icon_url = icon_url
        .filter(|s| !s.trim().is_empty())
        .or_else(|| m_obj.logo.and_then(|l| l.url));

    let cache_dir = storage.meta_root().join("pack-cache");
    let _ = std::fs::create_dir_all(&cache_dir);
    let tmp_pack = cache_dir.join(format!("dl-cfpack-{mod_id}-{resolved_fid}.zip"));
    let sha1 = f_obj
        .hashes
        .iter()
        .find(|h| h.algo == 1)
        .map(|h| h.value.clone());

    let (dl_res, fetched_icon) = tokio::join!(
        async {
            let mut last_err: Option<LauncherError> = None;
            for url in &candidate_urls {
                match download_file_verified_cancellable(
                    client,
                    url,
                    &tmp_pack,
                    sha1.as_deref(),
                    None,
                    None,
                    cancel.as_ref(),
                )
                .await
                {
                    Ok(()) => return Ok(()),
                    Err(LauncherError::Cancelled) => return Err(LauncherError::Cancelled),
                    Err(e) => last_err = Some(e),
                }
            }
            Err(last_err.unwrap_or_else(|| {
                LauncherError::Other(format!(
                    "Failed to download CurseForge modpack archive for {}",
                    m_obj.name
                ))
            }))
        },
        async {
            if let Some(u) = resolved_icon_url.as_deref() {
                if u.starts_with("data:image/") {
                    Some(u.to_string())
                } else {
                    crate::pack_io::fetch_icon_as_data_url(client, u).await
                }
            } else {
                None
            }
        }
    );

    if let Err(e) = dl_res {
        if matches!(e, LauncherError::Cancelled) {
            let _ = std::fs::remove_file(&tmp_pack);
        }
        return Err(e);
    }

    let import_res = crate::pack_io::import_pack(
        client,
        storage,
        &tmp_pack,
        Some(pack_label),
        fetched_icon.or(resolved_icon_url),
        default_ram_mb,
        default_preset,
        concurrency,
        task_id,
        progress,
        cancel,
    )
    .await;

    if import_res.is_ok() || matches!(import_res, Err(LauncherError::Cancelled)) {
        let _ = std::fs::remove_file(&tmp_pack);
    }
    import_res
}

// =========================================================
// Project Detail, Featured Hub & Minecraft News
// =========================================================

#[derive(Debug, Deserialize)]
struct MrProjectObj {
    id: String,
    slug: String,
    title: String,
    description: String,
    #[serde(default)]
    body: String,
    project_type: String,
    icon_url: Option<String>,
    downloads: u64,
    #[serde(default)]
    followers: u64,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    game_versions: Vec<String>,
    license: Option<MrLicense>,
    #[serde(default)]
    updated: String,
    source_url: Option<String>,
    issues_url: Option<String>,
    wiki_url: Option<String>,
    discord_url: Option<String>,
    #[serde(default)]
    gallery: Vec<MrGalleryItem>,
}

#[derive(Debug, Deserialize)]
struct MrLicense {
    name: Option<String>,
    id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MrGalleryItem {
    url: String,
    title: Option<String>,
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MrMemberObj {
    user: MrMemberUser,
}

#[derive(Debug, Deserialize)]
struct MrMemberUser {
    username: String,
}

#[derive(Debug, Deserialize)]
struct CfStringResp {
    data: String,
}

pub async fn get_project_detail(
    client: &reqwest::Client,
    cache: Option<&ApiCache>,
    platform: &str,
    project_id: &str,
    cf_api_key: &str,
) -> AppResult<ProjectDetail> {
    if platform.eq_ignore_ascii_case("curseforge") {
        let cache_key = format!("cf_proj|{project_id}");
        if let Some(c) = cache {
            if let Some(hit) = c.get::<ProjectDetail>(&cache_key) {
                return Ok(hit);
            }
        }

        let mod_path = format!("mods/{}", urlencoding::encode(project_id.trim()));
        let desc_path = format!("mods/{}/description", urlencoding::encode(project_id.trim()));
        let (m_res, d_res) = tokio::join!(
            cf_get_json_with_retry::<CfSingleModResp>(client, cf_api_key, &mod_path, 3),
            cf_get_json_with_retry::<CfStringResp>(client, cf_api_key, &desc_path, 2)
        );
        let m = m_res?.data;
        let body_html = d_res
            .map(|d| d.data)
            .unwrap_or_else(|_| m.summary.clone());

        let project_type = match m.class_id {
            Some(4471) => "modpack",
            Some(12) => "resourcepack",
            Some(6552) => "shader",
            Some(6945) => "datapack",
            _ => "mod",
        }
        .to_string();
        let web_url = m
            .links
            .as_ref()
            .and_then(|l| l.website_url.clone())
            .unwrap_or_else(|| format!("https://www.curseforge.com/projects/{}", m.id));
        let detail = ProjectDetail {
            platform: "curseforge".into(),
            id: m.id.to_string(),
            slug: m.slug,
            title: m.name,
            summary: m.summary,
            body: body_html,
            body_format: "html".into(),
            project_type,
            icon_url: m.logo.and_then(|l| l.url),
            downloads: m.download_count,
            followers: 0,
            categories: m.categories.into_iter().map(|c| c.name).collect(),
            loaders: vec![],
            game_versions: vec![],
            authors: m.authors.into_iter().map(|a| a.name).collect(),
            license_name: None,
            updated_at: m.date_modified.unwrap_or_default(),
            web_url,
            source_url: m.links.as_ref().and_then(|l| l.source_url.clone()),
            issues_url: m.links.as_ref().and_then(|l| l.issues_url.clone()),
            wiki_url: m.links.as_ref().and_then(|l| l.wiki_url.clone()),
            discord_url: None,
            gallery: m
                .screenshots
                .into_iter()
                .filter_map(|s| {
                    s.url.map(|u| ProjectGalleryItem {
                        url: u,
                        title: s.title,
                        description: s.description,
                    })
                })
                .collect(),
        };
        if let Some(c) = cache {
            c.set(&cache_key, &detail, 180);
        }
        return Ok(detail);
    }

    let cache_key = format!("mr_proj|{project_id}");
    if let Some(c) = cache {
        if let Some(hit) = c.get::<ProjectDetail>(&cache_key) {
            return Ok(hit);
        }
    }

    let proj_url = format!(
        "https://api.modrinth.com/v2/project/{}",
        urlencoding::encode(project_id)
    );
    let mem_url = format!(
        "https://api.modrinth.com/v2/project/{}/members",
        urlencoding::encode(project_id)
    );
    let (proj_res, mem_res) = tokio::join!(
        get_json_with_retry::<MrProjectObj>(client, &proj_url, 3),
        client.get(&mem_url).send()
    );

    let p: MrProjectObj = proj_res?;
    let authors: Vec<String> = match mem_res {
        Ok(r) if r.status().is_success() => r
            .json::<Vec<MrMemberObj>>()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|m| m.user.username)
            .collect(),
        _ => vec![],
    };

    let type_path = match p.project_type.as_str() {
        "modpack" => "modpack",
        "resourcepack" => "resourcepack",
        "shader" | "shaderpack" => "shader",
        "datapack" => "datapack",
        _ => "mod",
    };

    let detail = ProjectDetail {
        platform: "modrinth".into(),
        id: p.id,
        slug: p.slug.clone(),
        title: p.title,
        summary: p.description,
        body: p.body,
        body_format: "markdown".into(),
        project_type: p.project_type,
        icon_url: p.icon_url,
        downloads: p.downloads,
        followers: p.followers,
        categories: p.categories,
        loaders: p.loaders,
        game_versions: p.game_versions,
        authors,
        license_name: p.license.and_then(|l| l.name.or(l.id)),
        updated_at: p.updated,
        web_url: format!("https://modrinth.com/{type_path}/{}", p.slug),
        source_url: p.source_url,
        issues_url: p.issues_url,
        wiki_url: p.wiki_url,
        discord_url: p.discord_url,
        gallery: p
            .gallery
            .into_iter()
            .map(|g| ProjectGalleryItem {
                url: g.url,
                title: g.title,
                description: g.description,
            })
            .collect(),
    };
    if let Some(c) = cache {
        c.set(&cache_key, &detail, 180);
    }
    Ok(detail)
}

pub async fn get_featured_content_hub(
    client: &reqwest::Client,
    cache: Option<&ApiCache>,
) -> AppResult<Vec<SearchHit>> {
    let cache_key = "mr_featured_hub";
    if let Some(c) = cache {
        if let Some(cached) = c.get::<Vec<SearchHit>>(cache_key) {
            return Ok(cached);
        }
    }
    let facets = serde_json::json!([["project_type:modpack"]]).to_string();
    let url = format!(
        "https://api.modrinth.com/v2/search?facets={}&limit=6&index=downloads",
        urlencoding::encode(&facets)
    );
    let parsed: MrSearchResp = get_json_with_retry(client, &url, 3).await?;
    let hits: Vec<SearchHit> = parsed.hits.into_iter().map(mr_hit_to_search_hit).collect();
    if let Some(c) = cache {
        c.set(cache_key, &hits, 180);
    }
    Ok(hits)
}

#[derive(Debug, Deserialize)]
struct MojangNewsResp {
    #[serde(default)]
    entries: Vec<MojangNewsEntry>,
}

#[derive(Debug, Deserialize)]
struct MojangNewsEntry {
    #[serde(default)]
    title: String,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default, rename = "readMoreLink")]
    read_more_link: Option<String>,
    #[serde(default, rename = "newsPageImage")]
    news_page_image: Option<MojangNewsImg>,
    #[serde(default, rename = "playPageImage")]
    play_page_image: Option<MojangNewsImg>,
    #[serde(default)]
    image: Option<MojangNewsImg>,
}

#[derive(Debug, Deserialize)]
struct MojangNewsImg {
    url: Option<String>,
}

fn resolve_mojang_asset_url(raw: Option<String>) -> Option<String> {
    raw.filter(|s| !s.trim().is_empty()).map(|u| {
        if u.starts_with("http://") || u.starts_with("https://") {
            u
        } else {
            format!("https://launchercontent.mojang.com/{}", u.trim_start_matches('/'))
        }
    })
}

pub async fn get_minecraft_news(
    client: &reqwest::Client,
    cache: Option<&ApiCache>,
) -> AppResult<Vec<MinecraftNewsItem>> {
    let cache_key = "mojang_news";
    if let Some(c) = cache {
        if let Some(cached) = c.get::<Vec<MinecraftNewsItem>>(cache_key) {
            return Ok(cached);
        }
    }
    let urls = [
        "https://launchercontent.mojang.com/v2/news.json",
        "https://launchercontent.mojang.com/v2/javaPatchNotes.json",
    ];
    for url in urls {
        if let Ok(resp) = client.get(url).send().await {
            if resp.status().is_success() {
                if let Ok(parsed) = resp.json::<MojangNewsResp>().await {
                    let items: Vec<MinecraftNewsItem> = parsed
                        .entries
                        .into_iter()
                        .take(8)
                        .map(|e| {
                            let img = e
                                .news_page_image
                                .and_then(|x| x.url)
                                .or_else(|| e.play_page_image.and_then(|x| x.url))
                                .or_else(|| e.image.and_then(|x| x.url));
                            let link = e
                                .read_more_link
                                .filter(|s| s.starts_with("https://"))
                                .unwrap_or_else(|| "https://www.minecraft.net/en-us/articles".into());
                            MinecraftNewsItem {
                                title: e.title,
                                category: e.category.unwrap_or_else(|| "News".into()),
                                date: e.date.unwrap_or_default(),
                                image_url: resolve_mojang_asset_url(img),
                                summary: e.text.unwrap_or_default(),
                                url: link,
                            }
                        })
                        .collect();
                    if !items.is_empty() {
                        if let Some(c) = cache {
                            c.set(cache_key, &items, 300);
                        }
                        return Ok(items);
                    }
                }
            }
        }
    }
    Ok(vec![])
}

// =========================================================
// Real Project Discussions via Public GitHub Issues API
// =========================================================

pub fn parse_github_repo(raw_url: &str) -> Option<(String, String)> {
    let parsed = url::Url::parse(raw_url.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host != "github.com" && host != "www.github.com" {
        return None;
    }
    let mut segs = parsed.path_segments()?.filter(|s| !s.is_empty());
    let owner = segs.next()?.trim();
    let repo_raw = segs.next()?.trim();
    let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw);
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    let is_valid = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !is_valid(owner) || !is_valid(repo) {
        return None;
    }
    Some((owner.to_string(), repo.to_string()))
}

#[derive(Debug, Deserialize)]
struct GhIssueObj {
    number: u64,
    title: String,
    state: String,
    #[serde(default)]
    comments: u64,
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    user: Option<GhUserObj>,
    #[serde(default)]
    labels: Vec<GhLabelObj>,
    #[serde(default)]
    pull_request: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct GhUserObj {
    login: String,
    avatar_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GhLabelObj {
    name: String,
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let compact = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if compact.chars().count() <= max_chars {
        compact
    } else {
        let mut s: String = compact.chars().take(max_chars).collect();
        s.push_str("...");
        s
    }
}

pub async fn fetch_github_discussions(
    client: &reqwest::Client,
    cache: &ApiCache,
    issues_url: Option<&str>,
    source_url: Option<&str>,
) -> AppResult<ProjectDiscussionsResponse> {
    let resolved = issues_url
        .and_then(parse_github_repo)
        .or_else(|| source_url.and_then(parse_github_repo));

    let Some((owner, repo)) = resolved else {
        return Ok(ProjectDiscussionsResponse {
            repo_slug: None,
            repo_url: None,
            items: vec![],
            note: Some("no_github".into()),
        });
    };

    let slug = format!("{owner}/{repo}");
    let repo_url = format!("https://github.com/{slug}/issues");
    let cache_key = format!("gh_issues|{slug}");
    if let Some(cached) = cache.get::<ProjectDiscussionsResponse>(&cache_key) {
        return Ok(cached);
    }

    let api_url = format!(
        "https://api.github.com/repos/{}/{}/issues?state=all&sort=updated&per_page=15",
        urlencoding::encode(&owner),
        urlencoding::encode(&repo)
    );
    let resp = client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(Duration::from_secs(12))
        .send()
        .await;

    let response = match resp {
        Ok(r) => r,
        Err(_) => {
            return Ok(ProjectDiscussionsResponse {
                repo_slug: Some(slug),
                repo_url: Some(repo_url),
                items: vec![],
                note: Some("network_error".into()),
            });
        }
    };

    let status = response.status();
    if status.as_u16() == 403 || status.as_u16() == 429 {
        return Ok(ProjectDiscussionsResponse {
            repo_slug: Some(slug),
            repo_url: Some(repo_url),
            items: vec![],
            note: Some("rate_limited".into()),
        });
    }
    if !status.is_success() {
        return Ok(ProjectDiscussionsResponse {
            repo_slug: Some(slug),
            repo_url: Some(repo_url),
            items: vec![],
            note: Some("unavailable".into()),
        });
    }

    let issues: Vec<GhIssueObj> = response.json().await.unwrap_or_default();
    let items: Vec<ProjectDiscussionItem> = issues
        .into_iter()
        .filter(|it| it.pull_request.is_none())
        .map(|it| ProjectDiscussionItem {
            number: it.number,
            title: it.title,
            state: it.state,
            author: it
                .user
                .as_ref()
                .map(|u| u.login.clone())
                .unwrap_or_else(|| "github".into()),
            author_avatar: it.user.and_then(|u| u.avatar_url),
            created_at: it.created_at,
            updated_at: it.updated_at,
            comments_count: it.comments,
            labels: it.labels.into_iter().map(|l| l.name).take(4).collect(),
            body_excerpt: truncate_chars(it.body.as_deref().unwrap_or(""), 220),
            html_url: it.html_url,
        })
        .collect();

    let out = ProjectDiscussionsResponse {
        repo_slug: Some(slug),
        repo_url: Some(repo_url),
        items,
        note: None,
    };
    cache.set(&cache_key, &out, 300);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_retryable_status_classification() {
        assert!(is_retryable_status(reqwest::StatusCode::TOO_MANY_REQUESTS));
        assert!(is_retryable_status(reqwest::StatusCode::BAD_GATEWAY));
        assert!(is_retryable_status(reqwest::StatusCode::SERVICE_UNAVAILABLE));
        assert!(!is_retryable_status(reqwest::StatusCode::NOT_FOUND));
        assert!(!is_retryable_status(reqwest::StatusCode::BAD_REQUEST));
    }

    #[test]
    fn test_parse_github_repo_variants() {
        assert_eq!(
            parse_github_repo("https://github.com/SettingDust/Fabulously-Optimized/issues"),
            Some(("SettingDust".into(), "Fabulously-Optimized".into()))
        );
        assert_eq!(
            parse_github_repo("https://www.github.com/CaffeineMC/sodium-fabric.git"),
            Some(("CaffeineMC".into(), "sodium-fabric".into()))
        );
        assert_eq!(
            parse_github_repo("https://github.com/owner/repo?tab=readme#top"),
            Some(("owner".into(), "repo".into()))
        );
        assert_eq!(parse_github_repo("https://modrinth.com/mod/sodium"), None);
        assert_eq!(parse_github_repo("https://github.com/onlyowner"), None);
    }

    #[test]
    fn test_api_cache_hit_and_clear() {
        let cache = ApiCache::default();
        let sample = vec!["fabric".to_string(), "sodium".to_string()];
        assert!(cache.get::<Vec<String>>("k1").is_none());
        cache.set("k1", &sample, 60);
        assert_eq!(cache.get::<Vec<String>>("k1"), Some(sample));
        cache.clear();
        assert!(cache.get::<Vec<String>>("k1").is_none());
    }

    #[test]
    fn test_mr_search_hit_banner_fallback() {
        let hit_featured = MrSearchHit {
            project_id: "1KVo5zza".into(),
            slug: "fabulously-optimized".into(),
            title: "Fabulously Optimized".into(),
            description: "Fast".into(),
            author: "robotkoer".into(),
            icon_url: Some("https://cdn.modrinth.com/icon.webp".into()),
            featured_gallery: Some("https://cdn.modrinth.com/featured.webp".into()),
            gallery: vec!["https://cdn.modrinth.com/first.webp".into()],
            color: Some(0x84cc6c),
            downloads: 100,
            project_type: "modpack".into(),
            categories: vec!["fabric".into()],
            display_categories: vec!["optimization".into()],
            latest_version: Some("v1".into()),
        };
        let mapped1 = mr_hit_to_search_hit(hit_featured);
        assert_eq!(
            mapped1.banner_url.as_deref(),
            Some("https://cdn.modrinth.com/featured.webp")
        );

        let hit_gallery_only = MrSearchHit {
            project_id: "P7dR8mSH".into(),
            slug: "fabric-api".into(),
            title: "Fabric API".into(),
            description: "API".into(),
            author: "modmuss50".into(),
            icon_url: None,
            featured_gallery: None,
            gallery: vec!["".into(), "https://cdn.modrinth.com/gallery1.webp".into()],
            color: Some(0xbcb69c),
            downloads: 200,
            project_type: "mod".into(),
            categories: vec![],
            display_categories: vec![],
            latest_version: None,
        };
        let mapped2 = mr_hit_to_search_hit(hit_gallery_only);
        assert_eq!(
            mapped2.banner_url.as_deref(),
            Some("https://cdn.modrinth.com/gallery1.webp")
        );
    }

    #[test]
    fn extracts_fabric_mod_json_and_icon_from_jar() {
        use std::io::Write;
        let tmp = std::env::temp_dir().join(format!("conq_jar_meta_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let inst_dir = db.instances_root().join("inst_test1");
        std::fs::create_dir_all(inst_dir.join("mods")).unwrap();
        let inst = crate::models::Instance {
            id: "inst_test1".into(),
            name: "Test".into(),
            mc_version: "26.3".into(),
            loader: "fabric".into(),
            loader_version: Some("0.20.1".into()),
            java_path: None,
            ram_mb: 4096,
            jvm_preset: "modpack_g1gc".into(),
            jvm_args: String::new(),
            quick_play_server: None,
            dir_path: inst_dir.to_string_lossy().to_string(),
            icon: None,
            playtime_seconds: 0,
            last_played: None,
            created_at: chrono::Utc::now().to_rfc3339(),
            gpu_preference: None,
            window_width: None,
            window_height: None,
            fullscreen: false,
            pinned: false,
            pack_icon: None,
            engine: "java".into(),
        };
        db.insert_instance(&inst).unwrap();

        let jar_path = inst_dir.join("mods").join("sodium-sample.jar");
        let file = std::fs::File::create(&jar_path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opt = zip::write::SimpleFileOptions::default();
        zw.start_file("fabric.mod.json", opt).unwrap();
        let fmj = serde_json::json!({
            "schemaVersion": 1,
            "id": "sodium",
            "version": "0.6.13",
            "name": "Sodium Sample",
            "description": "Fast rendering engine",
            "authors": [{"name": "jellysquid3"}, "ims"],
            "contact": {"homepage": "https://modrinth.com/mod/sodium"},
            "icon": {"64": "assets/sodium/icon.png"}
        });
        zw.write_all(fmj.to_string().as_bytes()).unwrap();

        let mut png_bytes = vec![137, 80, 78, 71, 13, 10, 26, 10];
        png_bytes.extend_from_slice(&13u32.to_be_bytes());
        png_bytes.extend_from_slice(b"IHDR");
        png_bytes.extend_from_slice(&16u32.to_be_bytes());
        png_bytes.extend_from_slice(&16u32.to_be_bytes());
        png_bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
        zw.start_file("assets/sodium/icon.png", opt).unwrap();
        zw.write_all(&png_bytes).unwrap();
        zw.finish().unwrap();

        let items = list_instance_content_local(&db, "inst_test1", "mods", None).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].display_name.as_deref(), Some("Sodium Sample"));
        assert_eq!(items[0].version.as_deref(), Some("0.6.13"));
        assert_eq!(items[0].author.as_deref(), Some("jellysquid3, ims"));
        assert!(items[0].icon_data_url.as_deref().is_some_and(|u| u.starts_with("data:image/png;base64,")));
        assert_eq!(items[0].project_url.as_deref(), Some("https://modrinth.com/mod/sodium"));
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn extracts_pack_mcmeta_and_icon_from_datapack_zip() {
        use std::io::Write;
        let tmp = std::env::temp_dir().join(format!("conq_dp_meta_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let inst_dir = db.instances_root().join("inst_test2");
        let dp_dir = inst_dir.join("saves").join("Survival").join("datapacks");
        std::fs::create_dir_all(&dp_dir).unwrap();
        let inst = crate::models::Instance {
            id: "inst_test2".into(),
            name: "DPTest".into(),
            mc_version: "26.3".into(),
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
            created_at: chrono::Utc::now().to_rfc3339(),
            gpu_preference: None,
            window_width: None,
            window_height: None,
            fullscreen: false,
            pinned: false,
            pack_icon: None,
            engine: "java".into(),
        };
        db.insert_instance(&inst).unwrap();

        let dp_zip = dp_dir.join("terralith.zip");
        let file = std::fs::File::create(&dp_zip).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opt = zip::write::SimpleFileOptions::default();
        zw.start_file("pack.mcmeta", opt).unwrap();
        zw.write_all(r#"{"pack":{"pack_format":48,"description":"§aTerralith §fWorldgen"}}"#.as_bytes()).unwrap();

        let mut png_bytes = vec![137, 80, 78, 71, 13, 10, 26, 10];
        png_bytes.extend_from_slice(&13u32.to_be_bytes());
        png_bytes.extend_from_slice(b"IHDR");
        png_bytes.extend_from_slice(&16u32.to_be_bytes());
        png_bytes.extend_from_slice(&16u32.to_be_bytes());
        png_bytes.extend_from_slice(&[8, 6, 0, 0, 0]);
        zw.start_file("pack.png", opt).unwrap();
        zw.write_all(&png_bytes).unwrap();
        zw.finish().unwrap();

        let items = list_instance_content_local(&db, "inst_test2", "datapacks", Some("Survival")).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].description.as_deref(), Some("Terralith Worldgen"));
        assert!(items[0].icon_data_url.as_deref().is_some_and(|u| u.starts_with("data:image/png;base64,")));
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn cf_api_routing_zero_config_vs_user_key() {
        let (base_proxy, headers_proxy) = cf_api_base_and_headers("   ");
        assert_eq!(base_proxy, "https://api.curse.tools/v1");
        assert!(headers_proxy
            .iter()
            .any(|(k, v)| *k == "User-Agent" && v == "ConquestLauncher/2.4"));
        assert!(!headers_proxy.iter().any(|(k, _)| *k == "x-api-key"));

        let (base_official, headers_official) = cf_api_base_and_headers(" $2a$10$customkey ");
        assert_eq!(base_official, "https://api.curseforge.com/v1");
        assert!(headers_official
            .iter()
            .any(|(k, v)| *k == "x-api-key" && v == "$2a$10$customkey"));
    }

    #[test]
    fn cf_cdn_fallback_url_reconstruction_handles_modulo_and_spaces() {
        let urls = cf_cdn_fallback_urls(5101007, "My Mod 1.20.1.jar");
        assert_eq!(
            urls[0],
            "https://mediafilez.forgecdn.net/files/5101/7/My%20Mod%201.20.1.jar"
        );
        assert_eq!(
            urls[1],
            "https://edge.forgecdn.net/files/5101/7/My%20Mod%201.20.1.jar"
        );

        let f = CfFileObj {
            id: 5101366,
            mod_id: 238222,
            display_name: "JEI".into(),
            file_name: "jei-1.20.1-forge-15.3.0.4.jar".into(),
            file_date: String::new(),
            file_length: 100,
            download_url: None,
            hashes: vec![],
            game_versions: vec!["1.20.1".into(), "Forge".into()],
            dependencies: vec![],
        };
        let cands = cf_candidate_download_urls(&f);
        assert!(cands.len() >= 2);
        assert_eq!(
            cands[0],
            "https://mediafilez.forgecdn.net/files/5101/366/jei-1.20.1-forge-15.3.0.4.jar"
        );
    }

    #[tokio::test]
    #[ignore = "hits live api.curse.tools; run with -- --ignored"]
    async fn live_zero_config_curseforge_search_and_detail() {
        let client = crate::downloader::build_http_client().unwrap();
        let resp = search_curseforge(&client, "", "jei", "mod", Some("1.20.1"), Some("forge"), 0, 3)
            .await
            .unwrap();
        assert!(!resp.hits.is_empty());
        let detail = get_project_detail(&client, None, "curseforge", "238222", "")
            .await
            .unwrap();
        assert_eq!(detail.platform, "curseforge");
        assert!(!detail.title.is_empty());
    }

    #[test]
    fn parses_forge_mods_toml_with_inline_comments() {
        let toml = r#"
modLoader="javafml" #mandatory
[[mods]] #mandatory
modId="apotheosis" #mandatory
version="7.4.8" #mandatory
displayName="Apotheosis" #mandatory
displayURL="https://github.com/Shadows-of-Fire/Apotheosis" #optional
logoFile="apotheosis.png" #optional
authors="Shadows_of_Fire" #optional
description='''
Apotheosis enhances vanilla gameplay.
'''
[[dependencies.apotheosis]] #optional
modId="forge" #mandatory
"#;
        let (meta, mod_id) = parse_mods_toml_inner(toml, Some("7.4.8"));
        assert_eq!(mod_id.as_deref(), Some("apotheosis"));
        assert_eq!(meta.display_name.as_deref(), Some("Apotheosis"));
        assert_eq!(meta.version.as_deref(), Some("7.4.8"));
        assert_eq!(meta.author.as_deref(), Some("Shadows_of_Fire"));
        assert_eq!(
            meta.project_url.as_deref(),
            Some("https://github.com/Shadows-of-Fire/Apotheosis")
        );
        assert_eq!(meta.icon_data_url.as_deref(), Some("apotheosis.png"));
        assert_eq!(
            meta.description.as_deref(),
            Some("Apotheosis enhances vanilla gameplay.")
        );
    }
}
