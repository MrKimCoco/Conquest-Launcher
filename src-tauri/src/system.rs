#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::OnceLock;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::models::{HardwareInfo, JvmPreset};

/// First Windows 10 build (1803) providing `VirtualAlloc2` required by HotSpot ZGC on Windows.
pub const WINDOWS_ZGC_MIN_BUILD: u32 = 17134;
/// First Windows 10 RTM build; builds below this are Windows 7 / 8 / 8.1.
pub const WINDOWS_10_MIN_BUILD: u32 = 10240;

const WEBVIEW2_DOWNLOAD_URL: &str = "https://developer.microsoft.com/en-us/microsoft-edge/webview2/";

pub fn parse_windows_build_number(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<u32> = trimmed
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok())
        .collect();
    let build = if parts.len() >= 3 && parts[0] <= 10 && parts[1] <= 10 {
        // Dotted Windows version string such as "6.1.7601" or "10.0.19045".
        parts[2]
    } else {
        *parts.first()?
    };
    if build == 0 {
        None
    } else {
        Some(build)
    }
}

pub fn current_windows_build_number() -> Option<u32> {
    #[cfg(windows)]
    {
        static BUILD_NUM: OnceLock<Option<u32>> = OnceLock::new();
        *BUILD_NUM.get_or_init(|| {
            let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
            if let Ok(key) = hklm.open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion") {
                for value_name in ["CurrentBuildNumber", "CurrentBuild"] {
                    if let Ok(val) = key.get_value::<String, _>(value_name) {
                        if let Some(build) = parse_windows_build_number(&val) {
                            return Some(build);
                        }
                    }
                }
            }
            System::kernel_version().and_then(|v| parse_windows_build_number(&v))
        })
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn windows_build_supports_zgc(win_build: Option<u32>) -> bool {
    match win_build {
        Some(build) => build >= WINDOWS_ZGC_MIN_BUILD,
        None => true,
    }
}

pub fn windows_supports_zgc() -> bool {
    windows_build_supports_zgc(current_windows_build_number())
}

pub fn is_legacy_windows_build(win_build: Option<u32>) -> bool {
    matches!(win_build, Some(build) if build < WINDOWS_10_MIN_BUILD)
}

pub fn is_legacy_windows() -> bool {
    is_legacy_windows_build(current_windows_build_number())
}

pub fn is_valid_webview2_version(pv: &str) -> bool {
    let trimmed = pv.trim();
    !trimmed.is_empty() && trimmed != "0.0.0.0"
}

pub fn detect_local_fixed_webview2_dir(exe_path: Option<&Path>) -> Option<PathBuf> {
    let exe_dir = exe_path?.parent()?;
    for folder in ["WebView2", "webview2"] {
        let candidate = exe_dir.join(folder);
        if candidate.join("msedgewebview2.exe").is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn build_missing_webview2_guidance(win_build: Option<u32>) -> (String, String, &'static str) {
    if is_legacy_windows_build(win_build) {
        (
            "Conquest Launcher - WebView2 Runtime v109 Required (Windows 7)".to_string(),
            concat!(
                "Conquest Launcher requires Microsoft Edge WebView2 Runtime to display its interface.\n\n",
                "On Windows 7 SP1, Microsoft's standard online WebView2 installer will not run because Microsoft ended Windows 7 support after version 109.\n\n",
                "To fix this, choose ONE of the following:\n",
                "1. Install Microsoft Edge WebView2 Evergreen Standalone Installer v109 (x64, version 109.0.1518.140).\n",
                "2. Extract Microsoft Edge WebView2 Fixed Version Runtime v109 (x64) into a \"WebView2\" folder next to this launcher executable (or set WEBVIEW2_BROWSER_EXECUTABLE_FOLDER).\n\n",
                "Open the Microsoft Edge WebView2 download page in your browser now?"
            )
            .to_string(),
            WEBVIEW2_DOWNLOAD_URL,
        )
    } else {
        (
            "Conquest Launcher - WebView2 Runtime Required".to_string(),
            concat!(
                "Conquest Launcher requires Microsoft Edge WebView2 Runtime to display its interface.\n\n",
                "Please install the Microsoft Edge WebView2 Evergreen Runtime (x64) and relaunch Conquest Launcher.\n\n",
                "Open the official Microsoft Edge WebView2 download page in your browser now?"
            )
            .to_string(),
            WEBVIEW2_DOWNLOAD_URL,
        )
    }
}

#[cfg(windows)]
fn has_installed_webview2_runtime() -> bool {
    if let Ok(folder) = std::env::var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER") {
        let trimmed = folder.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_dir() {
            return true;
        }
    }

    if let Some(local_dir) = detect_local_fixed_webview2_dir(std::env::current_exe().ok().as_deref()) {
        std::env::set_var("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER", &local_dir);
        return true;
    }

    let reg_targets: &[(winreg::HKEY, &str)] = &[
        (
            winreg::enums::HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
        (
            winreg::enums::HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
        (
            winreg::enums::HKEY_CURRENT_USER,
            r"Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        ),
    ];

    for (root, subkey) in reg_targets {
        let hive = winreg::RegKey::predef(*root);
        if let Ok(key) = hive.open_subkey(subkey) {
            if let Ok(pv) = key.get_value::<String, _>("pv") {
                if is_valid_webview2_version(&pv) {
                    return true;
                }
            }
        }
    }

    false
}

#[cfg(windows)]
fn show_windows_yes_no_warning(title: &str, message: &str) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(
            hwnd: *mut core::ffi::c_void,
            lp_text: *const u16,
            lp_caption: *const u16,
            u_type: u32,
        ) -> i32;
    }

    const MB_YESNO: u32 = 0x0000_0004;
    const MB_ICONWARNING: u32 = 0x0000_0030;
    const MB_SETFOREGROUND: u32 = 0x0001_0000;
    const IDYES: i32 = 6;

    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let msg_w: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
    let res = unsafe {
        MessageBoxW(
            core::ptr::null_mut(),
            msg_w.as_ptr(),
            title_w.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_SETFOREGROUND,
        )
    };
    res == IDYES
}

/// Ensures Microsoft Edge WebView2 Runtime is available before starting Tauri on Windows.
/// Returns `false` when WebView2 is missing and an OS-aware guidance dialog has been shown.
pub fn ensure_windows_webview2_ready() -> bool {
    #[cfg(windows)]
    {
        if has_installed_webview2_runtime() {
            return true;
        }
        let (title, body, url) = build_missing_webview2_guidance(current_windows_build_number());
        if show_windows_yes_no_warning(&title, &body) {
            let mut cmd = std::process::Command::new("cmd");
            cmd.args(["/c", "start", "", url]);
            cmd.creation_flags(0x0800_0000);
            let _ = cmd.spawn();
        }
        false
    }
    #[cfg(not(windows))]
    {
        true
    }
}

pub fn is_trimmable_webview_process_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.contains("msedgewebview2") || lower.contains("webview2")
}

/// Ask Windows to trim cold/unused working-set pages from the launcher and its
/// child WebView2 processes so Minecraft receives maximum physical RAM.
/// Uses Win32 `kernel32.dll` APIs supported since Windows XP / Windows 7 SP1.
pub fn trim_process_tree_memory() -> usize {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> *mut core::ffi::c_void;
            fn SetProcessWorkingSetSizeEx(
                h_process: *mut core::ffi::c_void,
                dw_minimum_working_set_size: usize,
                dw_maximum_working_set_size: usize,
                flags: u32,
            ) -> i32;
            fn CloseHandle(h_object: *mut core::ffi::c_void) -> i32;
        }

        const PROCESS_SET_QUOTA: u32 = 0x0100;
        const PROCESS_QUERY_INFORMATION: u32 = 0x0400;

        let self_u32 = std::process::id();
        let self_pid = Pid::from_u32(self_u32);
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );

        let mut target_pids = vec![self_u32];
        for (pid, proc_info) in sys.processes() {
            if *pid == self_pid {
                continue;
            }
            let pname = proc_info.name().to_string_lossy();
            if !is_trimmable_webview_process_name(&pname) {
                continue;
            }
            let mut cursor = proc_info.parent();
            let mut depth = 0usize;
            while let Some(parent_pid) = cursor {
                if parent_pid == self_pid {
                    target_pids.push(pid.as_u32());
                    break;
                }
                depth += 1;
                if depth > 8 {
                    break;
                }
                cursor = sys.process(parent_pid).and_then(|p| p.parent());
            }
        }

        let mut trimmed = 0usize;
        for pid in target_pids {
            unsafe {
                let handle = OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION, 0, pid);
                if !handle.is_null() {
                    if SetProcessWorkingSetSizeEx(handle, usize::MAX, usize::MAX, 0) != 0 {
                        trimmed += 1;
                    }
                    let _ = CloseHandle(handle);
                }
            }
        }
        trimmed
    }
    #[cfg(not(windows))]
    {
        0
    }
}

