use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::downloader::{is_cancelled, ProgressCallback};
use crate::error::{AppResult, LauncherError};
use crate::models::{
    ConquestHubInfo, DownloadProgressEvent, LauncherUpdateInfo, RealtimeWeatherHour,
    RealtimeWeatherResponse,
};
use crate::storage::Storage;

const BOOTSTRAP_URL: &str = "https://www.conquestmc.top/api/public/bootstrap";
pub const LAUNCHER_SELF_UPDATE_HEADER: &str = "X-Conquest-Launcher-Update";
pub const LAUNCHER_SELF_UPDATE_TOKEN: &str = "conquest-self-update-v1";

pub fn build_self_update_url(platform: &str) -> String {
    format!(
        "https://www.conquestmc.top/api/launcher/self-update?platform={}",
        urlencoding::encode(platform)
    )
}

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
    _win_build: Option<u32>,
    _is_win7_target: bool,
    appimage_env: Option<&str>,
    exe_path: Option<&Path>,
) -> &'static str {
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

    let platform = current_launcher_platform();
    let _ = license_key;
    let download_url = rel
        .download_url
        .filter(|u| !u.contains("#download"))
        .or_else(|| Some(build_self_update_url(platform)));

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

    let mut req = client.get(trimmed).timeout(Duration::from_secs(300));
    if trimmed.contains("/api/launcher/self-update") {
        req = req.header(LAUNCHER_SELF_UPDATE_HEADER, LAUNCHER_SELF_UPDATE_TOKEN);
    }
    let resp = req.send().await?;
    if !resp.status().is_success() {
        return Err(LauncherError::Other(format!(
            "Update download returned HTTP {}",
            resp.status()
        )));
    }
    let total_bytes = resp.content_length().unwrap_or(0);
    let tmp_dest = updates_dir.join(format!("{fname}.part"));
    let mut file = std::fs::File::create(&tmp_dest)?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_pct: usize = 15;
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        if is_cancelled(cancel.as_ref()) {
            drop(file);
            let _ = std::fs::remove_file(&tmp_dest);
            return Err(LauncherError::Cancelled);
        }
        let chunk = chunk_res?;
        file.write_all(&chunk)?;
        hasher.update(&chunk);
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if let Some(cb) = &progress {
            let pct = if total_bytes > 0 {
                (15.0 + (downloaded as f64 / total_bytes as f64) * 80.0).clamp(15.0, 95.0)
            } else {
                ((last_pct + 1).min(90)) as f64
            };
            let pct_int = pct.round() as usize;
            if pct_int > last_pct {
                last_pct = pct_int;
                cb(DownloadProgressEvent {
                    task_id: task_id.to_string(),
                    stage: format!("Downloading update {raw_fname}"),
                    completed: pct_int,
                    total: 100,
                    current_file: raw_fname.to_string(),
                    percent: pct,
                });
            }
        }
    }
    file.flush()?;
    drop(file);

    let actual_sha = hex::encode(hasher.finalize());
    if let Some(expected) = expected_sha256.map(str::trim).filter(|s| s.len() == 64) {
        if !actual_sha.eq_ignore_ascii_case(expected) {
            let _ = std::fs::remove_file(&tmp_dest);
            return Err(LauncherError::HashMismatch {
                file: raw_fname.to_string(),
                expected: expected.to_string(),
                actual: actual_sha,
            });
        }
    }
    let _ = std::fs::remove_file(&dest);
    std::fs::rename(&tmp_dest, &dest)?;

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

pub fn wmo_code_to_condition(code: u32) -> &'static str {
    match code {
        0 => "Clear sky",
        1 => "Mainly clear",
        2 => "Partly cloudy",
        3 => "Overcast",
        45 | 48 => "Foggy",
        51 | 53 | 55 | 56 | 57 => "Drizzle",
        61 | 63 | 65 | 66 | 67 | 80 | 81 | 82 => "Rain",
        71 | 73 | 75 | 77 | 85 | 86 => "Snow",
        95 | 96 | 99 => "Thunderstorm",
        _ => "Partly cloudy",
    }
}

fn parse_iso_hour(raw: &str) -> Option<f64> {
    let t_part = raw.split('T').nth(1)?;
    let mut segs = t_part.split(':');
    let h = segs.next()?.parse::<f64>().ok()?;
    let m = segs.next().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
    Some((h + m / 60.0).clamp(0.0, 23.95))
}

