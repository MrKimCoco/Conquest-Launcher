use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use serde::Deserialize;
use zip::ZipArchive;

use crate::downloader::{
    download_batch_cancellable, download_file_verified_cancellable, download_file_with_progress,
    is_cancelled, safe_join_rel, ByteProgressSpec, DownloadTask, ProgressCallback,
};
use crate::error::{AppResult, LauncherError};
use crate::models::{DownloadProgressEvent, JavaRuntime};

pub fn required_java_major(mc_version: &str, json_major: Option<u32>) -> u32 {
    if let Some(m) = json_major {
        if m >= 8 {
            return m;
        }
    }
    let clean = mc_version.trim();
    let parts: Vec<u32> = clean
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .take(3)
        .filter_map(|s| s.parse::<u32>().ok())
        .collect();

    if parts.is_empty() {
        return 21;
    }
    let major = parts[0];
    let minor = *parts.get(1).unwrap_or(&0);
    let patch = *parts.get(2).unwrap_or(&0);

    if major >= 26 {
        25
    } else if major == 1 {
        if minor >= 21 || (minor == 20 && patch >= 5) {
            21
        } else if minor >= 17 {
            17
        } else {
            8
        }
    } else {
        21
    }
}

pub fn scan_system_javas(runtimes_root: &Path) -> Vec<JavaRuntime> {
    let mut candidates: BTreeSet<PathBuf> = BTreeSet::new();

    if let Ok(jh) = std::env::var("JAVA_HOME") {
        let exe = PathBuf::from(jh).join("bin").join(java_exe_name());
        if exe.is_file() {
            candidates.insert(exe);
        }
    }

    let search_roots = [
        runtimes_root.to_path_buf(),
        PathBuf::from(r"C:\Program Files\Eclipse Adoptium"),
        PathBuf::from(r"C:\Program Files\Amazon Corretto"),
        PathBuf::from(r"C:\Program Files\Java"),
        PathBuf::from(r"C:\Program Files\Microsoft"),
        PathBuf::from(r"C:\Program Files\Zulu"),
        PathBuf::from(r"C:\Program Files\BellSoft"),
    ];

    for root in &search_roots {
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                let direct = p.join("bin").join(java_exe_name());
                if direct.is_file() {
                    candidates.insert(direct);
                } else if p.is_dir() {
                    if let Ok(sub) = std::fs::read_dir(&p) {
                        for inner in sub.flatten() {
                            let nested = inner.path().join("bin").join(java_exe_name());
                            if nested.is_file() {
                                candidates.insert(nested);
                            }
                        }
                    }
                }
            }
        }
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let exe = dir.join(java_exe_name());
            if exe.is_file() {
                candidates.insert(exe);
            }
        }
    }

    let mut out = Vec::new();
    for exe in candidates {
        if let Some(rt) = probe_java_binary(&exe, exe.starts_with(runtimes_root)) {
            out.push(rt);
        }
    }
    out
}

fn java_exe_name() -> &'static str {
    if cfg!(windows) {
        "java.exe"
    } else {
        "java"
    }
}

