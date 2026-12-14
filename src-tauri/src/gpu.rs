#[cfg(windows)]
use std::collections::HashSet;
use std::path::Path;
use std::process::Command;
#[cfg(windows)]
use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
use serde::Deserialize;

use crate::error::AppResult;
use crate::models::{AppSettings, GpuAdapterInfo};

#[cfg(windows)]
static APPLIED_GPU_PREFS: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();

#[cfg(windows)]
#[derive(Debug, Deserialize)]
struct WmiGpuRow {
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "AdapterCompatibility")]
    adapter_compatibility: Option<String>,
    #[serde(rename = "AdapterRAM")]
    adapter_ram: Option<u64>,
}

fn classify_gpu(name: &str, compat: &str) -> (String, String) {
    let lower = format!("{name} {compat}").to_ascii_lowercase();
    let vendor = if lower.contains("nvidia")
        || lower.contains("geforce")
        || lower.contains("rtx")
        || lower.contains("gtx")
    {
        "NVIDIA"
    } else if lower.contains("intel") {
        "Intel"
    } else if lower.contains("amd")
        || lower.contains("radeon")
        || lower.contains("advanced micro devices")
        || lower.contains("ati technologies")
    {
        "AMD"
    } else {
        "Other"
    };

    let is_discrete = vendor == "NVIDIA"
        || lower.contains("radeon rx")
        || lower.contains("radeon pro")
        || lower.contains("arc a")
        || lower.contains("arc b");
    let kind = if is_discrete {
        "discrete"
    } else if vendor == "Intel" || lower.contains("graphics") || lower.contains("vega") {
        "integrated"
    } else {
        "other"
    };
    (vendor.to_string(), kind.to_string())
}

pub fn gpu_pref_registry_value(mode: &str) -> Option<&'static str> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "high_performance" | "dedicated" => Some("GpuPreference=2;"),
        "power_saving" | "integrated" => Some("GpuPreference=1;"),
        _ => None,
    }
}

