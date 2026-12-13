use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Deserialize;
use zip::ZipArchive;

use crate::downloader::{
    download_batch_cancellable, download_file_verified_cancellable, is_cancelled, safe_join_rel,
    DownloadTask, ProgressCallback,
};
use crate::error::{AppResult, LauncherError};
use crate::models::{DownloadProgressEvent, LoaderVersionEntry, ModLoader};
use crate::mojang::{
    fetch_vanilla_version_json, maven_coord_to_rel_path, maven_group_artifact_key,
    DownloadArtifact, LibraryDownloads, LibraryEntry, VersionArguments, VersionJson,
};

#[derive(Debug, Deserialize)]
struct FabricLoaderMetaRow {
    loader: FabricLoaderVersionObj,
}

#[derive(Debug, Deserialize)]
struct FabricLoaderVersionObj {
    version: String,
    #[serde(default)]
    stable: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct QuiltLoaderMetaRow {
    loader: FabricLoaderVersionObj,
}

pub fn parse_maven_metadata_versions(xml_text: &str) -> AppResult<Vec<String>> {
    let mut reader = Reader::from_str(xml_text);
    reader.config_mut().trim_text(true);
    let mut in_version = false;
    let mut versions = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"version" => {
                in_version = true;
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"version" => {
                in_version = false;
            }
            Ok(Event::Text(t)) if in_version => {
                let val = t
                    .unescape()
                    .map_err(|e| LauncherError::Xml(e.to_string()))?
                    .trim()
                    .to_string();
                if !val.is_empty() {
                    versions.push(val);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(LauncherError::Xml(e.to_string())),
            _ => {}
        }
    }
    Ok(versions)
}

pub fn filter_neoforge_versions_for_mc(all_versions: &[String], mc_version: &str) -> Vec<LoaderVersionEntry> {
    let clean = mc_version.trim();
    // Classic 1.21.1 -> prefix "21.1."; modern 26.3 -> prefix "26.3."
    let prefix_without_one = clean
        .strip_prefix("1.")
        .map(|rest| format!("{rest}."))
        .unwrap_or_else(|| format!("{clean}."));

    let mut matched: Vec<LoaderVersionEntry> = all_versions
        .iter()
        .filter(|v| v.starts_with(&prefix_without_one) || v.starts_with(&format!("{clean}.")))
        .rev()
        .map(|v| LoaderVersionEntry {
            version: v.clone(),
            stable: !v.contains("beta") && !v.contains("alpha"),
        })
        .collect();

    // Fallback for major-only tags like "1.21" matching "21.0.*"
    if matched.is_empty() && clean.starts_with("1.") && clean.matches('.').count() == 1 {
        let p0 = format!("{}.0.", clean.trim_start_matches("1."));
        matched = all_versions
            .iter()
            .filter(|v| v.starts_with(&p0))
            .rev()
            .map(|v| LoaderVersionEntry {
                version: v.clone(),
                stable: !v.contains("beta"),
            })
            .collect();
    }
    matched
}

pub fn filter_forge_versions_for_mc(all_versions: &[String], mc_version: &str) -> Vec<LoaderVersionEntry> {
    let prefix = format!("{}-", mc_version.trim());
    all_versions
        .iter()
        .filter(|v| v.starts_with(&prefix))
        .rev()
        .map(|v| LoaderVersionEntry {
            version: v.strip_prefix(&prefix).unwrap_or(v).to_string(),
            stable: !v.contains("beta"),
        })
        .collect()
}

pub async fn list_loader_versions(
    client: &reqwest::Client,
    loader_str: &str,
    mc_version: &str,
) -> AppResult<Vec<LoaderVersionEntry>> {
    match ModLoader::from_str_lossy(loader_str) {
        ModLoader::Vanilla => Ok(vec![]),
        ModLoader::Fabric => {
            let url = format!(
                "https://meta.fabricmc.net/v2/versions/loader/{}",
                urlencoding::encode(mc_version)
            );
            let rows: Vec<FabricLoaderMetaRow> =
                client.get(url).send().await?.error_for_status()?.json().await?;
            Ok(rows
                .into_iter()
                .map(|r| LoaderVersionEntry {
                    version: r.loader.version,
                    stable: r.loader.stable.unwrap_or(true),
                })
                .collect())
        }
        ModLoader::Quilt => {
            let url = format!(
                "https://meta.quiltmc.org/v3/versions/loader/{}",
                urlencoding::encode(mc_version)
            );
            let rows: Vec<QuiltLoaderMetaRow> =
                client.get(url).send().await?.error_for_status()?.json().await?;
            Ok(rows
                .into_iter()
                .map(|r| LoaderVersionEntry {
                    version: r.loader.version,
                    stable: r.loader.stable.unwrap_or(true),
                })
                .collect())
        }
        ModLoader::NeoForge => {
            let xml = client
                .get("https://maven.neoforged.net/releases/net/neoforged/neoforge/maven-metadata.xml")
                .send()
                .await?
                .error_for_status()?
                .text()
                .await?;
            let all = parse_maven_metadata_versions(&xml)?;
            Ok(filter_neoforge_versions_for_mc(&all, mc_version))
        }
        ModLoader::Forge => {
            let xml = client
                .get("https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml")
                .send()
                .await?
                .error_for_status()?
                .text()
                .await?;
            let all = parse_maven_metadata_versions(&xml)?;
            Ok(filter_forge_versions_for_mc(&all, mc_version))
        }
    }
}

pub fn merge_loader_profile(vanilla: &VersionJson, overlay: &VersionJson) -> VersionJson {
    // Loader libraries come FIRST so their ASM/Guava/Mixin/etc win on classpath deduplication.
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut merged_libs: Vec<LibraryEntry> = Vec::new();

    for lib in overlay.libraries.iter().chain(vanilla.libraries.iter()) {
        let key = maven_group_artifact_key(&lib.name);
        if seen_keys.insert(key) {
            merged_libs.push(lib.clone());
        }
    }

    let merged_args = match (&vanilla.arguments, &overlay.arguments) {
        (Some(va), Some(oa)) => {
            let mut game = va.game.clone();
            game.extend(oa.game.clone());
            let mut jvm = va.jvm.clone();
            jvm.extend(oa.jvm.clone());
            Some(VersionArguments { game, jvm })
        }
        (Some(va), None) => Some(va.clone()),
        (None, Some(oa)) => Some(oa.clone()),
        (None, None) => None,
    };

    VersionJson {
        id: overlay.id.clone(),
        inherits_from: Some(vanilla.id.clone()),
        main_class: overlay
            .main_class
            .clone()
            .or_else(|| vanilla.main_class.clone()),
        minecraft_arguments: overlay
            .minecraft_arguments
            .clone()
            .or_else(|| vanilla.minecraft_arguments.clone()),
        arguments: merged_args,
        asset_index: vanilla.asset_index.clone(),
        assets: vanilla.assets.clone(),
        downloads: vanilla.downloads.clone(),
        java_version: overlay
            .java_version
            .clone()
            .or_else(|| vanilla.java_version.clone()),
        libraries: merged_libs,
        logging: overlay
            .logging
            .clone()
            .or_else(|| vanilla.logging.clone()),
    }
}

#[derive(Debug, Deserialize)]
struct InstallProfile {
    version: Option<String>,
    #[serde(default)]
    libraries: Vec<LibraryEntry>,
    #[serde(default)]
    data: HashMap<String, DataEntry>,
    #[serde(default)]
    processors: Vec<ProcessorEntry>,
}

#[derive(Debug, Deserialize)]
struct DataEntry {
    client: String,
    #[allow(dead_code)]
    server: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProcessorEntry {
    #[serde(default)]
    sides: Vec<String>,
    jar: String,
    #[serde(default)]
    classpath: Vec<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    outputs: Option<HashMap<String, String>>,
}

pub async fn resolve_and_prepare_loader(
    client: &reqwest::Client,
    meta_root: &Path,
    loader_str: &str,
    mc_version: &str,
    requested_loader_version: Option<&str>,
    java_exe: Option<&Path>,
    concurrency: usize,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<(VersionJson, VersionJson, Option<String>)> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    let vanilla = fetch_vanilla_version_json(client, meta_root, mc_version).await?;
    resolve_and_prepare_loader_with_vanilla(
        client,
        meta_root,
        loader_str,
        &vanilla.id.clone(),
        vanilla,
        requested_loader_version,
        java_exe,
        concurrency,
        task_id,
        progress,
        cancel,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn resolve_and_prepare_loader_with_vanilla(
    client: &reqwest::Client,
    meta_root: &Path,
    loader_str: &str,
    mc_version: &str,
    vanilla: VersionJson,
    requested_loader_version: Option<&str>,
    java_exe: Option<&Path>,
    concurrency: usize,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<(VersionJson, VersionJson, Option<String>)> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    let loader = ModLoader::from_str_lossy(loader_str);

    if loader == ModLoader::Vanilla {
        return Ok((vanilla.clone(), vanilla, None));
    }

    let resolved_ver = if let Some(v) = requested_loader_version.filter(|s| !s.trim().is_empty()) {
        v.trim().to_string()
    } else {
        let all = list_loader_versions(client, loader_str, mc_version).await?;
        all.iter()
            .find(|v| v.stable)
            .or_else(|| all.first())
            .map(|v| v.version.clone())
            .ok_or_else(|| {
                LauncherError::NotFound(format!(
                    "No {} loader builds found for Minecraft {mc_version}",
                    loader.display_name()
                ))
            })?
    };

    let profile_dir = meta_root
        .join("profiles")
        .join(format!("{}-{mc_version}-{resolved_ver}", loader.as_str()));
    let merged_json_path = profile_dir.join("merged.json");
    if merged_json_path.is_file() {
        let text = std::fs::read_to_string(&merged_json_path)?;
        if let Ok(parsed) = serde_json::from_str::<VersionJson>(&text) {
            return Ok((parsed, vanilla, Some(resolved_ver)));
        }
    }

    std::fs::create_dir_all(&profile_dir)?;

    let overlay = match loader {
        ModLoader::Vanilla => unreachable!(),
        ModLoader::Fabric => {
            let url = format!(
                "https://meta.fabricmc.net/v2/versions/loader/{}/{}/profile/json",
                urlencoding::encode(mc_version),
                urlencoding::encode(&resolved_ver)
            );
            client.get(url).send().await?.error_for_status()?.json::<VersionJson>().await?
        }
        ModLoader::Quilt => {
            let url = format!(
                "https://meta.quiltmc.org/v3/versions/loader/{}/{}/profile/json",
                urlencoding::encode(mc_version),
                urlencoding::encode(&resolved_ver)
            );
            client.get(url).send().await?.error_for_status()?.json::<VersionJson>().await?
        }
        ModLoader::NeoForge | ModLoader::Forge => {
            let java_bin = java_exe.ok_or_else(|| {
                LauncherError::Validation(format!(
                    "Java runtime is required to install {} processors",
                    loader.display_name()
                ))
            })?;
            install_forge_or_neoforge(
                client,
                meta_root,
                &loader,
                mc_version,
                &resolved_ver,
                &vanilla,
                java_bin,
                concurrency,
                task_id,
                progress,
                cancel,
            )
            .await?
        }
    };

    let merged = merge_loader_profile(&vanilla, &overlay);
    std::fs::write(&merged_json_path, serde_json::to_string_pretty(&merged)?)?;
    Ok((merged, vanilla, Some(resolved_ver)))
}

async fn install_forge_or_neoforge(
    client: &reqwest::Client,
    meta_root: &Path,
    loader: &ModLoader,
    mc_version: &str,
    loader_version: &str,
    vanilla: &VersionJson,
    java_exe: &Path,
    concurrency: usize,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<VersionJson> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    let installer_dir = meta_root.join("installers");
    let lib_root = meta_root.join("libraries");
    std::fs::create_dir_all(&installer_dir)?;
    std::fs::create_dir_all(&lib_root)?;

    let (installer_url, installer_name) = match loader {
        ModLoader::NeoForge => (
            format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{loader_version}/neoforge-{loader_version}-installer.jar"),
            format!("neoforge-{loader_version}-installer.jar"),
        ),
        ModLoader::Forge => {
            let full_ver = if loader_version.starts_with(&format!("{mc_version}-")) {
                loader_version.to_string()
            } else {
                format!("{mc_version}-{loader_version}")
            };
            (
                format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{full_ver}/forge-{full_ver}-installer.jar"),
                format!("forge-{full_ver}-installer.jar"),
            )
        }
        _ => unreachable!(),
    };

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Downloading {} {loader_version} installer", loader.display_name()),
            completed: 0,
            total: 3,
            current_file: installer_name.clone(),
            percent: 15.0,
        });
    }

    let installer_jar = installer_dir.join(&installer_name);
    if !crate::mojang::file_ready_fast(&installer_jar, None) {
        download_file_verified_cancellable(
            client,
            &installer_url,
            &installer_jar,
            None,
            None,
            None,
            cancel.as_ref(),
        )
        .await?;
    }

    let mut archive = ZipArchive::new(std::fs::File::open(&installer_jar)?)?;
    // Extract embedded maven/* files directly into meta/libraries/ (some Forge/NeoForge jars bundle local patches here)
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if let Some(rel) = name.strip_prefix("maven/") {
            if rel.is_empty() || entry.is_dir() {
                continue;
            }
            let dest = safe_join_rel(&lib_root, rel)?;
            if !dest.is_file() {
                if let Some(p) = dest.parent() {
                    std::fs::create_dir_all(p)?;
                }
                let mut buf = Vec::new();
                entry.read_to_end(&mut buf)?;
                std::fs::write(&dest, buf)?;
            }
        }
    }

    let profile_text = read_zip_text(&installer_jar, "install_profile.json")?;
    let profile_val: serde_json::Value = serde_json::from_str(&profile_text)?;

    // Check legacy Forge pre-1.13 install_profile format (`versionInfo`) vs modern format (`version.json` + processors)
    if let Some(ver_info) = profile_val.get("versionInfo") {
        let mut overlay: VersionJson = serde_json::from_value(ver_info.clone())?;
        // Modernize library URLs if needed
        for lib in &mut overlay.libraries {
            if lib.url.is_none() && lib.downloads.is_none() {
                let rel = maven_coord_to_rel_path(&lib.name)?;
                let dest = safe_join_rel(&lib_root, &rel)?;
                if !dest.is_file() {
                    lib.url = Some("https://maven.minecraftforge.net/".into());
                }
            }
        }
        return Ok(overlay);
    }

    let install_profile: InstallProfile = serde_json::from_value(profile_val)?;
    let version_text = read_zip_text(&installer_jar, "version.json")?;
    let mut overlay: VersionJson = serde_json::from_str(&version_text)?;
    if overlay.id.is_empty() {
        if let Some(v) = install_profile.version {
            overlay.id = v;
        }
    }

    // Download processor libraries required by install_profile
    let mut proc_tasks = Vec::new();
    for lib in &install_profile.libraries {
        let default_rel = maven_coord_to_rel_path(&lib.name)?;
        let art = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref());
        let rel = art.and_then(|a| a.path.clone()).unwrap_or(default_rel);
        let dest = safe_join_rel(&lib_root, &rel)?;
        if dest.is_file() {
            continue;
        }
        if let Some(url) = art.map(|a| a.url.as_str()).filter(|u| !u.is_empty()) {
            proc_tasks.push(DownloadTask {
                url: url.to_string(),
                dest,
                sha1: art.and_then(|a| a.sha1.clone()),
                sha512: None,
                sha256: None,
                display_name: rel,
            });
        }
    }
    if !proc_tasks.is_empty() {
        download_batch_cancellable(
            client,
            proc_tasks,
            concurrency,
            task_id,
            &format!("Fetching {} processor libraries", loader.display_name()),
            progress.clone(),
            cancel.clone(),
        )
        .await?;
    }

