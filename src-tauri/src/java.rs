use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use flate2::read::GzDecoder;
use serde::Deserialize;
use tar::Archive;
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

    let mut search_roots = vec![runtimes_root.to_path_buf()];
    #[cfg(windows)]
    {
        search_roots.extend([
            PathBuf::from(r"C:\Program Files\Eclipse Adoptium"),
            PathBuf::from(r"C:\Program Files\Amazon Corretto"),
            PathBuf::from(r"C:\Program Files\Java"),
            PathBuf::from(r"C:\Program Files\Microsoft"),
            PathBuf::from(r"C:\Program Files\Zulu"),
            PathBuf::from(r"C:\Program Files\BellSoft"),
        ]);
    }
    #[cfg(target_os = "macos")]
    {
        search_roots.extend([
            PathBuf::from("/Library/Java/JavaVirtualMachines"),
            PathBuf::from("/opt/homebrew/opt"),
            PathBuf::from("/usr/local/opt"),
        ]);
        if let Some(home) = dirs::home_dir() {
            search_roots.push(home.join("Library/Java/JavaVirtualMachines"));
            search_roots.push(home.join(".sdkman/candidates/java"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        search_roots.extend([
            PathBuf::from("/usr/lib/jvm"),
            PathBuf::from("/usr/local/lib/jvm"),
            PathBuf::from("/usr/java"),
        ]);
        if let Some(home) = dirs::home_dir() {
            search_roots.push(home.join(".sdkman/candidates/java"));
            search_roots.push(home.join(".jdks"));
        }
    }

    let exe_name = java_exe_name();
    for root in &search_roots {
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(found) = resolve_extracted_java_exe(&p, exe_name) {
                    candidates.insert(found);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JavaPlatformSpec {
    pub adoptium_os: &'static str,
    pub adoptium_arch: &'static str,
    pub zulu_os: &'static str,
    pub zulu_arch: &'static str,
    pub zulu_ext: &'static str,
    pub archive_ext: &'static str,
    pub mojang_os_key: &'static str,
}

pub(crate) fn java_platform_spec(os: &str, arch: &str) -> JavaPlatformSpec {
    let is_arm64 = matches!(arch, "aarch64" | "arm64");
    match os {
        "windows" => JavaPlatformSpec {
            adoptium_os: "windows",
            adoptium_arch: if is_arm64 { "aarch64" } else { "x64" },
            zulu_os: "windows",
            zulu_arch: if is_arm64 { "arm" } else { "x86" },
            zulu_ext: "zip",
            archive_ext: ".zip",
            mojang_os_key: if is_arm64 { "windows-arm64" } else { "windows-x64" },
        },
        "macos" => JavaPlatformSpec {
            adoptium_os: "mac",
            adoptium_arch: if is_arm64 { "aarch64" } else { "x64" },
            zulu_os: "macos",
            zulu_arch: if is_arm64 { "arm" } else { "x86" },
            zulu_ext: "tar.gz",
            archive_ext: ".tar.gz",
            mojang_os_key: if is_arm64 { "mac-os-arm64" } else { "mac-os" },
        },
        _ => JavaPlatformSpec {
            adoptium_os: "linux",
            adoptium_arch: if is_arm64 { "aarch64" } else { "x64" },
            zulu_os: "linux",
            zulu_arch: if is_arm64 { "arm" } else { "x86" },
            zulu_ext: "tar.gz",
            archive_ext: ".tar.gz",
            mojang_os_key: "linux",
        },
    }
}

pub fn set_unix_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            let mut perms = meta.permissions();
            let mode = perms.mode();
            perms.set_mode(mode | 0o755);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn collect_java_executable_targets(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        if depth > 5 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let in_bin = dir
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.eq_ignore_ascii_case("bin"))
            .unwrap_or(false);
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                walk(&p, depth + 1, out);
            } else if p.is_file() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if in_bin || name == "jspawnhelper" {
                    out.push(p);
                }
            }
        }
    }
    let mut targets = Vec::new();
    walk(root, 0, &mut targets);
    targets
}