#[derive(Debug, Deserialize)]
struct OpenMeteoForecastResp {
    current: Option<OpenMeteoCurrent>,
    hourly: Option<OpenMeteoHourly>,
    daily: Option<OpenMeteoDaily>,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoCurrent {
    time: Option<String>,
    temperature_2m: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoHourly {
    #[serde(default)]
    time: Vec<String>,
    #[serde(default)]
    temperature_2m: Vec<f64>,
    #[serde(default)]
    weather_code: Vec<u32>,
    #[serde(default)]
    cloud_cover: Vec<u8>,
    #[serde(default)]
    precipitation_probability: Vec<Option<u8>>,
}

#[derive(Debug, Deserialize)]
struct OpenMeteoDaily {
    #[serde(default)]
    temperature_2m_max: Vec<f64>,
    #[serde(default)]
    temperature_2m_min: Vec<f64>,
    #[serde(default)]
    sunrise: Vec<String>,
    #[serde(default)]
    sunset: Vec<String>,
}

fn parse_open_meteo_response(
    city: String,
    region: String,
    raw: &str,
) -> AppResult<RealtimeWeatherResponse> {
    let parsed: OpenMeteoForecastResp = serde_json::from_str(raw)?;
    let h = parsed
        .hourly
        .ok_or_else(|| LauncherError::Other("Weather payload missing hourly data".into()))?;
    let mut hourly = Vec::with_capacity(24);
    for idx in 0..h.time.len().min(24) {
        let hr = parse_iso_hour(&h.time[idx]).map(|v| v.floor() as u8).unwrap_or(idx as u8);
        let temp = h.temperature_2m.get(idx).copied().unwrap_or(20.0);
        let code = h.weather_code.get(idx).copied().unwrap_or(0);
        let cloud = h.cloud_cover.get(idx).copied().unwrap_or(15);
        let precip = h.precipitation_probability.get(idx).and_then(|v| *v).unwrap_or(0);
        hourly.push(RealtimeWeatherHour {
            hour: hr,
            temp_c: temp,
            weather_code: code,
            cloud_cover: cloud,
            precip_prob: precip,
            condition: wmo_code_to_condition(code).to_string(),
        });
    }
    if hourly.is_empty() {
        return Err(LauncherError::Other("Weather forecast contained zero hours".into()));
    }
    let current_hour = parsed
        .current
        .as_ref()
        .and_then(|c| c.time.as_deref())
        .and_then(parse_iso_hour)
        .unwrap_or(12.0);
    let current_temp_c = parsed
        .current
        .as_ref()
        .and_then(|c| c.temperature_2m)
        .unwrap_or_else(|| hourly[(current_hour.floor() as usize).min(hourly.len() - 1)].temp_c);
    let high_c = parsed
        .daily
        .as_ref()
        .and_then(|d| d.temperature_2m_max.first().copied())
        .unwrap_or_else(|| {
            hourly
                .iter()
                .map(|x| x.temp_c)
                .fold(f64::NEG_INFINITY, f64::max)
        });
    let low_c = parsed
        .daily
        .as_ref()
        .and_then(|d| d.temperature_2m_min.first().copied())
        .unwrap_or_else(|| {
            hourly
                .iter()
                .map(|x| x.temp_c)
                .fold(f64::INFINITY, f64::min)
        });
    let sunrise_hour = parsed
        .daily
        .as_ref()
        .and_then(|d| d.sunrise.first())
        .and_then(|s| parse_iso_hour(s))
        .unwrap_or(6.0);
    let sunset_hour = parsed
        .daily
        .as_ref()
        .and_then(|d| d.sunset.first())
        .and_then(|s| parse_iso_hour(s))
        .unwrap_or(18.5);
    Ok(RealtimeWeatherResponse {
        city,
        region,
        current_temp_c,
        high_c,
        low_c,
        current_hour,
        sunrise_hour,
        sunset_hour,
        hourly,
    })
}

pub async fn fetch_realtime_weather(
    client: &reqwest::Client,
    storage: &Storage,
    city_query: Option<&str>,
) -> AppResult<RealtimeWeatherResponse> {
    let cleaned_query = city_query.map(str::trim).filter(|s| !s.is_empty());
    let cache_key = format!(
        "realtime_weather_v1:{}",
        cleaned_query.unwrap_or("auto").to_ascii_lowercase()
    );
    if let Some(cached) = storage.cache_get::<RealtimeWeatherResponse>(&cache_key) {
        if !cached.hourly.is_empty() {
            return Ok(cached);
        }
    }

    let (city, region, lat, lon): (String, String, f64, f64) = if let Some(q) = cleaned_query {
        let geo_url = format!(
            "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=en&format=json",
            urlencoding::encode(q)
        );
        let resp = client.get(&geo_url).timeout(Duration::from_secs(7)).send().await?;
        let val: serde_json::Value = resp.json().await?;
        let first = val
            .get("results")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .ok_or_else(|| LauncherError::NotFound(format!("City '{q}' not found")))?;
        let name = first.get("name").and_then(|v| v.as_str()).unwrap_or(q).to_string();
        let admin = first
            .get("country")
            .or_else(|| first.get("admin1"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let la = first.get("latitude").and_then(|v| v.as_f64()).unwrap_or(21.0285);
        let lo = first.get("longitude").and_then(|v| v.as_f64()).unwrap_or(105.8542);
        (name, admin, la, lo)
    } else {
        // Keyless IP geolocation (ipwho.is -> geojs.io -> Hanoi fallback)
        let mut resolved: Option<(String, String, f64, f64)> = None;
        if let Ok(r) = client.get("https://ipwho.is/").timeout(Duration::from_secs(5)).send().await {
            if let Ok(v) = r.json::<serde_json::Value>().await {
                if v.get("success").and_then(|b| b.as_bool()).unwrap_or(false) {
                    if let (Some(la), Some(lo)) = (
                        v.get("latitude").and_then(|x| x.as_f64()),
                        v.get("longitude").and_then(|x| x.as_f64()),
                    ) {
                        let c = v.get("city").and_then(|x| x.as_str()).unwrap_or("Local").to_string();
                        let rg = v.get("country").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        resolved = Some((c, rg, la, lo));
                    }
                }
            }
        }
        if resolved.is_none() {
            if let Ok(r) = client
                .get("https://get.geojs.io/v1/ip/geo.json")
                .timeout(Duration::from_secs(5))
                .send()
                .await
            {
                if let Ok(v) = r.json::<serde_json::Value>().await {
                    let la = v.get("latitude").and_then(|x| x.as_str()).and_then(|s| s.parse::<f64>().ok());
                    let lo = v.get("longitude").and_then(|x| x.as_str()).and_then(|s| s.parse::<f64>().ok());
                    if let (Some(la), Some(lo)) = (la, lo) {
                        let c = v.get("city").and_then(|x| x.as_str()).unwrap_or("Local").to_string();
                        let rg = v.get("country").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        resolved = Some((c, rg, la, lo));
                    }
                }
            }
        }
        resolved.unwrap_or_else(|| ("Hanoi".into(), "Vietnam".into(), 21.0285, 105.8542))
    };

    let forecast_url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&hourly=temperature_2m,weather_code,cloud_cover,precipitation_probability&daily=temperature_2m_max,temperature_2m_min,sunrise,sunset&current=temperature_2m,weather_code,is_day&timezone=auto&forecast_days=1"
    );
    let resp = client
        .get(&forecast_url)
        .timeout(Duration::from_secs(8))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(LauncherError::Other(format!(
            "Weather forecast returned HTTP {}",
            resp.status()
        )));
    }
    let body = resp.text().await?;
    let weather = parse_open_meteo_response(city, region, &body)?;
    storage.cache_set(&cache_key, &weather, 1800);
    Ok(weather)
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
            "windows-x64"
        );
        assert_eq!(
            detect_launcher_platform_for_os("windows", Some(26100), true, None, None),
            "windows-x64"
        );
        assert_eq!(
            detect_launcher_platform_for_os("windows", Some(19045), false, None, None),
            "windows-x64"
        );
        assert_eq!(
            build_self_update_url("windows-x64"),
            "https://www.conquestmc.top/api/launcher/self-update?platform=windows-x64"
        );
    }