    // Ensure vanilla client.jar is present before running processors
    let client_jar = meta_root
        .join("versions")
        .join(&vanilla.id)
        .join(format!("{}.jar", vanilla.id));
    if let Some(dl) = vanilla.downloads.as_ref().and_then(|d| d.client.as_ref()) {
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

    // Extract any installer `/data/*` entries if referenced cleanly
    let work_data_dir = meta_root
        .join("install_data")
        .join(format!("{}-{loader_version}", loader.as_str()));
    std::fs::create_dir_all(&work_data_dir)?;
    {
        let mut arch = ZipArchive::new(std::fs::File::open(&installer_jar)?)?;
        for i in 0..arch.len() {
            let mut e = arch.by_index(i)?;
            let name = e.name().to_string();
            if let Some(rel) = name.strip_prefix("data/") {
                if rel.is_empty() || e.is_dir() {
                    continue;
                }
                let out = safe_join_rel(&work_data_dir, rel)?;
                if let Some(p) = out.parent() {
                    std::fs::create_dir_all(p)?;
                }
                let mut buf = Vec::new();
                e.read_to_end(&mut buf)?;
                std::fs::write(out, buf)?;
            }
        }
    }

    let mut data_map: HashMap<String, String> = HashMap::new();
    data_map.insert(
        "MINECRAFT_JAR".into(),
        client_jar.to_string_lossy().to_string(),
    );
    data_map.insert("SIDE".into(), "client".into());
    data_map.insert(
        "INSTALLER".into(),
        installer_jar.to_string_lossy().to_string(),
    );
    data_map.insert("ROOT".into(), meta_root.to_string_lossy().to_string());
    data_map.insert(
        "LIBRARY_DIR".into(),
        lib_root.to_string_lossy().to_string(),
    );

    for (k, entry) in &install_profile.data {
        let resolved = resolve_data_token(&entry.client, &lib_root, &work_data_dir)?;
        data_map.insert(k.clone(), resolved);
    }

    let total_procs = install_profile.processors.len().max(1);
    for (idx, proc_entry) in install_profile.processors.iter().enumerate() {
        if is_cancelled(cancel.as_ref()) {
            return Err(LauncherError::Cancelled);
        }
        if !proc_entry.sides.is_empty() && !proc_entry.sides.iter().any(|s| s == "client") {
            continue;
        }
        if let Some(cb) = &progress {
            cb(DownloadProgressEvent {
                task_id: task_id.to_string(),
                stage: format!(
                    "Patching {} ({}/{})",
                    loader.display_name(),
                    idx + 1,
                    total_procs
                ),
                completed: idx + 1,
                total: total_procs,
                current_file: proc_entry.jar.clone(),
                percent: 40.0 + ((idx + 1) as f64 / total_procs as f64) * 55.0,
            });
        }

        // Skip processor if all declared outputs already exist and match SHA-1
        if let Some(outputs) = &proc_entry.outputs {
            let mut all_valid = !outputs.is_empty();
            for (k_tmpl, v_tmpl) in outputs {
                let p_str = substitute_tokens(k_tmpl, &data_map, &lib_root)?;
                let expected_sha = substitute_tokens(v_tmpl, &data_map, &lib_root)?
                    .trim_matches('\'')
                    .to_string();
                let out_path = Path::new(&p_str);
                if !crate::downloader::file_matches_hashes(
                    out_path,
                    Some(&expected_sha),
                    None,
                    None,
                )? {
                    all_valid = false;
                    break;
                }
            }
            if all_valid {
                continue;
            }
        }

        let main_jar = safe_join_rel(&lib_root, &maven_coord_to_rel_path(&proc_entry.jar)?)?;
        let main_class = read_jar_main_class(&main_jar)?;
        let mut cp_parts = vec![main_jar.to_string_lossy().to_string()];
        for c in &proc_entry.classpath {
            let p = safe_join_rel(&lib_root, &maven_coord_to_rel_path(c)?)?;
            cp_parts.push(p.to_string_lossy().to_string());
        }
        let cp_sep = if cfg!(windows) { ";" } else { ":" };
        let cp_str = cp_parts.join(cp_sep);

        let mut args = Vec::with_capacity(proc_entry.args.len());
        for a in &proc_entry.args {
            args.push(substitute_tokens(a, &data_map, &lib_root)?);
        }

        let java_owned = java_exe.to_path_buf();
        let cp_owned = cp_str.clone();
        let main_owned = main_class.clone();
        let args_owned = args.clone();
        let output = tokio::task::spawn_blocking(move || {
            let mut cmd = Command::new(&java_owned);
            cmd.arg("-cp").arg(&cp_owned).arg(&main_owned).args(&args_owned);
            #[cfg(windows)]
            {
                cmd.creation_flags(0x0800_0000);
            }
            cmd.output()
        })
        .await
        .map_err(|e| LauncherError::Other(format!("Processor task join failed: {e}")))??;
        if !output.status.success() {
            let err_tail = String::from_utf8_lossy(&output.stderr);
            return Err(LauncherError::Other(format!(
                "{} processor {} failed: {}",
                loader.display_name(),
                proc_entry.jar,
                err_tail.lines().rev().take(6).collect::<Vec<_>>().join(" | ")
            )));
        }
    }

    // Ensure all overlay libraries have explicit local artifact references cleanly resolved
    for lib in &mut overlay.libraries {
        if lib.downloads.is_none() && lib.url.is_none() {
            let rel = maven_coord_to_rel_path(&lib.name)?;
            let local_file = safe_join_rel(&lib_root, &rel)?;
            if local_file.is_file() {
                lib.downloads = Some(LibraryDownloads {
                    artifact: Some(DownloadArtifact {
                        sha1: None,
                        size: None,
                        url: String::new(),
                        path: Some(rel),
                    }),
                    classifiers: None,
                });
            }
        }
    }

    Ok(overlay)
}

fn resolve_data_token(raw: &str, lib_root: &Path, work_data_dir: &Path) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') && trimmed.ends_with(']') {
        let coord = &trimmed[1..trimmed.len() - 1];
        let p = safe_join_rel(lib_root, &maven_coord_to_rel_path(coord)?)?;
        return Ok(p.to_string_lossy().to_string());
    }
    if trimmed.starts_with('/') {
        let rel = trimmed.trim_start_matches('/');
        if let Some(stripped) = rel.strip_prefix("data/") {
            let p = safe_join_rel(work_data_dir, stripped)?;
            return Ok(p.to_string_lossy().to_string());
        }
        return Ok(safe_join_rel(work_data_dir, rel)?.to_string_lossy().to_string());
    }
    Ok(trimmed.trim_matches('\'').to_string())
}