pub fn current_available_ram_mb() -> u64 {
    let mut sys = System::new();
    sys.refresh_memory();
    (sys.available_memory() / (1024 * 1024)).max(256)
}

pub fn recommend_for_specs_for_platform(
    logical_cores: usize,
    total_ram_mb: u64,
    _zgc_supported: bool,
) -> (u32, String, String) {
    let rec_ram = if total_ram_mb <= 4608 {
        2048
    } else if total_ram_mb <= 8704 {
        3072
    } else if total_ram_mb <= 17408 {
        4096
    } else if total_ram_mb <= 28672 {
        6144
    } else {
        8192
    };

    if logical_cores <= 4 || total_ram_mb <= 6656 {
        (rec_ram, "low_end".to_string(), "low_end".to_string())
    } else if logical_cores >= 8 && total_ram_mb >= 12288 {
        // Default to fast-boot G1GC; ZGC remains selectable in Settings for 32 GB+ systems.
        (rec_ram, "modpack_g1gc".to_string(), "high_perf".to_string())
    } else {
        (rec_ram, "modpack_g1gc".to_string(), "balanced".to_string())
    }
}

pub fn recommend_for_specs(logical_cores: usize, total_ram_mb: u64) -> (u32, String, String) {
    recommend_for_specs_for_platform(logical_cores, total_ram_mb, true)
}