fn chmod_java_runtime_binaries(root: &Path) {
    #[cfg(unix)]
    {
        for target in collect_java_executable_targets(root) {
            set_unix_executable(&target);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = root;
    }
}

pub(crate) fn resolve_extracted_java_exe(root: &Path, exe_name: &str) -> Option<PathBuf> {
    if !root.is_dir() {
        return None;
    }
    for rel in [
        Path::new("bin").join(exe_name),
        Path::new("Contents").join("Home").join("bin").join(exe_name),
        Path::new("jre").join("bin").join(exe_name),
    ] {
        let candidate = root.join(rel);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                for rel in [
                    Path::new("bin").join(exe_name),
                    Path::new("Contents").join("Home").join("bin").join(exe_name),
                    Path::new("libexec/openjdk.jdk/Contents/Home/bin").join(exe_name),
                ] {
                    let candidate = p.join(rel);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    None
}

fn assert_no_symlink_components(dest_dir: &Path, rel_path: &str) -> AppResult<()> {
    let mut cursor = dest_dir.to_path_buf();
    for seg in rel_path.split('/').filter(|s| !s.is_empty() && *s != ".") {
        cursor.push(seg);
        match std::fs::symlink_metadata(&cursor) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(LauncherError::Validation(format!(
                    "Refusing tar.gz write through symlink path: {rel_path}"
                )));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(LauncherError::Io(e)),
        }
    }
    Ok(())
}

fn validate_tar_link_within_dest(entry_rel: &str, link_target: &Path) -> AppResult<()> {
    let raw = link_target.to_string_lossy().replace('\\', "/");
    if raw.is_empty()
        || raw.starts_with('/')
        || link_target.is_absolute()
        || link_target
            .components()
            .any(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
    {
        return Err(LauncherError::Validation(format!(
            "Refusing unsafe absolute link target in tar.gz: {}",
            link_target.display()
        )));
    }
    let parent_depth: isize = entry_rel
        .rsplit_once('/')
        .map(|(p, _)| p.split('/').filter(|s| !s.is_empty() && *s != ".").count() as isize)
        .unwrap_or(0);
    let mut depth = parent_depth;
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            depth -= 1;
            if depth < 0 {
                return Err(LauncherError::Validation(format!(
                    "Refusing relative link escaping extraction root in tar.gz: {entry_rel} -> {raw}"
                )));
            }
        } else {
            depth += 1;
        }
    }
    Ok(())
}

pub fn extract_tar_gz_safe(
    archive_path: &Path,
    dest_dir: &Path,
    strip_top_level: bool,
    cancel: Option<&Arc<AtomicBool>>,
) -> AppResult<()> {
    std::fs::create_dir_all(dest_dir)?;
    let file = std::fs::File::open(archive_path)?;
    let gz = GzDecoder::new(file);
    let mut archive = Archive::new(gz);

    for entry_res in archive.entries()? {
        if is_cancelled(cancel) {
            return Err(LauncherError::Cancelled);
        }
        let mut entry = entry_res?;
        let raw_path = entry.path()?.into_owned();
        let norm_raw = raw_path.to_string_lossy().replace('\\', "/");

        // Reject absolute, drive-prefixed, or parent-traversal segments BEFORE any top-level stripping.
        if norm_raw.starts_with('/')
            || raw_path
                .components()
                .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
            || norm_raw.split('/').any(|seg| seg == ".." || seg.contains(':'))
        {
            return Err(LauncherError::Validation(format!(
                "Refusing unsafe tar.gz entry path: {}",
                raw_path.display()
            )));
        }

        let trimmed = norm_raw.trim_start_matches("./");
        let rel = if strip_top_level {
            trimmed.split_once('/').map(|(_, rest)| rest).unwrap_or("")
        } else {
            trimmed
        };
        if rel.is_empty() {
            continue;
        }

        assert_no_symlink_components(dest_dir, rel)?;
        let out_path = safe_join_rel(dest_dir, rel)?;
        let entry_type = entry.header().entry_type();

        if entry_type.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else if entry_type.is_file() {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out_file = std::fs::File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out_file)?;
            #[cfg(unix)]
            if let Ok(mode) = entry.header().mode() {
                use std::os::unix::fs::PermissionsExt;
                // Mask setuid/setgid/sticky bits for safety.
                let safe_mode = mode & 0o777;
                let _ = std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(safe_mode));
            }
        } else if entry_type.is_symlink() {
            let link_target = entry.link_name()?.ok_or_else(|| {
                LauncherError::Validation(format!("Missing symlink target for tar.gz entry: {rel}"))
            })?;
            validate_tar_link_within_dest(rel, link_target.as_ref())?;
            #[cfg(unix)]
            {
                if let Some(parent) = out_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                if out_path.symlink_metadata().is_ok() {
                    let _ = std::fs::remove_file(&out_path);
                }
                std::os::unix::fs::symlink(link_target.as_ref(), &out_path)?;
            }
        } else if entry_type.is_hard_link() {
            let link_target = entry.link_name()?.ok_or_else(|| {
                LauncherError::Validation(format!("Missing hardlink target for tar.gz entry: {rel}"))
            })?;
            let link_norm = link_target.to_string_lossy().replace('\\', "/");
            if link_norm.starts_with('/')
                || link_norm.split('/').any(|s| s == ".." || s.contains(':'))
            {
                return Err(LauncherError::Validation(format!(
                    "Refusing unsafe hardlink target in tar.gz: {}",
                    link_target.display()
                )));
            }
            let target_rel = if strip_top_level {
                link_norm
                    .trim_start_matches("./")
                    .split_once('/')
                    .map(|(_, rest)| rest)
                    .unwrap_or("")
            } else {
                link_norm.trim_start_matches("./")
            };
            if !target_rel.is_empty() {
                assert_no_symlink_components(dest_dir, target_rel)?;
                let target_path = safe_join_rel(dest_dir, target_rel)?;
                if target_path.is_file() {
                    if let Some(parent) = out_path.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::copy(&target_path, &out_path)?;
                }
            }
        }
    }
    Ok(())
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
    let spec = java_platform_spec(std::env::consts::OS, std::env::consts::ARCH);
    let all_url = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
    let root_json: serde_json::Value = client.get(all_url).send().await?.error_for_status()?.json().await?;
    let list_val = root_json
        .get(spec.mojang_os_key)
        .and_then(|v| v.get(runtime_key))
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .cloned()
        .ok_or_else(|| {
            LauncherError::NotFound(format!(
                "No Mojang {} runtime entry for Java {major}",
                spec.mojang_os_key
            ))
        })?;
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

    chmod_java_runtime_binaries(&target_dir);
    let exe = resolve_extracted_java_exe(&target_dir, java_exe_name())
        .unwrap_or_else(|| target_dir.join("bin").join(java_exe_name()));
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
    let spec = java_platform_spec(std::env::consts::OS, std::env::consts::ARCH);
    let url = format!(
        "https://api.azul.com/metadata/v1/zulu/packages/?java_version={major}&os={}&arch={}&hw_bitness=64&ext={}&java_package_type=jre&latest=true",
        spec.zulu_os, spec.zulu_arch, spec.zulu_ext
    );
    let pkgs: Vec<AzulZuluPackage> = client.get(&url).send().await?.error_for_status()?.json().await?;
    let pkg = pkgs
        .into_iter()
        .find(|p| p.download_url.ends_with(spec.archive_ext) || p.name.ends_with(spec.archive_ext))
        .ok_or_else(|| {
            LauncherError::NotFound(format!(
                "No {} package found for Azul Zulu Java {major}",
                spec.zulu_os
            ))
        })?;

    download_and_extract_java_archive(
        client,
        major,
        &format!("zulu-java-{major}{}", spec.archive_ext),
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
    let spec = java_platform_spec(std::env::consts::OS, std::env::consts::ARCH);
    let url = format!(
        "https://api.adoptium.net/v3/assets/latest/{major}/hotspot?architecture={}&image_type=jdk&os={}&vendor=eclipse",
        spec.adoptium_arch, spec.adoptium_os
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
                    .find(|p| p.name.ends_with(spec.archive_ext))
            }),
        _ => None,
    };

    let Some(pkg) = pkg_opt else {
        // Fallback to Azul Zulu (e.g., Java 16 which Adoptium retired)
        return install_zulu_java(client, major, runtimes_root, task_id, progress, cancel).await;
    };

    download_and_extract_java_archive(
        client,
        major,
        &format!("adoptium-java-{major}{}", spec.archive_ext),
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
async fn download_and_extract_java_archive(
    client: &reqwest::Client,
    major: u32,
    archive_filename: &str,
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

    let archive_dest = runtimes_root.join(archive_filename);
    if let Some(cb) = progress.clone() {
        download_file_with_progress(
            client,
            download_url,
            &archive_dest,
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
            &archive_dest,
            None,
            None,
            sha256_checksum,
            cancel.as_ref(),
        )
        .await?;
    }

    if is_cancelled(cancel.as_ref()) {
        let _ = std::fs::remove_file(&archive_dest);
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

    if archive_filename.ends_with(".tar.gz") || archive_filename.ends_with(".tgz") {
        if let Err(err) = extract_tar_gz_safe(&archive_dest, &target_dir, true, cancel.as_ref()) {
            let _ = std::fs::remove_file(&archive_dest);
            let _ = std::fs::remove_dir_all(&target_dir);
            return Err(err);
        }
    } else {
        let file = std::fs::File::open(&archive_dest)?;
        let mut archive = ZipArchive::new(file)?;
        for i in 0..archive.len() {
            if is_cancelled(cancel.as_ref()) {
                let _ = std::fs::remove_file(&archive_dest);
                let _ = std::fs::remove_dir_all(&target_dir);
                return Err(LauncherError::Cancelled);
            }
            let mut entry = archive.by_index(i)?;
            let raw_name = entry.name().to_string();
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
    }
    let _ = std::fs::remove_file(&archive_dest);

    chmod_java_runtime_binaries(&target_dir);
    let exe = resolve_extracted_java_exe(&target_dir, java_exe_name())
        .unwrap_or_else(|| target_dir.join("bin").join(java_exe_name()));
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

    #[test]
    fn maps_java_platform_spec_for_windows_macos_linux() {
        let win = java_platform_spec("windows", "x86_64");
        assert_eq!(win.adoptium_os, "windows");
        assert_eq!(win.adoptium_arch, "x64");
        assert_eq!(win.archive_ext, ".zip");
        assert_eq!(win.mojang_os_key, "windows-x64");

        let mac_arm = java_platform_spec("macos", "aarch64");
        assert_eq!(mac_arm.adoptium_os, "mac");
        assert_eq!(mac_arm.adoptium_arch, "aarch64");
        assert_eq!(mac_arm.archive_ext, ".tar.gz");
        assert_eq!(mac_arm.mojang_os_key, "mac-os-arm64");

        let mac_x64 = java_platform_spec("macos", "x86_64");
        assert_eq!(mac_x64.adoptium_os, "mac");
        assert_eq!(mac_x64.adoptium_arch, "x64");
        assert_eq!(mac_x64.mojang_os_key, "mac-os");

        let lin = java_platform_spec("linux", "x86_64");
        assert_eq!(lin.adoptium_os, "linux");
        assert_eq!(lin.adoptium_arch, "x64");
        assert_eq!(lin.archive_ext, ".tar.gz");
        assert_eq!(lin.mojang_os_key, "linux");
    }

    #[test]
    fn resolves_macos_contents_home_java_layout() {
        let tmp = std::env::temp_dir().join(format!("conq_java_mac_{}", uuid::Uuid::new_v4()));
        let java_bin = tmp.join("jdk-21.jdk").join("Contents").join("Home").join("bin").join("java");
        std::fs::create_dir_all(java_bin.parent().unwrap()).unwrap();
        std::fs::write(&java_bin, b"stub").unwrap();
        assert_eq!(resolve_extracted_java_exe(&tmp, "java"), Some(java_bin));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn extracts_valid_tar_gz_and_rejects_tar_gz_path_traversal() {
        use flate2::write::GzEncoder;
        use flate2::Compression;

        let tmp = std::env::temp_dir().join(format!("conq_tgz_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();

        // 1. Valid archive with top-level jdk folder
        let good_tgz = tmp.join("good.tar.gz");
        {
            let f = std::fs::File::create(&good_tgz).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut builder = tar::Builder::new(enc);
            let data = b"#!/bin/sh\necho ok\n";
            let mut hdr = tar::Header::new_gnu();
            hdr.set_size(data.len() as u64);
            hdr.set_mode(0o755);
            hdr.set_cksum();
            builder.append_data(&mut hdr, "jdk-21/bin/java", &data[..]).unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        let good_out = tmp.join("out_good");
        extract_tar_gz_safe(&good_tgz, &good_out, true, None).unwrap();
        assert!(good_out.join("bin").join("java").is_file());

        // Pre-cancelled token aborts extraction cleanly
        let cancel = Arc::new(AtomicBool::new(true));
        let cancel_res = extract_tar_gz_safe(&good_tgz, &tmp.join("out_cancel"), true, Some(&cancel));
        assert!(matches!(cancel_res, Err(LauncherError::Cancelled)));

        // 2. Malicious tar-slip archive with ../escape.txt
        let bad_tgz = tmp.join("bad.tar.gz");
        {
            let f = std::fs::File::create(&bad_tgz).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut builder = tar::Builder::new(enc);
            let data = b"pwned";
            let mut hdr = tar::Header::new_gnu();
            hdr.set_size(data.len() as u64);
            hdr.set_mode(0o644);
            hdr.set_path("../escape.txt").ok();
            // Write raw header bytes for traversal path if set_path rejects it
            let raw_path = b"../escape.txt";
            hdr.as_gnu_mut().unwrap().name[..raw_path.len()].copy_from_slice(raw_path);
            hdr.set_cksum();
            builder.append(&hdr, &data[..]).unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        let bad_out = tmp.join("out_bad");
        let res = extract_tar_gz_safe(&bad_tgz, &bad_out, false, None);
        assert!(matches!(res, Err(LauncherError::Validation(_))));
        assert!(!tmp.join("escape.txt").exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rejects_tar_gz_relative_symlink_escape_and_backslash_traversal() {
        use flate2::write::GzEncoder;
        use flate2::Compression;

        let tmp = std::env::temp_dir().join(format!("conq_tgz_sym_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();

        // A. Relative symlink escaping dest_dir: bin/evil -> ../../etc/passwd
        let sym_tgz = tmp.join("sym_escape.tar.gz");
        {
            let f = std::fs::File::create(&sym_tgz).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut builder = tar::Builder::new(enc);
            let mut hdr = tar::Header::new_gnu();
            hdr.set_entry_type(tar::EntryType::Symlink);
            hdr.set_size(0);
            hdr.set_mode(0o777);
            builder.append_link(&mut hdr, "bin/evil", "../../etc/passwd").unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        let res_sym = extract_tar_gz_safe(&sym_tgz, &tmp.join("out_sym"), false, None);
        assert!(matches!(res_sym, Err(LauncherError::Validation(_))));

        // B. Backslash traversal with strip_top_level=true: ..\escape.txt must fail, not extract escape.txt
        let bs_tgz = tmp.join("bs.tar.gz");
        {
            let f = std::fs::File::create(&bs_tgz).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut builder = tar::Builder::new(enc);
            let data = b"bad";
            let mut hdr = tar::Header::new_gnu();
            hdr.set_size(data.len() as u64);
            hdr.set_mode(0o644);
            let raw = b"..\\escape.txt";
            hdr.as_gnu_mut().unwrap().name[..raw.len()].copy_from_slice(raw);
            hdr.set_cksum();
            builder.append(&hdr, &data[..]).unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        let bs_out = tmp.join("out_bs");
        let res_bs = extract_tar_gz_safe(&bs_tgz, &bs_out, true, None);
        assert!(matches!(res_bs, Err(LauncherError::Validation(_))));
        assert!(!bs_out.join("escape.txt").exists());
        assert!(!tmp.join("escape.txt").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn collects_nested_macos_jre_bundle_executable_targets() {
        let tmp = std::env::temp_dir().join(format!("conq_chmod_{}", uuid::Uuid::new_v4()));
        let jbin = tmp.join("jre.bundle/Contents/Home/bin/java");
        let jspawn = tmp.join("jre.bundle/Contents/Home/lib/jspawnhelper");
        std::fs::create_dir_all(jbin.parent().unwrap()).unwrap();
        std::fs::create_dir_all(jspawn.parent().unwrap()).unwrap();
        std::fs::write(&jbin, b"stub").unwrap();
        std::fs::write(&jspawn, b"stub").unwrap();
        let targets = collect_java_executable_targets(&tmp);
        assert!(targets.contains(&jbin));
        assert!(targets.contains(&jspawn));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