fn substitute_tokens(
    raw: &str,
    data_map: &HashMap<String, String>,
    lib_root: &Path,
) -> AppResult<String> {
    let mut out = raw.to_string();
    for (k, v) in data_map {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    if out.starts_with('[') && out.ends_with(']') {
        let coord = &out[1..out.len() - 1];
        let p = safe_join_rel(lib_root, &maven_coord_to_rel_path(coord)?)?;
        return Ok(p.to_string_lossy().to_string());
    }
    Ok(out)
}

fn read_zip_text(zip_path: &Path, entry_name: &str) -> AppResult<String> {
    let mut arch = ZipArchive::new(std::fs::File::open(zip_path)?)?;
    let mut entry = arch.by_name(entry_name).map_err(|_| {
        LauncherError::NotFound(format!(
            "Entry '{entry_name}' not found inside {}",
            zip_path.display()
        ))
    })?;
    let mut s = String::new();
    entry.read_to_string(&mut s)?;
    Ok(s)
}

fn read_jar_main_class(jar_path: &Path) -> AppResult<String> {
    let mf = read_zip_text(jar_path, "META-INF/MANIFEST.MF")?;
    for line in mf.lines() {
        if let Some(rest) = line.strip_prefix("Main-Class:") {
            return Ok(rest.trim().to_string());
        }
    }
    Err(LauncherError::NotFound(format!(
        "Main-Class missing in {}",
        jar_path.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_neoforge_and_forge_maven_xml() {
        let sample_nf = r#"
        <metadata><versioning><versions>
          <version>20.4.237</version>
          <version>21.1.72</version>
          <version>21.1.73-beta</version>
          <version>26.3.1</version>
        </versions></versioning></metadata>"#;
        let all = parse_maven_metadata_versions(sample_nf).unwrap();
        let for_211 = filter_neoforge_versions_for_mc(&all, "1.21.1");
        assert_eq!(for_211.len(), 2);
        assert_eq!(for_211[0].version, "21.1.73-beta");
        assert!(!for_211[0].stable);
        assert_eq!(for_211[1].version, "21.1.72");
        assert!(for_211[1].stable);

        let for_263 = filter_neoforge_versions_for_mc(&all, "26.3");
        assert_eq!(for_263.len(), 1);
        assert_eq!(for_263[0].version, "26.3.1");

        let sample_fg = vec!["1.20.1-47.3.0".into(), "1.21.1-52.0.1".into()];
        let fg20 = filter_forge_versions_for_mc(&sample_fg, "1.20.1");
        assert_eq!(fg20.len(), 1);
        assert_eq!(fg20[0].version, "47.3.0");
    }

    #[test]
    fn deduplicates_classpath_libraries_favoring_loader_overlay() {
        let vanilla = VersionJson {
            id: "1.21.1".into(),
            inherits_from: None,
            main_class: Some("net.minecraft.client.main.Main".into()),
            minecraft_arguments: None,
            arguments: None,
            asset_index: None,
            assets: None,
            downloads: None,
            java_version: None,
            libraries: vec![
                LibraryEntry {
                    name: "org.ow2.asm:asm:9.6".into(),
                    downloads: None,
                    url: None,
                    rules: vec![],
                    natives: None,
                    extract: None,
                },
                LibraryEntry {
                    name: "com.google.guava:guava:32.1.2-jre".into(),
                    downloads: None,
                    url: None,
                    rules: vec![],
                    natives: None,
                    extract: None,
                },
            ],
            logging: None,
        };
        let overlay = VersionJson {
            id: "fabric-0.16.10".into(),
            inherits_from: Some("1.21.1".into()),
            main_class: Some("net.fabricmc.loader.impl.launch.knot.KnotClient".into()),
            minecraft_arguments: None,
            arguments: None,
            asset_index: None,
            assets: None,
            downloads: None,
            java_version: None,
            libraries: vec![LibraryEntry {
                name: "org.ow2.asm:asm:9.7".into(),
                downloads: None,
                url: None,
                rules: vec![],
                natives: None,
                extract: None,
            }],
            logging: None,
        };

        let merged = merge_loader_profile(&vanilla, &overlay);
        assert_eq!(merged.libraries.len(), 2);
        assert_eq!(merged.libraries[0].name, "org.ow2.asm:asm:9.7");
        assert_eq!(merged.libraries[1].name, "com.google.guava:guava:32.1.2-jre");
    }
}
