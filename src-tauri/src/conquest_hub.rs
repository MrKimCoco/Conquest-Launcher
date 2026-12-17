use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;

use crate::downloader::{download_file_verified_cancellable, ProgressCallback};
use crate::error::{AppResult, LauncherError};
use crate::models::{ConquestHubInfo, DownloadProgressEvent, LauncherUpdateInfo};
use crate::storage::Storage;

const BOOTSTRAP_URL: &str = "https://www.conquestmc.top/api/public/bootstrap";

#[derive(Debug, Deserialize)]
struct WebBootstrapResp {
    ok: bool,
    #[serde(rename = "latestRelease")]
    latest_release: Option<WebReleaseMeta>,
    #[serde(rename = "latestServerRelease")]
    latest_server_release: Option<WebReleaseMeta>,
    #[serde(rename = "latestLauncherRelease")]
    latest_launcher_release: Option<WebReleaseMeta>,
    #[serde(rename = "latestLauncherReleases")]
    latest_launcher_releases: Option<HashMap<String, WebReleaseMeta>>,
}

#[derive(Debug, Clone, Deserialize)]
struct WebReleaseMeta {
    id: Option<String>,
    version: Option<String>,
    #[serde(rename = "mcVersion")]
    mc_version: Option<String>,
    filename: Option<String>,
    #[serde(rename = "sizeBytes")]
    size_bytes: Option<u64>,
    sha256: Option<String>,
    #[serde(rename = "downloadUrl")]
    download_url: Option<String>,
    #[serde(rename = "changelogEn")]
    changelog_en: Option<String>,
    #[serde(rename = "changelogVi")]
    changelog_vi: Option<String>,
}

pub fn parse_semver_tuple(raw: &str) -> (u64, u64, u64) {
    let cleaned = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let core = cleaned.split('-').next().unwrap_or(cleaned);
    let mut parts = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    parse_semver_tuple(latest) > parse_semver_tuple(current)
}

pub fn detect_launcher_platform(
    os: &str,
    appimage_env: Option<&str>,
    exe_path: Option<&Path>,
) -> &'static str {
    match os {
        "windows" => "windows-x64",
        "macos" => "macos-universal",
        "linux" => {
            if appimage_env.map(str::trim).filter(|s| !s.is_empty()).is_some() {
                return "linux-x64";
            }
            if let Some(exe) = exe_path {
                let s = exe.to_string_lossy();
                if s.starts_with("/usr/bin/") || s.starts_with("/usr/local/bin/") {
                    return "linux-deb";
                }
            }
            "linux-x64"
        }
        _ => "windows-x64",
    }
}

pub fn detect_launcher_platform_for_os(
    os: &str,
    win_build: Option<u32>,
    is_win7_target: bool,
    appimage_env: Option<&str>,
    exe_path: Option<&Path>,
) -> &'static str {
    if os == "windows"
        && (is_win7_target || crate::system::is_legacy_windows_build(win_build))
    {
        return "windows-win7";
    }
    detect_launcher_platform(os, appimage_env, exe_path)
}

pub fn current_launcher_platform() -> &'static str {
    let appimage = std::env::var("APPIMAGE").ok();
    let exe = std::env::current_exe().ok();
    detect_launcher_platform_for_os(
        std::env::consts::OS,
        crate::system::current_windows_build_number(),
        cfg!(target_vendor = "win7"),
        appimage.as_deref(),
        exe.as_deref(),
    )
}

fn select_release_for_platform(resp: &WebBootstrapResp, platform: &str) -> Option<WebReleaseMeta> {
    if let Some(map) = &resp.latest_launcher_releases {
        if let Some(rel) = map.get(platform) {
            return Some(rel.clone());
        }
    }
    if platform == "windows-x64" {
        return resp.latest_launcher_release.clone();
    }
    None
}