pub fn detect_hardware() -> HardwareInfo {
    let mut sys = System::new_all();
    sys.refresh_cpu_all();
    sys.refresh_memory();

    let cpus = sys.cpus();
    let cpu_brand = cpus
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Generic CPU".to_string());
    let physical_cores = sys.physical_core_count().unwrap_or(cpus.len()).max(1);
    let logical_cores = cpus.len().max(1);
    let total_ram_mb = (sys.total_memory() / (1024 * 1024)).max(1024);
    let available_ram_mb = (sys.available_memory() / (1024 * 1024)).max(512);
    let (recommended_ram_mb, recommended_preset, recommended_tier) =
        recommend_for_specs_for_platform(logical_cores, total_ram_mb, windows_supports_zgc());

    HardwareInfo {
        cpu_brand,
        physical_cores,
        logical_cores,
        total_ram_mb,
        available_ram_mb,
        recommended_ram_mb,
        recommended_preset,
        recommended_tier,
        os_name: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
    }
}

fn is_explicit_gc_flag(token: &str) -> bool {
    let lower = token.trim().to_ascii_lowercase();
    lower.starts_with("-xx:+use") && lower.ends_with("gc")
}

fn is_zgc_only_flag(token: &str) -> bool {
    let trimmed = token.trim();
    trimmed.eq_ignore_ascii_case("-XX:+UseZGC")
        || trimmed.eq_ignore_ascii_case("-XX:+ZGenerational")
        || trimmed.eq_ignore_ascii_case("-XX:+ZUncommit")
        || trimmed.to_ascii_lowercase().starts_with("-xx:zuncommitdelay=")
}

