use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::downloader::{
    download_batch_cancellable, download_file_verified, download_file_verified_cancellable,
    download_file_with_progress, is_cancelled, safe_join_rel, ByteProgressSpec, DownloadTask,
    ProgressCallback,
};
use crate::error::{AppResult, LauncherError};
use crate::models::{DownloadProgressEvent, McVersionEntry};

const MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionManifest {
    pub latest: Option<LatestInfo>,
    pub versions: Vec<ManifestVersion>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LatestInfo {
    pub release: String,
    pub snapshot: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ManifestVersion {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    #[serde(rename = "releaseTime")]
    pub release_time: String,
    pub sha1: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionJson {
    pub id: String,
    #[serde(rename = "inheritsFrom")]
    pub inherits_from: Option<String>,
    #[serde(rename = "mainClass")]
    pub main_class: Option<String>,
    #[serde(rename = "minecraftArguments")]
    pub minecraft_arguments: Option<String>,
    pub arguments: Option<VersionArguments>,
    #[serde(rename = "assetIndex")]
    pub asset_index: Option<AssetIndexMeta>,
    pub assets: Option<String>,
    pub downloads: Option<VersionDownloads>,
    #[serde(rename = "javaVersion")]
    pub java_version: Option<JavaVersionMeta>,
    #[serde(default)]
    pub libraries: Vec<LibraryEntry>,
    pub logging: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionArguments {
    #[serde(default)]
    pub game: Vec<serde_json::Value>,
    #[serde(default)]
    pub jvm: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssetIndexMeta {
    pub id: String,
    pub sha1: String,
    pub size: Option<u64>,
    #[serde(rename = "totalSize")]
    pub total_size: Option<u64>,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionDownloads {
    pub client: Option<DownloadArtifact>,
    #[serde(default)]
    pub server: Option<DownloadArtifact>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DownloadArtifact {
    pub sha1: Option<String>,
    pub size: Option<u64>,
    pub url: String,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct JavaVersionMeta {
    pub component: Option<String>,
    #[serde(rename = "majorVersion")]
    pub major_version: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LibraryEntry {
    pub name: String,
    pub downloads: Option<LibraryDownloads>,
    pub url: Option<String>,
    #[serde(default)]
    pub rules: Vec<RuleEntry>,
    pub natives: Option<HashMap<String, String>>,
    pub extract: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LibraryDownloads {
    pub artifact: Option<DownloadArtifact>,
    pub classifiers: Option<HashMap<String, DownloadArtifact>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RuleEntry {
    pub action: String, // "allow" | "disallow"
    pub os: Option<OsRule>,
    pub features: Option<HashMap<String, bool>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OsRule {
    pub name: Option<String>,
    pub arch: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct AssetIndexObjects {
    objects: HashMap<String, AssetObjectEntry>,
}

#[derive(Debug, Clone, Deserialize)]
struct AssetObjectEntry {
    hash: String,
    #[allow(dead_code)]
    size: u64,
}

pub fn maven_coord_to_rel_path(coord: &str) -> AppResult<String> {
    let clean = coord.trim();
    let (base, ext) = match clean.split_once('@') {
        Some((b, e)) => (b, e),
        None => (clean, "jar"),
    };
    let parts: Vec<&str> = base.split(':').collect();
    if parts.len() < 3 || parts.len() > 4 {
        return Err(LauncherError::Validation(format!(
            "Invalid Maven coordinate: {coord}"
        )));
    }
    let group = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];
    if parts.len() == 4 {
        let classifier = parts[3];
        Ok(format!(
            "{group}/{artifact}/{version}/{artifact}-{version}-{classifier}.{ext}"
        ))
    } else {
        Ok(format!(
            "{group}/{artifact}/{version}/{artifact}-{version}.{ext}"
        ))
    }
}

pub fn maven_group_artifact_key(coord: &str) -> String {
    let clean = coord.split('@').next().unwrap_or(coord).trim();
    let mut parts = clean.split(':');
    let g = parts.next().unwrap_or("");
    let a = parts.next().unwrap_or("");
    let c = parts.nth(1).unwrap_or(""); // classifier if 4 parts (g:a:v:c)
    if c.is_empty() {
        format!("{g}:{a}")
    } else {
        format!("{g}:{a}:{c}")
    }
}

pub fn current_os_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    }
}

pub fn current_arch_name() -> &'static str {
    if cfg!(target_arch = "x86") {
        "x86"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    }
}

pub fn rules_match_current_os(rules: &[RuleEntry], enabled_features: &[&str]) -> bool {
    if rules.is_empty() {
        return true;
    }
    let os_name = current_os_name();
    let arch_name = current_arch_name();
    let mut allowed = false;

    for rule in rules {
        let mut cond = true;
        if let Some(os) = &rule.os {
            if let Some(name) = &os.name {
                if !name.eq_ignore_ascii_case(os_name) {
                    cond = false;
                }
            }
            if let Some(arch) = &os.arch {
                if !arch.eq_ignore_ascii_case(arch_name)
                    && !(arch.eq_ignore_ascii_case("x86_64") && arch_name == "x64")
                    && !(arch.eq_ignore_ascii_case("aarch64") && arch_name == "arm64")
                {
                    cond = false;
                }
            }
        }
        if let Some(features) = &rule.features {
            for (fk, fv) in features {
                let is_on = enabled_features.contains(&fk.as_str());
                if is_on != *fv {
                    cond = false;
                }
            }
        }
        if cond {
            allowed = rule.action.eq_ignore_ascii_case("allow");
        }
    }
    allowed
}

pub async fn fetch_version_manifest(
    client: &reqwest::Client,
    meta_root: &Path,
    force_refresh: bool,
) -> AppResult<VersionManifest> {
    let cache_path = meta_root.join("version_manifest_v2.json");
    if !force_refresh && cache_path.is_file() {
        if let Ok(meta) = std::fs::metadata(&cache_path) {
            if let Ok(mod_time) = meta.modified() {
                if mod_time.elapsed().map(|d| d.as_secs() < 1800).unwrap_or(false) {
                    if let Ok(text) = std::fs::read_to_string(&cache_path) {
                        if let Ok(parsed) = serde_json::from_str::<VersionManifest>(&text) {
                            return Ok(parsed);
                        }
                    }
                }
            }
        }
    }

    match client.get(MANIFEST_URL).send().await {
        Ok(resp) if resp.status().is_success() => {
            let text = resp.text().await?;
            let parsed: VersionManifest = serde_json::from_str(&text)?;
            std::fs::create_dir_all(meta_root)?;
            let _ = std::fs::write(&cache_path, &text);
            Ok(parsed)
        }
        _ => {
            if cache_path.is_file() {
                let text = std::fs::read_to_string(&cache_path)?;
                Ok(serde_json::from_str(&text)?)
            } else {
                Err(LauncherError::Other(
                    "Unable to fetch Minecraft version manifest from Mojang".into(),
                ))
            }
        }
    }
}

pub async fn list_mc_versions(
    client: &reqwest::Client,
    meta_root: &Path,
    include_snapshots: bool,
) -> AppResult<Vec<McVersionEntry>> {
    let manifest = fetch_version_manifest(client, meta_root, false).await?;
    Ok(manifest
        .versions
        .into_iter()
        .filter(|v| include_snapshots || v.kind == "release")
        .map(|v| McVersionEntry {
            id: v.id,
            kind: v.kind,
            release_time: v.release_time,
        })
        .collect())
}

pub fn file_ready_fast(path: &Path, expected_size: Option<u64>) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    match expected_size.filter(|&sz| sz > 0) {
        Some(sz) => meta.len() == sz,
        None => true,
    }
}

pub async fn fetch_vanilla_version_json(
    client: &reqwest::Client,
    meta_root: &Path,
    mc_version: &str,
) -> AppResult<VersionJson> {
    let resolved_id = match mc_version.trim() {
        "latest-release" => {
            let manifest = fetch_version_manifest(client, meta_root, false).await?;
            manifest
                .latest
                .map(|l| l.release)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| LauncherError::NotFound("Latest Minecraft release not found".into()))?
        }
        "latest-snapshot" => {
            let manifest = fetch_version_manifest(client, meta_root, false).await?;
            manifest
                .latest
                .map(|l| l.snapshot)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| LauncherError::NotFound("Latest Minecraft snapshot not found".into()))?
        }
        other => other.to_string(),
    };
    let mc_version = resolved_id.as_str();
    let ver_dir = meta_root.join("versions").join(mc_version);
    let json_path = ver_dir.join(format!("{mc_version}.json"));
    if json_path.is_file() {
        let text = std::fs::read_to_string(&json_path)?;
        if let Ok(parsed) = serde_json::from_str::<VersionJson>(&text) {
            return Ok(parsed);
        }
    }

    let manifest = fetch_version_manifest(client, meta_root, false).await?;
    let entry = manifest
        .versions
        .into_iter()
        .find(|v| v.id == mc_version)
        .ok_or_else(|| {
            LauncherError::NotFound(format!("Minecraft version '{mc_version}' not found"))
        })?;

    std::fs::create_dir_all(&ver_dir)?;
    download_file_verified(
        client,
        &entry.url,
        &json_path,
        entry.sha1.as_deref(),
        None,
        None,
    )
    .await?;

    let text = std::fs::read_to_string(&json_path)?;
    Ok(serde_json::from_str(&text)?)
}

pub async fn ensure_server_jar(
    client: &reqwest::Client,
    meta_root: &Path,
    vanilla_json: &VersionJson,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<PathBuf> {
    let dl = vanilla_json
        .downloads
        .as_ref()
        .and_then(|d| d.server.as_ref())
        .ok_or_else(|| {
            LauncherError::NotFound(format!(
                "Minecraft {} metadata does not list a server jar download",
                vanilla_json.id
            ))
        })?;
    let dest = meta_root
        .join("versions")
        .join(&vanilla_json.id)
        .join("server.jar");
    if file_ready_fast(&dest, dl.size) {
        return Ok(dest);
    }
    if let Some(cb) = progress {
        download_file_with_progress(
            client,
            &dl.url,
            &dest,
            dl.sha1.as_deref(),
            None,
            None,
            ByteProgressSpec {
                task_id: task_id.to_string(),
                stage: format!("Downloading Minecraft {} server jar", vanilla_json.id),
                display_name: "server.jar".into(),
                percent_start: 10.0,
                percent_end: 40.0,
                callback: cb,
            },
            cancel.as_ref(),
        )
        .await?;
    } else {
        download_file_verified_cancellable(
            client,
            &dl.url,
            &dest,
            dl.sha1.as_deref(),
            None,
            None,
            cancel.as_ref(),
        )
        .await?;
    }
    Ok(dest)
}

pub async fn ensure_client_and_assets(
    client: &reqwest::Client,
    meta_root: &Path,
    profile: &VersionJson,
    vanilla_json: &VersionJson,
    concurrency: usize,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<(Vec<PathBuf>, PathBuf)> {
    ensure_client_and_assets_with_mode(
        client,
        meta_root,
        profile,
        vanilla_json,
        concurrency,
        task_id,
        progress,
        cancel,
        false,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn ensure_client_and_assets_with_mode(
    client: &reqwest::Client,
    meta_root: &Path,
    profile: &VersionJson,
    vanilla_json: &VersionJson,
    concurrency: usize,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
    verify_existing: bool,
) -> AppResult<(Vec<PathBuf>, PathBuf)> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    let lib_root = meta_root.join("libraries");
    let assets_root = meta_root.join("assets");
    let natives_dir = meta_root
        .join("natives")
        .join(format!("{}-{}", vanilla_json.id, profile.id.replace('/', "_")));
    std::fs::create_dir_all(&lib_root)?;
    std::fs::create_dir_all(assets_root.join("indexes"))?;
    std::fs::create_dir_all(assets_root.join("objects"))?;
    std::fs::create_dir_all(&natives_dir)?;

    // 1. Ensure Vanilla client JAR
    let client_jar = meta_root
        .join("versions")
        .join(&vanilla_json.id)
        .join(format!("{}.jar", vanilla_json.id));
    if let Some(dl) = vanilla_json
        .downloads
        .as_ref()
        .and_then(|d| d.client.as_ref())
    {
        if verify_existing || !file_ready_fast(&client_jar, dl.size) {
            if let Some(cb) = &progress {
                cb(DownloadProgressEvent {
                    task_id: task_id.to_string(),
                    stage: format!("Downloading Minecraft {} client", vanilla_json.id),
                    completed: 0,
                    total: 1,
                    current_file: format!("{}.jar", vanilla_json.id),
                    percent: 5.0,
                });
            }
            download_file_verified_cancellable(
                client,
                &dl.url,
                &client_jar,
                dl.sha1.as_deref(),
                None,
                None,
                cancel.as_ref(),
            )
            .await?;
        }
    }

    // 2. Collect Libraries & Natives on blocking pool
    let os_key = current_os_name();
    let arch_bits = if cfg!(target_pointer_width = "64") {
        "64"
    } else {
        "32"
    };

    let libs_clone = profile.libraries.clone();
    let lib_root_clone = lib_root.clone();
    let (lib_tasks, classpath, ready_cp_paths, native_jars) = tokio::task::spawn_blocking(
        move || -> AppResult<(
            Vec<DownloadTask>,
            Vec<PathBuf>,
            std::collections::HashSet<PathBuf>,
            Vec<(PathBuf, Option<Vec<String>>)>,
        )> {
            let mut lib_tasks: Vec<DownloadTask> = Vec::new();
            let mut classpath: Vec<PathBuf> = Vec::new();
            let mut ready_cp_paths = std::collections::HashSet::with_capacity(libs_clone.len());
            let mut native_jars: Vec<(PathBuf, Option<Vec<String>>)> = Vec::new();

            for lib in &libs_clone {
                if !rules_match_current_os(&lib.rules, &[]) {
                    continue;
                }
                let default_rel = maven_coord_to_rel_path(&lib.name)?;

                let artifact = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref());
                let rel_path = artifact
                    .and_then(|a| a.path.clone())
                    .unwrap_or_else(|| default_rel.clone());
                let dest = safe_join_rel(&lib_root_clone, &rel_path)?;

                let url_opt = artifact
                    .map(|a| a.url.clone())
                    .filter(|u| !u.is_empty())
                    .or_else(|| {
                        lib.url
                            .as_ref()
                            .map(|base| format!("{}{}", base.trim_end_matches('/'), format!("/{rel_path}")))
                    });

                let expected_sz = artifact.and_then(|a| a.size);
                let is_ready = file_ready_fast(&dest, expected_sz);
                if is_ready {
                    ready_cp_paths.insert(dest.clone());
                }
                if let Some(url) = url_opt {
                    if !url.is_empty() && (verify_existing || !is_ready) {
                        lib_tasks.push(DownloadTask {
                            url,
                            dest: dest.clone(),
                            sha1: artifact.and_then(|a| a.sha1.clone()),
                            sha512: None,
                            sha256: None,
                            display_name: rel_path.clone(),
                        });
                    }
                }
                if dest.extension().and_then(|e| e.to_str()) == Some("jar")
                    || lib.downloads.is_some()
                    || lib.url.is_some()
                {
                    classpath.push(dest.clone());
                }

                // Legacy natives classifiers (<=1.18)
                if let Some(natives_map) = &lib.natives {
                    if let Some(clf_template) = natives_map.get(os_key) {
                        let clf = clf_template.replace("${arch}", arch_bits);
                        if let Some(clf_art) = lib
                            .downloads
                            .as_ref()
                            .and_then(|d| d.classifiers.as_ref())
                            .and_then(|c| c.get(&clf))
                        {
                            let n_rel = clf_art.path.clone().unwrap_or_else(|| {
                                let base = rel_path.trim_end_matches(".jar");
                                format!("{base}-{clf}.jar")
                            });
                            let n_dest = safe_join_rel(&lib_root_clone, &n_rel)?;
                            if verify_existing || !file_ready_fast(&n_dest, clf_art.size) {
                                lib_tasks.push(DownloadTask {
                                    url: clf_art.url.clone(),
                                    dest: n_dest.clone(),
                                    sha1: clf_art.sha1.clone(),
                                    sha512: None,
                                    sha256: None,
                                    display_name: n_rel,
                                });
                            }
                            let excludes = lib
                                .extract
                                .as_ref()
                                .and_then(|e| e.get("exclude"))
                                .and_then(|v| v.as_array())
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|x| x.as_str().map(String::from))
                                        .collect()
                                });
                            native_jars.push((n_dest, excludes));
                        }
                    }
                }
            }
            Ok((lib_tasks, classpath, ready_cp_paths, native_jars))
        },
    )
    .await
    .map_err(|e| LauncherError::Other(format!("Library check task failed: {e}")))??;

    if !lib_tasks.is_empty() {
        download_batch_cancellable(
            client,
            lib_tasks,
            concurrency,
            task_id,
            "Downloading Java libraries",
            progress.clone(),
            cancel.clone(),
        )
        .await?;
    }

    // Extract legacy native DLLs if any (skipped on fast launch once .extracted stamp exists)
    let natives_stamp = natives_dir.join(".extracted");
    if !native_jars.is_empty() && (verify_existing || !natives_stamp.is_file()) {
        let nd_clone = natives_dir.clone();
        tokio::task::spawn_blocking(move || -> AppResult<()> {
            for (n_jar, excludes) in native_jars {
                if n_jar.is_file() {
                    extract_native_jar(&n_jar, &nd_clone, excludes.as_deref())?;
                }
            }
            let _ = std::fs::write(nd_clone.join(".extracted"), b"ok");
            Ok(())
        })
        .await
        .map_err(|e| LauncherError::Other(format!("Native extraction task failed: {e}")))??;
    }

    // 3. Download Asset Index & Objects
    if let Some(idx_meta) = &vanilla_json.asset_index {
        let idx_file = assets_root
            .join("indexes")
            .join(format!("{}.json", idx_meta.id));
        if verify_existing || !file_ready_fast(&idx_file, idx_meta.size) {
            download_file_verified_cancellable(
                client,
                &idx_meta.url,
                &idx_file,
                Some(&idx_meta.sha1),
                None,
                None,
                cancel.as_ref(),
            )
            .await?;
        }

        let idx_verified_stamp = assets_root
            .join("indexes")
            .join(format!("{}.verified", idx_meta.id));
        let idx_file_clone = idx_file.clone();
        let assets_root_clone = assets_root.clone();
        let stamp_clone = idx_verified_stamp.clone();

        let (new_stamp, asset_tasks) = tokio::task::spawn_blocking(
            move || -> AppResult<(Option<String>, Vec<DownloadTask>)> {
                if !verify_existing && verify_asset_stamp_fast(&stamp_clone, &idx_file_clone, &assets_root_clone) {
                    return Ok((None, Vec::new()));
                }

                let idx_size = std::fs::metadata(&idx_file_clone)?.len();
                let idx_text = std::fs::read_to_string(&idx_file_clone)?;
                let parsed: AssetIndexObjects = serde_json::from_str(&idx_text)?;
                let obj_count = parsed.objects.len();
                let min_hash = parsed
                    .objects
                    .values()
                    .map(|o| o.hash.as_str())
                    .filter(|h| h.len() >= 4)
                    .min()
                    .unwrap_or("")
                    .to_string();
                let max_hash = parsed
                    .objects
                    .values()
                    .map(|o| o.hash.as_str())
                    .filter(|h| h.len() >= 4)
                    .max()
                    .unwrap_or("")
                    .to_string();
                let v2_stamp = format!("v2|{idx_size}|{obj_count}|{min_hash}|{max_hash}");

                let mut tasks = Vec::new();
                let mut seen = std::collections::HashSet::with_capacity(obj_count);
                for (_name, obj) in parsed.objects {
                    if obj.hash.len() < 4 || !seen.insert(obj.hash.clone()) {
                        continue;
                    }
                    let prefix = &obj.hash[..2];
                    let obj_path = assets_root_clone.join("objects").join(prefix).join(&obj.hash);
                    if obj_path.is_file() {
                        continue;
                    }
                    tasks.push(DownloadTask {
                        url: format!("https://resources.download.minecraft.net/{prefix}/{}", obj.hash),
                        dest: obj_path,
                        sha1: Some(obj.hash.clone()),
                        sha512: None,
                        sha256: None,
                        display_name: format!("asset/{}", &obj.hash[..8]),
                    });
                }
                Ok((Some(v2_stamp), tasks))
            },
        )
        .await
        .map_err(|e| LauncherError::Other(format!("Asset index scan failed: {e}")))??;

        if !asset_tasks.is_empty() {
            download_batch_cancellable(
                client,
                asset_tasks,
                concurrency,
                task_id,
                "Downloading Minecraft assets",
                progress,
                cancel,
            )
            .await?;
        }
        if let Some(stamp_line) = new_stamp {
            let _ = std::fs::write(&idx_verified_stamp, stamp_line);
        }
    }

    // Keep only existing jars and deduplicate paths preserving first occurrence.
    // BootstrapLauncher (Forge 1.17+ / NeoForge) loads the Minecraft module from its module layer;
    // putting vanilla client_jar on -cp triggers duplicate-package ResolutionException.
    let final_cp = finalize_classpath_with_known(classpath, &client_jar, profile, &ready_cp_paths);

    Ok((final_cp, natives_dir))
}

fn verify_asset_stamp_fast(stamp_path: &Path, idx_file: &Path, assets_root: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(stamp_path) else {
        return false;
    };
    let parts: Vec<&str> = raw.trim().split('|').collect();
    if parts.len() != 5 || parts[0] != "v2" {
        return false;
    }
    let Ok(expected_idx_size) = parts[1].parse::<u64>() else {
        return false;
    };
    let Ok(idx_meta) = std::fs::metadata(idx_file) else {
        return false;
    };
    if !idx_meta.is_file() || idx_meta.len() != expected_idx_size {
        return false;
    }
    for h in [parts[3], parts[4]] {
        if h.is_empty() {
            continue;
        }
        if h.len() < 4
            || !assets_root
                .join("objects")
                .join(&h[..2])
                .join(h)
                .is_file()
        {
            return false;
        }
    }
    true
}

pub fn uses_bootstrap_client_loader(profile: &VersionJson) -> bool {
    let mc = profile.main_class.as_deref().unwrap_or("");
    if mc.to_ascii_lowercase().contains("bootstraplauncher") {
        return true;
    }
    if let Some(args) = &profile.arguments {
        for v in &args.jvm {
            if let Some(s) = v.as_str() {
                if s == "ALL-MODULE-PATH" {
                    return true;
                }
            }
        }
    }
    false
}

pub fn finalize_classpath(
    classpath: Vec<PathBuf>,
    client_jar: &Path,
    profile: &VersionJson,
) -> Vec<PathBuf> {
    let empty = std::collections::HashSet::new();
    finalize_classpath_with_known(classpath, client_jar, profile, &empty)
}

fn finalize_classpath_with_known(
    mut classpath: Vec<PathBuf>,
    client_jar: &Path,
    profile: &VersionJson,
    known_ready: &std::collections::HashSet<PathBuf>,
) -> Vec<PathBuf> {
    if !uses_bootstrap_client_loader(profile) {
        classpath.push(client_jar.to_path_buf());
    }
    let mut final_cp = Vec::with_capacity(classpath.len());
    let mut seen_cp = std::collections::HashSet::with_capacity(classpath.len());
    for p in classpath {
        if (known_ready.contains(&p) || p.is_file()) && seen_cp.insert(p.clone()) {
            final_cp.push(p);
        }
    }
    final_cp
}

fn extract_native_jar(jar_path: &Path, dest_dir: &Path, excludes: Option<&[String]>) -> AppResult<()> {
    let file = std::fs::File::open(jar_path)?;
    let mut archive = ZipArchive::new(file)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if entry.is_dir() || name.starts_with("META-INF/") {
            continue;
        }
        if let Some(ex) = excludes {
            if ex.iter().any(|p| name.starts_with(p)) {
                continue;
            }
        }
        let target = safe_join_rel(dest_dir, &name)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        std::fs::write(target, buf)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_maven_coords_and_dedup_keys() {
        assert_eq!(
            maven_coord_to_rel_path("net.fabricmc:fabric-loader:0.16.10").unwrap(),
            "net/fabricmc/fabric-loader/0.16.10/fabric-loader-0.16.10.jar"
        );
        assert_eq!(
            maven_coord_to_rel_path("org.lwjgl:lwjgl:3.3.3:natives-windows").unwrap(),
            "org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar"
        );
        assert_eq!(
            maven_coord_to_rel_path("de.oceanlabs.mcp:mcp_config:1.21.1-20240808.144430@zip")
                .unwrap(),
            "de/oceanlabs/mcp/mcp_config/1.21.1-20240808.144430/mcp_config-1.21.1-20240808.144430.zip"
        );
        assert_eq!(
            maven_group_artifact_key("org.ow2.asm:asm:9.7"),
            "org.ow2.asm:asm"
        );
        assert_eq!(
            maven_group_artifact_key("org.lwjgl:lwjgl:3.3.3:natives-windows"),
            "org.lwjgl:lwjgl:natives-windows"
        );
    }

    #[test]
    fn evaluates_mojang_os_and_feature_rules() {
        let win_only = vec![RuleEntry {
            action: "allow".into(),
            os: Some(OsRule {
                name: Some("windows".into()),
                arch: None,
            }),
            features: None,
        }];
        assert_eq!(rules_match_current_os(&win_only, &[]), cfg!(target_os = "windows"));

        let demo_rule = vec![RuleEntry {
            action: "allow".into(),
            os: None,
            features: Some(HashMap::from([("is_demo_user".into(), true)])),
        }];
        assert!(!rules_match_current_os(&demo_rule, &[]));
        assert!(rules_match_current_os(&demo_rule, &["is_demo_user"]));
    }

    #[test]
    fn skips_vanilla_client_jar_on_classpath_for_bootstraplauncher() {
        let tmp = std::env::temp_dir().join(format!("conq_cp_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let lib_jar = tmp.join("asm.jar");
        let vanilla_jar = tmp.join("1.20.1.jar");
        std::fs::write(&lib_jar, b"jar").unwrap();
        std::fs::write(&vanilla_jar, b"vanilla").unwrap();

        let forge_profile = VersionJson {
            id: "forge-1.20.1".into(),
            inherits_from: Some("1.20.1".into()),
            main_class: Some("cpw.mods.bootstraplauncher.BootstrapLauncher".into()),
            minecraft_arguments: None,
            arguments: None,
            asset_index: None,
            assets: None,
            downloads: None,
            java_version: None,
            libraries: vec![],
            logging: None,
        };
        assert!(uses_bootstrap_client_loader(&forge_profile));
        let forge_cp = finalize_classpath(vec![lib_jar.clone()], &vanilla_jar, &forge_profile);
        assert_eq!(forge_cp, vec![lib_jar.clone()]);

        let fabric_profile = VersionJson {
            main_class: Some("net.fabricmc.loader.impl.launch.knot.KnotClient".into()),
            ..forge_profile
        };
        assert!(!uses_bootstrap_client_loader(&fabric_profile));
        let fabric_cp = finalize_classpath(vec![lib_jar.clone()], &vanilla_jar, &fabric_profile);
        assert_eq!(fabric_cp, vec![lib_jar, vanilla_jar]);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn file_ready_fast_checks_existence_nonzero_and_expected_size() {
        let tmp = std::env::temp_dir().join(format!("conq_fast_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let f = tmp.join("sample.jar");
        assert!(!file_ready_fast(&f, None));

        std::fs::write(&f, b"").unwrap();
        assert!(!file_ready_fast(&f, None));

        std::fs::write(&f, b"12345").unwrap();
        assert!(file_ready_fast(&f, None));
        assert!(file_ready_fast(&f, Some(0)));
        assert!(file_ready_fast(&f, Some(5)));
        assert!(!file_ready_fast(&f, Some(6)));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn asset_stamp_v2_skips_reparse_and_invalidates_cleanly() {
        let tmp = std::env::temp_dir().join(format!("conq_asset_stamp_{}", uuid::Uuid::new_v4()));
        let assets_root = tmp.join("assets");
        std::fs::create_dir_all(assets_root.join("indexes")).unwrap();
        let idx_file = assets_root.join("indexes").join("5.json");
        std::fs::write(&idx_file, b"{\"objects\":{}}").unwrap();
        let idx_size = std::fs::metadata(&idx_file).unwrap().len();

        let h_min = "00112233445566778899aabbccddeeff00112233";
        let h_max = "ff112233445566778899aabbccddeeff00112233";
        for h in [h_min, h_max] {
            let p = assets_root.join("objects").join(&h[..2]).join(h);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"asset-bytes").unwrap();
        }

        let stamp = assets_root.join("indexes").join("5.verified");
        std::fs::write(&stamp, format!("v2|{idx_size}|2|{h_min}|{h_max}")).unwrap();
        assert!(verify_asset_stamp_fast(&stamp, &idx_file, &assets_root));

        // Legacy v1 count-only stamp must invalidate cleanly
        std::fs::write(&stamp, "2").unwrap();
        assert!(!verify_asset_stamp_fast(&stamp, &idx_file, &assets_root));

        // Size mismatch invalidates
        std::fs::write(&stamp, format!("v2|{}|2|{h_min}|{h_max}", idx_size + 1)).unwrap();
        assert!(!verify_asset_stamp_fast(&stamp, &idx_file, &assets_root));

        // Missing sample asset object invalidates
        std::fs::write(&stamp, format!("v2|{idx_size}|2|{h_min}|{h_max}")).unwrap();
        std::fs::remove_file(assets_root.join("objects").join(&h_max[..2]).join(h_max)).unwrap();
        assert!(!verify_asset_stamp_fast(&stamp, &idx_file, &assets_root));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