pub async fn fetch_conquest_hub(client: &reqwest::Client) -> ConquestHubInfo {
    let fallback = ConquestHubInfo {
        online: false,
        release_version: Some("26.3-r8".into()),
        mc_version: Some("26.3".into()),
        jar_filename: Some("conquestmc-26.3.jar".into()),
        size_bytes: None,
        sha256: None,
        changelog_en: Some(
            "ConquestMC 26.3 region threaded server core built for high concurrency and low latency."
                .into(),
        ),
        changelog_vi: Some(
            "Lõi máy chủ đa luồng vùng ConquestMC 26.3 tối ưu số lượng người chơi lớn và độ trễ thấp."
                .into(),
        ),
        site_url: "https://www.conquestmc.top".into(),
    };

    let res = client
        .get(BOOTSTRAP_URL)
        .timeout(Duration::from_secs(6))
        .send()
        .await;

    let Ok(resp) = res else {
        return fallback;
    };
    if !resp.status().is_success() {
        return fallback;
    }
    let Ok(parsed) = resp.json::<WebBootstrapResp>().await else {
        return fallback;
    };
    if !parsed.ok {
        return fallback;
    }

    if let Some(rel) = parsed.latest_server_release.or(parsed.latest_release) {
        ConquestHubInfo {
            online: true,
            release_version: rel.version,
            mc_version: rel.mc_version,
            jar_filename: rel.filename,
            size_bytes: rel.size_bytes,
            sha256: rel.sha256,
            changelog_en: rel.changelog_en,
            changelog_vi: rel.changelog_vi,
            site_url: "https://www.conquestmc.top".into(),
        }
    } else {
        ConquestHubInfo {
            online: true,
            ..fallback
        }
    }
}

pub async fn check_launcher_update(
    client: &reqwest::Client,
    license_key: Option<&str>,
) -> AppResult<LauncherUpdateInfo> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let resp = client
        .get(BOOTSTRAP_URL)
        .timeout(Duration::from_secs(8))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Ok(LauncherUpdateInfo {
            current_version: current,
            latest_version: None,
            update_available: false,
            release_id: None,
            filename: None,
            size_bytes: None,
            sha256: None,
            download_url: None,
            changelog_en: None,
            changelog_vi: None,
        });
    }
    let parsed: WebBootstrapResp = resp.json().await?;
    let Some(rel) = select_release_for_platform(&parsed, current_launcher_platform()) else {
        return Ok(LauncherUpdateInfo {
            current_version: current,
            latest_version: None,
            update_available: false,
            release_id: None,
            filename: None,
            size_bytes: None,
            sha256: None,
            download_url: None,
            changelog_en: None,
            changelog_vi: None,
        });
    };

    let latest_ver = rel.version.clone();
    let update_available = latest_ver
        .as_deref()
        .map(|v| is_newer_version(&current, v))
        .unwrap_or(false);

    let download_url = rel.download_url.or_else(|| {
        let rid = rel.id.as_deref()?;
        let key = license_key.map(str::trim).filter(|k| !k.is_empty());
        if let Some(k) = key {
            Some(format!(
                "https://www.conquestmc.top/api/releases/{}/download?key={}",
                urlencoding::encode(rid),
                urlencoding::encode(k)
            ))
        } else {
            Some("https://www.conquestmc.top/#download".into())
        }
    });

    Ok(LauncherUpdateInfo {
        current_version: current,
        latest_version: latest_ver,
        update_available,
        release_id: rel.id,
        filename: rel.filename,
        size_bytes: rel.size_bytes,
        sha256: rel.sha256,
        download_url,
        changelog_en: rel.changelog_en,
        changelog_vi: rel.changelog_vi,
    })
}

pub struct UpdateLaunchOutcome {
    pub path: PathBuf,
    pub should_exit: bool,
}

pub fn is_setup_installer_filename(fname: &str) -> bool {
    let lower = fname.trim().to_ascii_lowercase();
    lower.contains("setup") || lower.contains("installer") || lower.ends_with(".msi")
}