pub fn resolve_jvm_args_for_platform(
    preset_str: &str,
    java_major: u32,
    ram_mb: u32,
    logical_cores: usize,
    custom_args: &str,
    zgc_supported: bool,
) -> Vec<String> {
    let safe_ram = ram_mb.clamp(512, 65536);
    let cores = logical_cores.max(1);
    let preset = JvmPreset::from_str_lossy(preset_str);
    let init_ram = match preset {
        JvmPreset::ModpackG1gc => (safe_ram / 4).clamp(512, 1536).min(safe_ram),
        _ => {
            if safe_ram >= 4096 {
                1024
            } else {
                safe_ram.min(512)
            }
        }
    };
    let mut args = vec![
        format!("-Xms{}M", init_ram),
        format!("-Xmx{}M", safe_ram),
    ];

    match preset {
        JvmPreset::LowEnd => {
            let gc_threads = (cores / 2).clamp(1, 2);
            args.extend([
                "-Xshare:auto".into(),
                "-XX:+UseG1GC".into(),
                format!("-XX:ParallelGCThreads={gc_threads}"),
                "-XX:ConcGCThreads=1".into(),
                "-XX:+UnlockExperimentalVMOptions".into(),
                "-XX:G1NewSizePercent=15".into(),
                "-XX:G1MaxNewSizePercent=35".into(),
                "-XX:MaxGCPauseMillis=65".into(),
                "-XX:+PerfDisableSharedMem".into(),
                "-XX:SoftRefLRUPolicyMSPerMB=50".into(),
                "-Djava.net.preferIPv4Stack=true".into(),
            ]);
        }
        JvmPreset::ConquestZgc => {
            if zgc_supported && java_major >= 25 {
                args.extend([
                    "-XX:+UseZGC".into(),
                    "-XX:+UseCompactObjectHeaders".into(),
                    "--add-modules=jdk.incubator.vector".into(),
                    "-XX:+DisableExplicitGC".into(),
                    "-XX:+PerfDisableSharedMem".into(),
                    "-XX:SoftRefLRUPolicyMSPerMB=50".into(),
                    "-XX:ZUncommitDelay=30".into(),
                    "-Djava.net.preferIPv4Stack=true".into(),
                ]);
            } else if zgc_supported && java_major >= 21 {
                args.extend([
                    "-XX:+UseZGC".into(),
                    "-XX:+ZGenerational".into(),
                    "-XX:+DisableExplicitGC".into(),
                    "-XX:+PerfDisableSharedMem".into(),
                    "-XX:SoftRefLRUPolicyMSPerMB=50".into(),
                    "-XX:ZUncommitDelay=30".into(),
                    "-Djava.net.preferIPv4Stack=true".into(),
                ]);
            } else {
                args.extend([
                    "-Xshare:auto".into(),
                    "-XX:+UseG1GC".into(),
                    "-XX:+ParallelRefProcEnabled".into(),
                    "-XX:MaxGCPauseMillis=50".into(),
                    "-XX:+UnlockExperimentalVMOptions".into(),
                    "-XX:+DisableExplicitGC".into(),
                    "-XX:G1NewSizePercent=20".into(),
                    "-XX:G1MaxNewSizePercent=40".into(),
                    "-XX:G1HeapRegionSize=16M".into(),
                    "-XX:G1ReservePercent=15".into(),
                    "-XX:InitiatingHeapOccupancyPercent=35".into(),
                    "-XX:SoftRefLRUPolicyMSPerMB=50".into(),
                    "-XX:+PerfDisableSharedMem".into(),
                    "-Djava.net.preferIPv4Stack=true".into(),
                ]);
            }
        }
        JvmPreset::ModpackG1gc => {
            args.extend([
                "-Xshare:auto".into(),
                "-XX:+UseG1GC".into(),
                "-XX:+ParallelRefProcEnabled".into(),
                "-XX:MaxGCPauseMillis=100".into(),
                "-XX:+UnlockExperimentalVMOptions".into(),
                "-XX:+DisableExplicitGC".into(),
                "-XX:G1NewSizePercent=25".into(),
                "-XX:G1MaxNewSizePercent=45".into(),
                "-XX:G1HeapRegionSize=16M".into(),
                "-XX:G1ReservePercent=15".into(),
                "-XX:InitiatingHeapOccupancyPercent=35".into(),
                "-XX:+PerfDisableSharedMem".into(),
                "-XX:SoftRefLRUPolicyMSPerMB=50".into(),
                "-Djava.net.preferIPv4Stack=true".into(),
            ]);
        }
        JvmPreset::Custom => {}
    }

    let mut stripped_custom_zgc = false;
    for token in custom_args.split_whitespace() {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !zgc_supported && is_zgc_only_flag(trimmed) {
            stripped_custom_zgc = true;
            continue;
        }
        args.push(trimmed.to_string());
    }

    if stripped_custom_zgc && !args.iter().any(|a| is_explicit_gc_flag(a)) {
        args.push("-XX:+UseG1GC".into());
    }

    args
}