pub fn probe_java_binary(exe: &Path, managed: bool) -> Option<JavaRuntime> {
    if !exe.is_file() {
        return None;
    }
    let mut cmd = Command::new(exe);
    cmd.arg("-version");
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let (major, full) = parse_java_version_output(&combined)?;
    let lower = combined.to_ascii_lowercase();
    let vendor = if lower.contains("temurin") {
        "Eclipse Temurin"
    } else if lower.contains("corretto") {
        "Amazon Corretto"
    } else if lower.contains("microsoft") {
        "Microsoft OpenJDK"
    } else if lower.contains("zulu") {
        "Azul Zulu"
    } else if lower.contains("liberica") {
        "BellSoft Liberica"
    } else {
        "OpenJDK"
    };

    let norm_path = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let path_str = norm_path.to_string_lossy().to_string();
    let clean_path = path_str.strip_prefix(r"\\?\").unwrap_or(&path_str).to_string();

    Some(JavaRuntime {
        id: format!("java_{major}_{}", simple_hash(&clean_path)),
        path: clean_path,
        major_version: major,
        full_version: full,
        vendor: vendor.to_string(),
        arch: if combined.contains("64-Bit") {
            "x64".to_string()
        } else {
            "unknown".to_string()
        },
        managed,
    })
}

fn simple_hash(s: &str) -> String {
    use sha1::{Digest, Sha1};
    let h = Sha1::digest(s.as_bytes());
    hex::encode(&h[..4])
}

pub fn parse_java_version_output(output: &str) -> Option<(u32, String)> {
    for line in output.lines() {
        if let Some(q1) = line.find('"') {
            if let Some(q2_rel) = line[q1 + 1..].find('"') {
                let ver_str = &line[q1 + 1..q1 + 1 + q2_rel];
                let nums: Vec<u32> = ver_str
                    .split(|c: char| !c.is_ascii_digit())
                    .filter(|p| !p.is_empty())
                    .filter_map(|p| p.parse::<u32>().ok())
                    .collect();
                if let Some(&first) = nums.first() {
                    let major = if first == 1 {
                        *nums.get(1).unwrap_or(&8)
                    } else {
                        first
                    };
                    return Some((major, ver_str.to_string()));
                }
            }
        }
    }
    None
}

#[derive(Debug, Deserialize)]
struct AdoptiumAsset {
    binary: Option<AdoptiumBinary>,
}

#[derive(Debug, Deserialize)]
struct AdoptiumBinary {
    package: Option<AdoptiumPackage>,
}

#[derive(Debug, Deserialize)]
struct AdoptiumPackage {
    name: String,
    link: String,
    checksum: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AzulZuluPackage {
    #[serde(default)]
    name: String,
    download_url: String,
    #[serde(default)]
    sha256_hash: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MojangRuntimeItem {
    manifest: MojangRuntimeManifestRef,
}

#[derive(Debug, Deserialize)]
struct MojangRuntimeManifestRef {
    url: String,
}

#[derive(Debug, Deserialize)]
struct MojangRuntimeFilesDoc {
    #[serde(default)]
    files: HashMap<String, MojangRuntimeFileEntry>,
}

#[derive(Debug, Deserialize)]
struct MojangRuntimeFileEntry {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    downloads: Option<MojangRuntimeDownloads>,
}

#[derive(Debug, Deserialize)]
struct MojangRuntimeDownloads {
    raw: Option<MojangRuntimeRaw>,
}

#[derive(Debug, Deserialize)]
struct MojangRuntimeRaw {
    url: String,
    #[serde(default)]
    sha1: Option<String>,
}

pub fn mojang_runtime_key_for_major(major: u32) -> Option<&'static str> {
    match major {
        25 => None, // Wait until Mojang adds runtime-epsilon; use Temurin fallback
        21 => Some("java-runtime-delta"),
        17 => Some("java-runtime-gamma"),
        16 => Some("java-runtime-alpha"),
        8 => Some("jre-legacy"),
        _ => None,
    }
}

pub async fn install_java_from_source(
    client: &reqwest::Client,
    major: u32,
    source: &str,
    runtimes_root: &Path,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<JavaRuntime> {
    match source.trim().to_ascii_lowercase().as_str() {
        "zulu" => {
            install_zulu_java(client, major, runtimes_root, task_id, progress, cancel).await
        }
        "mojang" => {
            if let Some(key) = mojang_runtime_key_for_major(major) {
                if let Ok(rt) =
                    install_mojang_java(client, major, key, runtimes_root, task_id, progress.clone(), cancel.clone())
                        .await
                {
                    return Ok(rt);
                }
            }
            install_adoptium_java(client, major, runtimes_root, task_id, progress, cancel).await
        }
        _ => install_adoptium_java(client, major, runtimes_root, task_id, progress, cancel).await,
    }
}

async fn install_mojang_java(
    client: &reqwest::Client,
    major: u32,
    runtime_key: &str,
    runtimes_root: &Path,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<JavaRuntime> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    let all_url = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
    let root_json: serde_json::Value = client.get(all_url).send().await?.error_for_status()?.json().await?;
    let list_val = root_json
        .get("windows-x64")
        .and_then(|v| v.get(runtime_key))
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .cloned()
        .ok_or_else(|| LauncherError::NotFound(format!("No Mojang Windows x64 runtime entry for Java {major}")))?;
    let item: MojangRuntimeItem = serde_json::from_value(list_val)?;
    let files_doc: MojangRuntimeFilesDoc = client
        .get(&item.manifest.url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let target_dir = runtimes_root.join(format!("java-{major}"));
    if target_dir.exists() {
        let _ = std::fs::remove_dir_all(&target_dir);
    }
    std::fs::create_dir_all(&target_dir)?;

    let mut tasks = Vec::new();
    for (rel, entry) in files_doc.files {
        let dest = safe_join_rel(&target_dir, &rel)?;
        if entry.kind == "directory" {
            std::fs::create_dir_all(&dest)?;
            continue;
        }
        if let Some(raw) = entry.downloads.and_then(|d| d.raw) {
            tasks.push(DownloadTask {
                url: raw.url,
                dest,
                sha1: raw.sha1,
                sha512: None,
                sha256: None,
                display_name: rel,
            });
        }
    }

    download_batch_cancellable(
        client,
        tasks,
        10,
        task_id,
        &format!("Downloading Mojang Java {major}"),
        progress.clone(),
        cancel,
    )
    .await?;

    let exe = target_dir.join("bin").join(java_exe_name());
    probe_java_binary(&exe, true).ok_or_else(|| {
        LauncherError::Other(format!(
            "Downloaded Mojang Java {major} at {} failed version probe",
            exe.display()
        ))
    })
}

async fn install_zulu_java(
    client: &reqwest::Client,
    major: u32,
    runtimes_root: &Path,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<JavaRuntime> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    let url = format!(
        "https://api.azul.com/metadata/v1/zulu/packages/?java_version={major}&os=windows&arch=x86&hw_bitness=64&ext=zip&java_package_type=jre&latest=true"
    );
    let pkgs: Vec<AzulZuluPackage> = client.get(&url).send().await?.error_for_status()?.json().await?;
    let pkg = pkgs
        .into_iter()
        .find(|p| p.download_url.ends_with(".zip") || p.name.ends_with(".zip"))
        .ok_or_else(|| {
            LauncherError::NotFound(format!("No Windows ZIP package found for Azul Zulu Java {major}"))
        })?;

    download_and_extract_java_zip(
        client,
        major,
        &format!("zulu-java-{major}.zip"),
        &pkg.name,
        &pkg.download_url,
        pkg.sha256_hash.as_deref(),
        "Azul Zulu",
        runtimes_root,
        task_id,
        progress,
        cancel,
    )
    .await
}

pub async fn install_adoptium_java(
    client: &reqwest::Client,
    major: u32,
    runtimes_root: &Path,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<JavaRuntime> {
    if is_cancelled(cancel.as_ref()) {
        return Err(LauncherError::Cancelled);
    }
    let url = format!(
        "https://api.adoptium.net/v3/assets/latest/{major}/hotspot?architecture=x64&image_type=jdk&os=windows&vendor=eclipse"
    );
    let assets_res = client.get(&url).send().await;
    let pkg_opt = match assets_res {
        Ok(r) if r.status().is_success() => r
            .json::<Vec<AdoptiumAsset>>()
            .await
            .ok()
            .and_then(|list| {
                list.into_iter()
                    .filter_map(|a| a.binary?.package)
                    .find(|p| p.name.ends_with(".zip"))
            }),
        _ => None,
    };

    let Some(pkg) = pkg_opt else {
        // Fallback to Azul Zulu (e.g., Java 16 which Adoptium retired)
        return install_zulu_java(client, major, runtimes_root, task_id, progress, cancel).await;
    };

    download_and_extract_java_zip(
        client,
        major,
        &format!("adoptium-java-{major}.zip"),
        &pkg.name,
        &pkg.link,
        pkg.checksum.as_deref(),
        "Adoptium Temurin",
        runtimes_root,
        task_id,
        progress,
        cancel,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn download_and_extract_java_zip(
    client: &reqwest::Client,
    major: u32,
    zip_filename: &str,
    pkg_name: &str,
    download_url: &str,
    sha256_checksum: Option<&str>,
    source_label: &str,
    runtimes_root: &Path,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<JavaRuntime> {
    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Downloading {source_label} Java {major}"),
            completed: 0,
            total: 2,
            current_file: pkg_name.to_string(),
            percent: 10.0,
        });
    }

    let zip_dest = runtimes_root.join(zip_filename);
    if let Some(cb) = progress.clone() {
        download_file_with_progress(
            client,
            download_url,
            &zip_dest,
            None,
            None,
            sha256_checksum,
            ByteProgressSpec {
                task_id: task_id.to_string(),
                stage: format!("Downloading {source_label} Java {major}"),
                display_name: pkg_name.to_string(),
                percent_start: 10.0,
                percent_end: 65.0,
                callback: cb,
            },
            cancel.as_ref(),
        )
        .await?;
    } else {
        download_file_verified_cancellable(
            client,
            download_url,
            &zip_dest,
            None,
            None,
            sha256_checksum,
            cancel.as_ref(),
        )
        .await?;
    }

    if is_cancelled(cancel.as_ref()) {
        let _ = std::fs::remove_file(&zip_dest);
        return Err(LauncherError::Cancelled);
    }

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Extracting {source_label} Java {major}"),
            completed: 1,
            total: 2,
            current_file: pkg_name.to_string(),
            percent: 65.0,
        });
    }

    let target_dir = runtimes_root.join(format!("java-{major}"));
    if target_dir.exists() {
        let _ = std::fs::remove_dir_all(&target_dir);
    }
    std::fs::create_dir_all(&target_dir)?;

    let file = std::fs::File::open(&zip_dest)?;
    let mut archive = ZipArchive::new(file)?;
    for i in 0..archive.len() {
        if is_cancelled(cancel.as_ref()) {
            let _ = std::fs::remove_file(&zip_dest);
            let _ = std::fs::remove_dir_all(&target_dir);
            return Err(LauncherError::Cancelled);
        }
        let mut entry = archive.by_index(i)?;
        let raw_name = entry.name().to_string();
        // Strip top-level jdk-* folder cleanly
        let stripped = raw_name
            .split_once('/')
            .map(|(_, rest)| rest)
            .unwrap_or(&raw_name);
        if stripped.is_empty() {
            continue;
        }
        let out_path = safe_join_rel(&target_dir, stripped)?;
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out_file = std::fs::File::create(&out_path)?;
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf)?;
            std::io::Write::write_all(&mut out_file, &buf)?;
        }
    }
    let _ = std::fs::remove_file(&zip_dest);

    let exe = target_dir.join("bin").join(java_exe_name());
    let rt = probe_java_binary(&exe, true).ok_or_else(|| {
        LauncherError::Other(format!(
            "Extracted Java {major} at {} failed version probe",
            exe.display()
        ))
    })?;

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Java {major} ready"),
            completed: 2,
            total: 2,
            current_file: rt.path.clone(),
            percent: 100.0,
        });
    }

    Ok(rt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_legacy_and_modern_java_versions() {
        let legacy = "java version \"1.8.0_401\"\nJava(TM) SE Runtime Environment";
        assert_eq!(parse_java_version_output(legacy), Some((8, "1.8.0_401".into())));

        let modern = "openjdk version \"25.0.5\" 2026-01-20 LTS\nOpenJDK 64-Bit Server VM Corretto-25.0.5";
        assert_eq!(parse_java_version_output(modern), Some((25, "25.0.5".into())));
    }

    #[test]
    fn maps_mojang_runtime_keys_by_major() {
        assert_eq!(mojang_runtime_key_for_major(8), Some("jre-legacy"));
        assert_eq!(mojang_runtime_key_for_major(16), Some("java-runtime-alpha"));
        assert_eq!(mojang_runtime_key_for_major(17), Some("java-runtime-gamma"));
        assert_eq!(mojang_runtime_key_for_major(21), Some("java-runtime-delta"));
        assert_eq!(mojang_runtime_key_for_major(25), None);
    }

    #[test]
    fn resolves_required_java_major_across_mc_eras() {
        assert_eq!(required_java_major("1.12.2", None), 8);
        assert_eq!(required_java_major("1.16.5", None), 8);
        assert_eq!(required_java_major("1.20.1", None), 17);
        assert_eq!(required_java_major("1.21.1", None), 21);
        assert_eq!(required_java_major("26.3", None), 25);
        assert_eq!(required_java_major("26.3", Some(25)), 25);
    }
}