pub async fn download_and_launch_update(
    client: &reqwest::Client,
    storage: &Storage,
    download_url: &str,
    filename: Option<&str>,
    expected_sha256: Option<&str>,
    task_id: &str,
    progress: Option<ProgressCallback>,
    cancel: Option<Arc<AtomicBool>>,
) -> AppResult<UpdateLaunchOutcome> {
    let trimmed = download_url.trim();
    if !trimmed.starts_with("https://") {
        return Err(LauncherError::Validation(
            "Update download URL must use HTTPS".into(),
        ));
    }
    let raw_fname = filename
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('/') && !s.contains('\\'))
        .unwrap_or(if cfg!(windows) {
            "ConquestLauncher.exe"
        } else if cfg!(target_os = "macos") {
            "ConquestLauncher-macos-universal.dmg"
        } else {
            "ConquestLauncher-linux-x64.AppImage"
        });
    let is_setup = is_setup_installer_filename(raw_fname);
    let fname = if cfg!(windows) && !is_setup {
        "conquest-launcher-update.exe".to_string()
    } else if cfg!(target_os = "linux") && raw_fname.to_ascii_lowercase().ends_with(".appimage") {
        "conquest-launcher-update.AppImage".to_string()
    } else {
        raw_fname.to_string()
    };
    let updates_dir = storage.meta_root().join("updates");
    std::fs::create_dir_all(&updates_dir)?;
    let dest = updates_dir.join(&fname);

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: format!("Downloading update {raw_fname}"),
            completed: 15,
            total: 100,
            current_file: raw_fname.to_string(),
            percent: 15.0,
        });
    }

    download_file_verified_cancellable(
        client,
        trimmed,
        &dest,
        None,
        None,
        expected_sha256,
        cancel.as_ref(),
    )
    .await?;

    if let Some(cb) = &progress {
        cb(DownloadProgressEvent {
            task_id: task_id.to_string(),
            stage: "Applying update and restarting".into(),
            completed: 100,
            total: 100,
            current_file: raw_fname.to_string(),
            percent: 100.0,
        });
    }

    #[cfg(windows)]
    let should_exit = {
        if is_setup {
            // Silent NSIS fallback: no interactive wizard window.
            std::process::Command::new(&dest)
                .arg("/S")
                .spawn()
                .map_err(|e| {
                    LauncherError::Other(format!("Failed to launch update installer: {e}"))
                })?;
        } else if let Ok(current_exe) = std::env::current_exe() {
            if current_exe != dest {
                std::process::Command::new(&dest)
                    .arg("--apply-update")
                    .arg(&current_exe)
                    .arg("--parent-pid")
                    .arg(std::process::id().to_string())
                    .spawn()
                    .map_err(|e| {
                        LauncherError::Other(format!("Failed to apply in-place update: {e}"))
                    })?;
            } else {
                std::process::Command::new(&dest).spawn().map_err(|e| {
                    LauncherError::Other(format!("Failed to launch updated launcher: {e}"))
                })?;
            }
        } else {
            std::process::Command::new(&dest).spawn().map_err(|e| {
                LauncherError::Other(format!("Failed to launch updated launcher: {e}"))
            })?;
        }
        true
    };

    #[cfg(target_os = "linux")]
    let should_exit = {
        let _ = is_setup;
        let is_appimage_download = raw_fname.to_ascii_lowercase().ends_with(".appimage");
        if is_appimage_download {
            crate::java::set_unix_executable(&dest);
            let appimage_opt = std::env::var("APPIMAGE")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            if let Some(appimage_target) = appimage_opt {
                if appimage_target != dest {
                    std::process::Command::new(&dest)
                        .arg("--apply-update")
                        .arg(&appimage_target)
                        .arg("--parent-pid")
                        .arg(std::process::id().to_string())
                        .spawn()
                        .map_err(|e| {
                            LauncherError::Other(format!("Failed to apply AppImage update: {e}"))
                        })?;
                    true
                } else {
                    false
                }
            } else {
                let _ = std::process::Command::new("xdg-open").arg(&updates_dir).spawn();
                false
            }
        } else {
            // .deb or distro package: hand off cleanly to system package installer
            std::process::Command::new("xdg-open")
                .arg(&dest)
                .spawn()
                .map_err(|e| LauncherError::Other(format!("Failed to open update package: {e}")))?;
            false
        }
    };

    #[cfg(target_os = "macos")]
    let should_exit = {
        let _ = is_setup;
        std::process::Command::new("open")
            .arg(&dest)
            .spawn()
            .map_err(|e| LauncherError::Other(format!("Failed to open macOS disk image: {e}")))?;
        false
    };

    Ok(UpdateLaunchOutcome {
        path: dest,
        should_exit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_launcher_semver_cleanly() {
        assert!(is_newer_version("2.4.0", "v3.0.0"));
        assert!(is_newer_version("3.0.0", "3.0.1"));
        assert!(!is_newer_version("3.0.0", "3.0.0"));
        assert!(!is_newer_version("3.0.0", "2.9.9"));
    }

    #[test]
    fn distinguishes_direct_exe_from_setup_installer() {
        assert!(!is_setup_installer_filename("conquest-launcher.exe"));
        assert!(!is_setup_installer_filename("Conquest-Launcher-3.1.4.exe"));
        assert!(!is_setup_installer_filename("ConquestLauncher-3.1.6.exe"));
        assert!(!is_setup_installer_filename("Conquest Launcher.exe"));
        assert!(is_setup_installer_filename("Conquest-Launcher-3.1.4-x64-setup.exe"));
        assert!(is_setup_installer_filename("ConquestLauncher-3.1.6-setup.exe"));
        assert!(is_setup_installer_filename("conquest-installer.exe"));
    }

    #[test]
    fn selects_matching_platform_release_and_routes_linux_deb_vs_appimage() {
        use std::path::Path;
        assert_eq!(detect_launcher_platform("windows", None, None), "windows-x64");
        assert_eq!(detect_launcher_platform("macos", None, None), "macos-universal");
        assert_eq!(
            detect_launcher_platform(
                "linux",
                Some("/home/u/ConquestLauncher.AppImage"),
                Some(Path::new("/tmp/.mount/usr/bin/Conquest Launcher"))
            ),
            "linux-x64"
        );
        assert_eq!(
            detect_launcher_platform("linux", None, Some(Path::new("/usr/bin/Conquest Launcher"))),
            "linux-deb"
        );
        assert_eq!(
            detect_launcher_platform("linux", None, Some(Path::new("/home/u/dev/conquest-launcher"))),
            "linux-x64"
        );

        let raw = r#"{
            "ok": true,
            "latestLauncherRelease": { "version": "3.2.0", "filename": "ConquestLauncher-3.2.0.exe", "downloadUrl": "https://www.conquestmc.top/api/public/launcher/download" },
            "latestLauncherReleases": {
                "windows-x64": { "version": "3.2.0", "filename": "ConquestLauncher-3.2.0.exe", "downloadUrl": "https://www.conquestmc.top/api/public/launcher/download?platform=windows-x64" },
                "macos-universal": { "version": "3.2.0", "filename": "ConquestLauncher-3.2.0-macos-universal.dmg", "downloadUrl": "https://www.conquestmc.top/api/public/launcher/download?platform=macos-universal" },
                "linux-deb": { "version": "3.2.0", "filename": "ConquestLauncher-3.2.0-linux-x64.deb", "downloadUrl": "https://www.conquestmc.top/api/public/launcher/download?platform=linux-deb" }
            }
        }"#;
        let parsed: WebBootstrapResp = serde_json::from_str(raw).unwrap();
        let deb = select_release_for_platform(&parsed, "linux-deb").unwrap();
        assert_eq!(deb.filename.as_deref(), Some("ConquestLauncher-3.2.0-linux-x64.deb"));
        let mac = select_release_for_platform(&parsed, "macos-universal").unwrap();
        assert_eq!(mac.filename.as_deref(), Some("ConquestLauncher-3.2.0-macos-universal.dmg"));
        assert!(select_release_for_platform(&parsed, "linux-x64").is_none());

        let legacy_raw = r#"{
            "ok": true,
            "latestLauncherRelease": { "version": "3.2.0", "filename": "ConquestLauncher-3.2.0.exe" }
        }"#;
        let legacy: WebBootstrapResp = serde_json::from_str(legacy_raw).unwrap();
        assert_eq!(
            select_release_for_platform(&legacy, "windows-x64").and_then(|r| r.filename),
            Some("ConquestLauncher-3.2.0.exe".into())
        );
        assert!(select_release_for_platform(&legacy, "macos-universal").is_none());
        assert!(select_release_for_platform(&legacy, "windows-win7").is_none());

        assert_eq!(
            detect_launcher_platform_for_os("windows", Some(7601), false, None, None),
            "windows-win7"
        );
        assert_eq!(
            detect_launcher_platform_for_os("windows", Some(26100), true, None, None),
            "windows-win7"
        );
        assert_eq!(
            detect_launcher_platform_for_os("windows", Some(19045), false, None, None),
            "windows-x64"
        );
    }
}