    #[test]
    fn parses_open_meteo_forecast_and_wmo_conditions() {
        assert_eq!(wmo_code_to_condition(0), "Clear sky");
        assert_eq!(wmo_code_to_condition(63), "Rain");
        assert_eq!(wmo_code_to_condition(95), "Thunderstorm");

        let sample = r#"{
            "current": { "time": "2026-12-19T14:30", "temperature_2m": 24.5 },
            "hourly": {
                "time": ["2026-12-19T00:00", "2026-12-19T01:00", "2026-12-19T14:00"],
                "temperature_2m": [17.0, 16.5, 24.5],
                "weather_code": [0, 2, 61],
                "cloud_cover": [5, 40, 85],
                "precipitation_probability": [0, 10, 75]
            },
            "daily": {
                "temperature_2m_max": [26.0],
                "temperature_2m_min": [16.0],
                "sunrise": ["2026-12-19T06:15"],
                "sunset": ["2026-12-19T17:30"]
            }
        }"#;
        let w = parse_open_meteo_response("Hanoi".into(), "Vietnam".into(), sample).unwrap();
        assert_eq!(w.city, "Hanoi");
        assert_eq!(w.hourly.len(), 3);
        assert_eq!(w.hourly[2].condition, "Rain");
        assert_eq!(w.hourly[2].precip_prob, 75);
        assert!((w.current_hour - 14.5).abs() < 0.01);
        assert!((w.sunrise_hour - 6.25).abs() < 0.01);
    }
}