pub fn resolve_effective_gpu_mode(
    instance_pref: Option<&str>,
    settings: &AppSettings,
) -> &'static str {
    if let Some(pref) = instance_pref
        .map(str::trim)
        .filter(|g| !g.is_empty() && !g.eq_ignore_ascii_case("inherit"))
    {
        match pref.to_ascii_lowercase().as_str() {
            "high_performance" | "dedicated" => return "high_performance",
            "power_saving" | "integrated" => return "power_saving",
            _ => {}
        }
    }

    match settings.gpu_preference.trim().to_ascii_lowercase().as_str() {
        "high_performance" | "dedicated" => "high_performance",
        "power_saving" | "integrated" => "power_saving",
        _ => {
            if settings.use_dedicated_gpu {
                "high_performance"
            } else {
                "power_saving"
            }
        }
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn linux_gpu_env_vars(mode: &str, has_nvidia: bool) -> Vec<(&'static str, &'static str)> {
    if !matches!(
        mode.trim().to_ascii_lowercase().as_str(),
        "high_performance" | "dedicated"
    ) {
        return Vec::new();
    }
    let mut vars = vec![("DRI_PRIME", "1")];
    if has_nvidia {
        vars.push(("__NV_PRIME_RENDER_OFFLOAD", "1"));
        vars.push(("__GLX_VENDOR_LIBRARY_NAME", "nvidia"));
    }
    vars
}

pub fn apply_gpu_env_vars(cmd: &mut tokio::process::Command, mode: &str) {
    #[cfg(target_os = "linux")]
    {
        let has_nvidia = Path::new("/proc/driver/nvidia/version").exists()
            || detect_gpus().iter().any(|g| g.vendor == "NVIDIA");
        let vars = linux_gpu_env_vars(mode, has_nvidia);
        if vars.is_empty() {
            cmd.env_remove("__NV_PRIME_RENDER_OFFLOAD");
            cmd.env_remove("__GLX_VENDOR_LIBRARY_NAME");
            cmd.env_remove("DRI_PRIME");
        } else {
            for (k, v) in vars {
                cmd.env(k, v);
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (cmd, mode);
    }
}

pub fn detect_gpus() -> Vec<GpuAdapterInfo> {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_VideoController | Select-Object Name,AdapterCompatibility,AdapterRAM | ConvertTo-Json -Compress",
        ]);
        cmd.creation_flags(0x0800_0000);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let txt = String::from_utf8_lossy(&out.stdout);
                let trimmed = txt.trim();
                if !trimmed.is_empty() {
                    let rows: Vec<WmiGpuRow> = if trimmed.starts_with('[') {
                        serde_json::from_str(trimmed).unwrap_or_default()
                    } else if let Ok(single) = serde_json::from_str::<WmiGpuRow>(trimmed) {
                        vec![single]
                    } else {
                        vec![]
                    };
                    let mut list = Vec::new();
                    for row in rows {
                        let name = row.name.unwrap_or_default().trim().to_string();
                        if name.is_empty() || name.contains("Basic Render Driver") {
                            continue;
                        }
                        let compat = row.adapter_compatibility.unwrap_or_default();
                        let (vendor, kind) = classify_gpu(&name, &compat);
                        let vram_mb = row.adapter_ram.unwrap_or(0) / (1024 * 1024);
                        list.push(GpuAdapterInfo {
                            name,
                            vendor,
                            vram_mb,
                            kind,
                        });
                    }
                    if !list.is_empty() {
                        return list;
                    }
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = Command::new("lspci").args(["-mm"]).output() {
            if out.status.success() {
                let mut list = Vec::new();
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let lower = line.to_ascii_lowercase();
                    if !(lower.contains("vga compatible")
                        || lower.contains("3d controller")
                        || lower.contains("display controller"))
                    {
                        continue;
                    }
                    let cols: Vec<&str> = line.split('"').collect();
                    let vendor_raw = cols.get(3).copied().unwrap_or("").trim();
                    let device_raw = cols.get(5).copied().unwrap_or("").trim();
                    let name = if device_raw.is_empty() {
                        line.trim().to_string()
                    } else {
                        format!("{vendor_raw} {device_raw}").trim().to_string()
                    };
                    let (vendor, kind) = classify_gpu(&name, vendor_raw);
                    list.push(GpuAdapterInfo {
                        name,
                        vendor,
                        vram_mb: 0,
                        kind,
                    });
                }
                if !list.is_empty() {
                    return list;
                }
            }
        }
        if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
            let mut list = Vec::new();
            for entry in entries.flatten() {
                let fname = entry.file_name().to_string_lossy().to_string();
                if !fname.starts_with("card") || fname.contains('-') {
                    continue;
                }
                let vhex = std::fs::read_to_string(entry.path().join("device/vendor"))
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                let (name, compat) = match vhex.as_str() {
                    "0x10de" => ("NVIDIA GPU".to_string(), "NVIDIA"),
                    "0x1002" => ("AMD Radeon GPU".to_string(), "AMD"),
                    "0x8086" => ("Intel Graphics".to_string(), "Intel"),
                    _ => continue,
                };
                let (vendor, kind) = classify_gpu(&name, compat);
                list.push(GpuAdapterInfo {
                    name,
                    vendor,
                    vram_mb: 0,
                    kind,
                });
            }
            if !list.is_empty() {
                return list;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = Command::new("system_profiler")
            .args(["SPDisplaysDataType", "-json"])
            .output()
        {
            if out.status.success() {
                if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                    let mut list = Vec::new();
                    if let Some(arr) = val.get("SPDisplaysDataType").and_then(|v| v.as_array()) {
                        for item in arr {
                            let name = item
                                .get("sppci_model")
                                .and_then(|v| v.as_str())
                                .unwrap_or("Apple GPU")
                                .trim()
                                .to_string();
                            let (mut vendor, mut kind) = classify_gpu(&name, &name);
                            if name.to_ascii_lowercase().contains("apple") {
                                vendor = "Apple".to_string();
                                kind = "integrated".to_string();
                            }
                            list.push(GpuAdapterInfo {
                                name,
                                vendor,
                                vram_mb: 0,
                                kind,
                            });
                        }
                    }
                    if !list.is_empty() {
                        return list;
                    }
                }
            }
        }
    }
    vec![]
}

