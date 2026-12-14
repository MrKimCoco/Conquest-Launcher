use std::path::PathBuf;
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
}

#[derive(Debug, Deserialize)]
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
    let Some(rel) = parsed.latest_launcher_release else {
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
        .unwrap_or("conquest-launcher.exe");
    let is_setup = is_setup_installer_filename(raw_fname);
    let fname = if is_setup {
        raw_fname.to_string()
    } else {
        "conquest-launcher-update.exe".to_string()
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
    {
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
    }

    Ok(UpdateLaunchOutcome {
        path: dest,
        should_exit: true,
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
}