pub fn resolve_jvm_args(
    preset_str: &str,
    java_major: u32,
    ram_mb: u32,
    logical_cores: usize,
    custom_args: &str,
) -> Vec<String> {
    resolve_jvm_args_for_platform(
        preset_str,
        java_major,
        ram_mb,
        logical_cores,
        custom_args,
        windows_supports_zgc(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_core_pcs_get_low_end_preset() {
        let (ram, preset, tier) = recommend_for_specs(2, 4096);
        assert_eq!(ram, 2048);
        assert_eq!(preset, "low_end");
        assert_eq!(tier, "low_end");

        let (ram4, preset4, _) = recommend_for_specs(4, 8192);
        assert_eq!(ram4, 3072);
        assert_eq!(preset4, "low_end");
    }

    #[test]
    fn high_spec_pcs_recommend_fast_boot_g1gc_and_keep_opt_in_zgc_safe() {
        let (ram, preset, tier) = recommend_for_specs(12, 16384);
        assert_eq!(ram, 4096);
        assert_eq!(preset, "modpack_g1gc");
        assert_eq!(tier, "high_perf");

        let (ram32, preset32, _) = recommend_for_specs(16, 32768);
        assert_eq!(ram32, 8192);
        assert_eq!(preset32, "modpack_g1gc");

        let g1_flags = resolve_jvm_args_for_platform("modpack_g1gc", 21, 6144, 12, "", true);
        assert!(g1_flags.contains(&"-Xms1536M".to_string()));
        assert!(g1_flags.contains(&"-Xmx6144M".to_string()));
        assert!(g1_flags.contains(&"-Xshare:auto".to_string()));
        assert!(g1_flags.contains(&"-XX:+UseG1GC".to_string()));
        assert!(g1_flags.contains(&"-XX:InitiatingHeapOccupancyPercent=35".to_string()));

        let flags25 = resolve_jvm_args_for_platform("conquest_zgc", 25, 6144, 12, "-DFoo=bar", true);
        assert!(flags25.contains(&"-XX:+UseZGC".to_string()));
        assert!(flags25.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
        assert!(flags25.contains(&"--add-modules=jdk.incubator.vector".to_string()));
        assert!(flags25.contains(&"-DFoo=bar".to_string()));

        // Fallback safely when running older Java 17 under conquest_zgc preset
        let flags17 = resolve_jvm_args_for_platform("conquest_zgc", 17, 4096, 8, "", true);
        assert!(flags17.contains(&"-XX:+UseG1GC".to_string()));
        assert!(flags17.contains(&"-XX:+ParallelRefProcEnabled".to_string()));
        assert!(!flags17.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
    }

    #[test]
    fn trimmable_webview_filter_never_touches_minecraft_java_processes() {
        assert!(is_trimmable_webview_process_name("msedgewebview2.exe"));
        assert!(is_trimmable_webview_process_name("MSEdgeWebView2.exe"));
        assert!(!is_trimmable_webview_process_name("javaw.exe"));
        assert!(!is_trimmable_webview_process_name("java.exe"));
        assert!(!is_trimmable_webview_process_name("horizon-client.exe"));
    }

    #[test]
    fn resolve_jvm_args_uses_lightweight_initial_heap_without_pretouch() {
        let zgc25 = resolve_jvm_args_for_platform("conquest_zgc", 25, 6144, 12, "", true);
        assert!(zgc25.contains(&"-Xms1024M".to_string()));
        assert!(zgc25.contains(&"-Xmx6144M".to_string()));
        assert!(zgc25.contains(&"-XX:+UseZGC".to_string()));
        assert!(zgc25.contains(&"-XX:+PerfDisableSharedMem".to_string()));
        assert!(!zgc25.contains(&"-XX:+AlwaysPreTouch".to_string()));

        let zgc21 = resolve_jvm_args_for_platform("conquest_zgc", 21, 3072, 12, "", true);
        assert!(zgc21.contains(&"-Xms512M".to_string()));
        assert!(zgc21.contains(&"-XX:+ZGenerational".to_string()));
        assert!(!zgc21.contains(&"-XX:+AlwaysPreTouch".to_string()));

        let g17 = resolve_jvm_args_for_platform("conquest_zgc", 17, 6144, 12, "", true);
        assert!(g17.contains(&"-Xms1024M".to_string()));
        assert!(g17.contains(&"-XX:+DisableExplicitGC".to_string()));
        assert!(g17.contains(&"-Djava.net.preferIPv4Stack=true".to_string()));
        assert!(!g17.contains(&"-XX:+AlwaysPreTouch".to_string()));
    }

    #[test]
    fn pre_win10_1803_disables_zgc_and_falls_back_to_g1gc() {
        assert_eq!(parse_windows_build_number("7601"), Some(7601));
        assert_eq!(parse_windows_build_number(" 17134 "), Some(17134));
        assert_eq!(parse_windows_build_number("6.1.7601"), Some(7601));
        assert_eq!(parse_windows_build_number("10.0.19045"), Some(19045));
        assert_eq!(parse_windows_build_number("10.0.26100.1234"), Some(26100));
        assert_eq!(parse_windows_build_number(""), None);
        assert_eq!(parse_windows_build_number("0"), None);

        // Windows 7 SP1 (7601), Windows 8.1 (9600), Windows 10 1709 (16299) lack VirtualAlloc2
        assert!(!windows_build_supports_zgc(Some(7601)));
        assert!(!windows_build_supports_zgc(Some(9600)));
        assert!(!windows_build_supports_zgc(Some(17133)));
        assert!(windows_build_supports_zgc(Some(17134)));
        assert!(windows_build_supports_zgc(Some(26100)));
        assert!(windows_build_supports_zgc(None));

        assert!(is_legacy_windows_build(Some(7601)));
        assert!(is_legacy_windows_build(Some(9600)));
        assert!(!is_legacy_windows_build(Some(10240)));
        assert!(!is_legacy_windows_build(None));

        let (_, win7_preset, tier) = recommend_for_specs_for_platform(12, 16384, false);
        assert_eq!(win7_preset, "modpack_g1gc");
        assert_eq!(tier, "high_perf");

        for java_ver in [21, 25] {
            let flags = resolve_jvm_args_for_platform("conquest_zgc", java_ver, 6144, 12, "", false);
            assert!(flags.contains(&"-XX:+UseG1GC".to_string()));
            assert!(!flags.contains(&"-XX:+UseZGC".to_string()));
            assert!(!flags.contains(&"-XX:+ZGenerational".to_string()));
            assert!(!flags.contains(&"-XX:ZUncommitDelay=30".to_string()));
        }

        let custom_flags = resolve_jvm_args_for_platform(
            "custom",
            21,
            4096,
            8,
            "-XX:+UseZGC -XX:+ZGenerational -XX:ZUncommitDelay=30 -DFoo=1",
            false,
        );
        assert!(custom_flags.contains(&"-XX:+UseG1GC".to_string()));
        assert!(custom_flags.contains(&"-DFoo=1".to_string()));
        assert!(!custom_flags.contains(&"-XX:+UseZGC".to_string()));
        assert!(!custom_flags.contains(&"-XX:+ZGenerational".to_string()));

        // Do not append duplicate -XX:+UseG1GC if custom args already select another GC
        let parallel_flags = resolve_jvm_args_for_platform(
            "custom",
            21,
            4096,
            8,
            "-XX:+UseParallelGC -XX:+ZUncommit",
            false,
        );
        assert!(parallel_flags.contains(&"-XX:+UseParallelGC".to_string()));
        assert!(!parallel_flags.contains(&"-XX:+UseG1GC".to_string()));
        assert!(!parallel_flags.contains(&"-XX:+ZUncommit".to_string()));
    }

    #[test]
    fn validates_webview2_version_and_win7_guidance() {
        assert!(is_valid_webview2_version("109.0.1518.140"));
        assert!(is_valid_webview2_version("132.0.2957.115"));
        assert!(!is_valid_webview2_version(""));
        assert!(!is_valid_webview2_version("   "));
        assert!(!is_valid_webview2_version("0.0.0.0"));

        let (win7_title, win7_msg, win7_url) = build_missing_webview2_guidance(Some(7601));
        assert!(win7_title.contains("Windows 7"));
        assert!(win7_msg.contains("109"));
        assert!(win7_msg.contains("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER"));
        assert!(win7_url.starts_with("https://"));

        let (win11_title, win11_msg, _) = build_missing_webview2_guidance(Some(26100));
        assert!(!win11_title.contains("Windows 7"));
        assert!(win11_msg.contains("Evergreen"));
    }
}