pub fn apply_windows_gpu_preference(java_exe: &Path, mode: &str) -> AppResult<()> {
    #[cfg(windows)]
    {
        let norm = std::fs::canonicalize(java_exe).unwrap_or_else(|_| java_exe.to_path_buf());
        let path_str = norm.to_string_lossy().to_string();
        let clean = path_str.strip_prefix(r"\\?\").unwrap_or(&path_str);
        // Windows Graphics Settings applies per javaw.exe / java.exe path under UserGpuPreferences
        let key = r"Software\Microsoft\DirectX\UserGpuPreferences";

        let mut targets = vec![clean.to_string()];
        let lower_clean = clean.to_ascii_lowercase();
        if lower_clean.ends_with("java.exe") {
            let javaw = Path::new(clean).with_file_name("javaw.exe");
            if javaw.is_file() {
                targets.push(javaw.to_string_lossy().to_string());
            }
        } else if lower_clean.ends_with("javaw.exe") {
            let java = Path::new(clean).with_file_name("java.exe");
            if java.is_file() {
                targets.push(java.to_string_lossy().to_string());
            }
        }

        let cache = APPLIED_GPU_PREFS.get_or_init(|| Mutex::new(HashSet::new()));
        let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        let desired = gpu_pref_registry_value(mode);
        let reg_key_opt = if desired.is_some() {
            hkcu.create_subkey(key).ok().map(|(k, _)| k)
        } else {
            hkcu.open_subkey_with_flags(key, winreg::enums::KEY_READ | winreg::enums::KEY_SET_VALUE)
                .ok()
        };

        for exe_path in targets {
            let pair = (exe_path.clone(), mode.to_string());
            if cache.lock().map(|g| g.contains(&pair)).unwrap_or(false) {
                continue;
            }
            if let Some(ref reg_key) = reg_key_opt {
                let current: Option<String> = reg_key.get_value(&exe_path).ok();
                if let Some(val) = desired {
                    if current.as_deref() != Some(val) {
                        let _ = reg_key.set_value(&exe_path, &val);
                    }
                } else if current.is_some() {
                    let _ = reg_key.delete_value(&exe_path);
                }
            }
            if let Ok(mut guard) = cache.lock() {
                guard.retain(|(p, _)| p != &exe_path);
                guard.insert(pair);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (java_exe, mode);
    }
    Ok(())
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn format_macos_launch_agent_plist(exec_path: &str) -> String {
    let escaped = exec_path
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>top.conquestmc.launcher</string>\n  <key>ProgramArguments</key><array><string>{escaped}</string></array>\n  <key>RunAtLoad</key><true/>\n</dict>\n</plist>\n"
    )
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn format_linux_autostart_desktop(exec_path: &str) -> String {
    let mut escaped = String::with_capacity(exec_path.len() + 8);
    for ch in exec_path.chars() {
        match ch {
            '\\' | '"' | '$' | '`' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            '%' => escaped.push_str("%%"),
            _ => escaped.push(ch),
        }
    }
    format!(
        "[Desktop Entry]\nType=Application\nName=Conquest Launcher\nExec=\"{escaped}\"\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    )
}

pub fn set_windows_startup(enabled: bool) -> AppResult<()> {
    #[cfg(windows)]
    {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        if enabled {
            if let Ok(exe) = std::env::current_exe() {
                let val = format!("\"{}\"", exe.to_string_lossy());
                let mut cmd = Command::new("reg");
                cmd.args(["add", key, "/v", "ConquestLauncher", "/t", "REG_SZ", "/d", &val, "/f"]);
                cmd.creation_flags(0x0800_0000);
                let _ = cmd.output();
            }
        } else {
            let mut cmd = Command::new("reg");
            cmd.args(["delete", key, "/v", "ConquestLauncher", "/f"]);
            cmd.creation_flags(0x0800_0000);
            let _ = cmd.output();
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(cfg_dir) = dirs::config_dir() {
            let autostart_dir = cfg_dir.join("autostart");
            let desktop_file = autostart_dir.join("conquest-launcher.desktop");
            if enabled {
                let exec_path = std::env::var("APPIMAGE")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .map(std::path::PathBuf::from)
                    .or_else(|| std::env::current_exe().ok());
                if let Some(exe) = exec_path {
                    std::fs::create_dir_all(&autostart_dir)?;
                    let content = format_linux_autostart_desktop(&exe.to_string_lossy());
                    std::fs::write(&desktop_file, content)?;
                }
            } else if desktop_file.exists() {
                std::fs::remove_file(&desktop_file)?;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            let agents_dir = home.join("Library/LaunchAgents");
            let plist_path = agents_dir.join("top.conquestmc.launcher.plist");
            if enabled {
                if let Ok(exe) = std::env::current_exe() {
                    std::fs::create_dir_all(&agents_dir)?;
                    let plist = format_macos_launch_agent_plist(&exe.to_string_lossy());
                    std::fs::write(&plist_path, plist)?;
                }
            } else if plist_path.exists() {
                std::fs::remove_file(&plist_path)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_gpu_modes_to_directx_registry_values() {
        assert_eq!(gpu_pref_registry_value("high_performance"), Some("GpuPreference=2;"));
        assert_eq!(gpu_pref_registry_value("dedicated"), Some("GpuPreference=2;"));
        assert_eq!(gpu_pref_registry_value("power_saving"), Some("GpuPreference=1;"));
        assert_eq!(gpu_pref_registry_value("integrated"), Some("GpuPreference=1;"));
        assert_eq!(gpu_pref_registry_value("auto"), None);
        assert_eq!(gpu_pref_registry_value(""), None);

        let (v, k) = classify_gpu("NVIDIA GeForce RTX 4060", "NVIDIA");
        assert_eq!(v, "NVIDIA");
        assert_eq!(k, "discrete");

        let (v2, k2) = classify_gpu("Intel(R) UHD Graphics 770", "Intel Corporation");
        assert_eq!(v2, "Intel");
        assert_eq!(k2, "integrated");

        let settings_on: AppSettings = serde_json::from_str(r#"{"useDedicatedGpu":true}"#).unwrap();
        assert_eq!(resolve_effective_gpu_mode(None, &settings_on), "high_performance");
        assert_eq!(
            resolve_effective_gpu_mode(Some("integrated"), &settings_on),
            "power_saving"
        );

        let settings_off: AppSettings = serde_json::from_str(r#"{"useDedicatedGpu":false}"#).unwrap();
        assert_eq!(resolve_effective_gpu_mode(None, &settings_off), "power_saving");
        assert_eq!(
            resolve_effective_gpu_mode(Some("dedicated"), &settings_off),
            "high_performance"
        );
    }

    #[test]
    fn computes_linux_gpu_offload_env_vars() {
        let nv = linux_gpu_env_vars("dedicated", true);
        assert!(nv.contains(&("DRI_PRIME", "1")));
        assert!(nv.contains(&("__NV_PRIME_RENDER_OFFLOAD", "1")));
        assert!(nv.contains(&("__GLX_VENDOR_LIBRARY_NAME", "nvidia")));

        let amd = linux_gpu_env_vars("high_performance", false);
        assert_eq!(amd, vec![("DRI_PRIME", "1")]);

        assert!(linux_gpu_env_vars("integrated", true).is_empty());
        assert!(linux_gpu_env_vars("auto", true).is_empty());
    }

    #[test]
    fn escapes_macos_plist_xml_and_linux_desktop_exec() {
        let plist = format_macos_launch_agent_plist(r"/Users/A&B/<Test>/Conquest Launcher");
        assert!(plist.contains("/Users/A&amp;B/&lt;Test&gt;/Conquest Launcher"));
        assert!(!plist.contains("A&B"));

        let desktop = format_linux_autostart_desktop(r#"/home/a"b/$c/100%/Conquest.AppImage"#);
        assert!(desktop.contains(r#"Exec="/home/a\"b/\$c/100%%/Conquest.AppImage""#));
    }
}
