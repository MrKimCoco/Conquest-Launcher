#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Debug, PartialEq, Eq)]
enum SelfUpdateAction {
    ApplyUpdate {
        target: PathBuf,
        parent_pid: Option<u32>,
    },
    CleanupUpdate {
        temp_exe: PathBuf,
    },
    None,
}

fn parse_self_update_args(args: &[String]) -> SelfUpdateAction {
    if let Some(pos) = args.iter().position(|a| a == "--apply-update") {
        if let Some(target_raw) = args.get(pos + 1).filter(|s| !s.trim().is_empty()) {
            let parent_pid = args
                .iter()
                .position(|a| a == "--parent-pid")
                .and_then(|p| args.get(p + 1))
                .and_then(|s| s.trim().parse::<u32>().ok());
            return SelfUpdateAction::ApplyUpdate {
                target: PathBuf::from(target_raw),
                parent_pid,
            };
        }
    }

    if let Some(pos) = args.iter().position(|a| a == "--cleanup-update") {
        if let Some(temp_raw) = args.get(pos + 1).filter(|s| !s.trim().is_empty()) {
            return SelfUpdateAction::CleanupUpdate {
                temp_exe: PathBuf::from(temp_raw),
            };
        }
    }

    SelfUpdateAction::None
}

fn is_updates_dir_exe(path: &Path) -> bool {
    path.parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(|n| n.eq_ignore_ascii_case("updates"))
        .unwrap_or(false)
}

fn is_launcher_process_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    let base = lower
        .strip_suffix(".exe")
        .or_else(|| lower.strip_suffix(".appimage"))
        .unwrap_or(&lower);
    base == "conquest-launcher"
        || base == "conquest-launcher-update"
        || base == "conquest launcher"
        || base == "conquest launch"
        || base.starts_with("conquestlauncher")
        || base.starts_with("conquest-launcher-")
}

fn resolve_self_bundle_path(os: &str, appimage_env: Option<&str>, current_exe: &Path) -> PathBuf {
    if os == "linux" {
        if let Some(appimg) = appimage_env.map(str::trim).filter(|s| !s.is_empty()) {
            return PathBuf::from(appimg);
        }
    }
    current_exe.to_path_buf()
}

fn paths_match(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn default_installed_exe() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)?
            .join("Conquest Launcher");
        for name in ["Conquest Launcher.exe", "conquest-launcher.exe"] {
            let candidate = base.join(name);
            if candidate.exists() {
                return Some(candidate);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn discover_other_launcher_exe() -> Option<PathBuf> {
    let self_pid = Pid::from_u32(std::process::id());
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
    );
    for (pid, proc_info) in sys.processes() {
        if *pid == self_pid {
            continue;
        }
        let name = proc_info.name().to_string_lossy();
        if is_launcher_process_name(&name) {
            if let Some(exe) = proc_info.exe() {
                if !is_updates_dir_exe(exe) {
                    return Some(exe.to_path_buf());
                }
            }
        }
    }
    None
}

fn terminate_other_launcher_processes(parent_pid: Option<u32>, target_exe: Option<&Path>) -> usize {
    let self_pid = Pid::from_u32(std::process::id());
    let parent = parent_pid.map(Pid::from_u32);
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
    );

    let mut killed = 0usize;
    for (pid, proc_info) in sys.processes() {
        if *pid == self_pid {
            continue;
        }
        let is_parent = parent.map(|p| p == *pid).unwrap_or(false);
        let name = proc_info.name().to_string_lossy();
        let matches_name = is_launcher_process_name(&name);
        let matches_target = target_exe
            .and_then(|t| proc_info.exe().map(|e| paths_match(e, t)))
            .unwrap_or(false);

        if is_parent || matches_name || matches_target {
            if proc_info.kill() {
                killed += 1;
            }
        }
    }
    killed
}

fn mark_replaced_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            let mut perms = meta.permissions();
            perms.set_mode(perms.mode() | 0o755);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn copy_replacing_target(source: &Path, target: &Path) -> bool {
    #[cfg(unix)]
    {
        if let Some(parent) = target.parent() {
            let staged = parent.join(format!(".conquest-update-{}.tmp", std::process::id()));
            if std::fs::copy(source, &staged).is_ok() {
                mark_replaced_executable(&staged);
                if std::fs::rename(&staged, target).is_ok() {
                    return true;
                }
                let _ = std::fs::remove_file(&staged);
            }
        }
    }
    if std::fs::copy(source, target).is_ok() {
        mark_replaced_executable(target);
        return true;
    }
    false
}

fn apply_binary_replacement(source: &Path, target: &Path, parent_pid: Option<u32>) -> bool {
    if paths_match(source, target) {
        return false;
    }

    // Phase 1: Give the previous launcher ~1.2s to finish shutting down gracefully on its own.
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(120));
        if copy_replacing_target(source, target) {
            return true;
        }
    }

    // Phase 2: Ensure any lingering previous launcher instance is closed so it releases the binary.
    let _ = terminate_other_launcher_processes(parent_pid, Some(target));

    for _ in 0..45 {
        std::thread::sleep(Duration::from_millis(120));
        if copy_replacing_target(source, target) {
            return true;
        }
    }
    false
}

fn launch_replaced_target(target: &Path, temp_self: &Path) -> bool {
    std::process::Command::new(target)
        .arg("--cleanup-update")
        .arg(temp_self)
        .spawn()
        .is_ok()
}

fn current_self_bundle_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let appimage = std::env::var("APPIMAGE").ok();
    Some(resolve_self_bundle_path(
        std::env::consts::OS,
        appimage.as_deref(),
        &exe,
    ))
}

fn try_handle_self_update_args() -> bool {
    let args: Vec<String> = std::env::args().collect();
    match parse_self_update_args(&args) {
        SelfUpdateAction::ApplyUpdate { target, parent_pid } => {
            if let Some(self_exe) = current_self_bundle_path() {
                // If an update was triggered from a binary inside `updates/`, prefer updating the installed copy too.
                let installed_target = if is_updates_dir_exe(&target) {
                    default_installed_exe().filter(|p| !paths_match(p, &self_exe))
                } else {
                    None
                };

                let replaced_primary = apply_binary_replacement(&self_exe, &target, parent_pid);
                let mut final_launch = if replaced_primary {
                    Some(target.clone())
                } else {
                    None
                };

                if let Some(inst) = installed_target {
                    if apply_binary_replacement(&self_exe, &inst, parent_pid) {
                        final_launch = Some(inst);
                    }
                }

                // Always ensure no old launcher instance remains open before launching the new one.
                let _ = terminate_other_launcher_processes(parent_pid, Some(&target));

                if let Some(launch_exe) = final_launch {
                    if launch_replaced_target(&launch_exe, &self_exe) {
                        return true;
                    }
                }
            }
            false
        }
        SelfUpdateAction::CleanupUpdate { temp_exe } => {
            std::thread::spawn(move || {
                for _ in 0..14 {
                    std::thread::sleep(Duration::from_millis(350));
                    if !temp_exe.exists() || std::fs::remove_file(&temp_exe).is_ok() {
                        break;
                    }
                }
            });
            false
        }
        SelfUpdateAction::None => {
            // Compatibility bridge: older launcher versions (<= 3.1.3) spawned the downloaded exe
            // inside `updates/` without `--apply-update` and without exiting themselves.
            if let Some(self_exe) = current_self_bundle_path() {
                if is_updates_dir_exe(&self_exe) {
                    let target = discover_other_launcher_exe()
                        .or_else(default_installed_exe)
                        .filter(|p| !paths_match(p, &self_exe));
                    let _ = terminate_other_launcher_processes(None, target.as_deref());
                    if let Some(target_exe) = target {
                        if apply_binary_replacement(&self_exe, &target_exe, None)
                            && launch_replaced_target(&target_exe, &self_exe)
                        {
                            return true;
                        }
                    }
                }
            }
            false
        }
    }
}

const WEBVIEW2_LEAN_FLAGS: &[&str] = &[
    "--in-process-gpu",
    "--enable-low-end-device-mode",
    "--js-flags=--max-old-space-size=80",
    "--renderer-process-limit=2",
    "--disk-cache-size=16777216",
    "--media-cache-size=1",
    "--disable-extensions",
    "--disable-component-update",
    "--disable-background-networking",
    "--disable-domain-reliability",
    "--no-pings",
    "--disable-features=msEdgeSidebarV2,msSmartScreenProtection,Translate,OptimizationHints,MediaRouter",
];

fn build_webview2_memory_args(existing: Option<&str>) -> String {
    let mut out = existing.unwrap_or("").trim().to_string();
    for flag in WEBVIEW2_LEAN_FLAGS {
        let prefix = flag.split('=').next().unwrap_or(flag);
        if !out.contains(prefix) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(flag);
        }
    }
    out
}

#[cfg(windows)]
fn configure_low_memory_webview2_env() {
    let existing = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").ok();
    let merged = build_webview2_memory_args(existing.as_deref());
    std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", merged);

    // Use a dedicated lean WebView2 data directory so upgrading from older launcher versions
    // with different browser flags never fails with HRESULT 0x8007139F and sheds old cache bloat.
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            let lean_dir = PathBuf::from(local_app_data)
                .join("Conquest Launcher")
                .join("WebView2Lean");
            let _ = std::fs::create_dir_all(&lean_dir);
            std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", lean_dir);
        }
    }
}

fn main() {
    if try_handle_self_update_args() {
        return;
    }
    #[cfg(windows)]
    configure_low_memory_webview2_env();
    conquest_launcher_lib::run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_apply_update_with_and_without_parent_pid() {
        let legacy = vec![
            "update.exe".into(),
            "--apply-update".into(),
            r"C:\App\conquest-launcher.exe".into(),
        ];
        assert_eq!(
            parse_self_update_args(&legacy),
            SelfUpdateAction::ApplyUpdate {
                target: PathBuf::from(r"C:\App\conquest-launcher.exe"),
                parent_pid: None,
            }
        );

        let modern = vec![
            "update.exe".into(),
            "--apply-update".into(),
            r"C:\App\conquest-launcher.exe".into(),
            "--parent-pid".into(),
            "4242".into(),
        ];
        assert_eq!(
            parse_self_update_args(&modern),
            SelfUpdateAction::ApplyUpdate {
                target: PathBuf::from(r"C:\App\conquest-launcher.exe"),
                parent_pid: Some(4242),
            }
        );
    }

    #[test]
    fn parses_cleanup_update_arg() {
        let args = vec![
            "conquest-launcher.exe".into(),
            "--cleanup-update".into(),
            r"C:\Meta\updates\conquest-launcher-update.exe".into(),
        ];
        assert_eq!(
            parse_self_update_args(&args),
            SelfUpdateAction::CleanupUpdate {
                temp_exe: PathBuf::from(r"C:\Meta\updates\conquest-launcher-update.exe"),
            }
        );
    }

    #[test]
    fn detects_updates_dir_and_launcher_process_names_safely() {
        let updates_exe = Path::new("ConquestLauncher")
            .join("meta")
            .join("updates")
            .join("conquest-launcher.exe");
        let installed_exe = Path::new("Conquest Launcher").join("conquest-launcher.exe");
        assert!(is_updates_dir_exe(&updates_exe));
        assert!(!is_updates_dir_exe(&installed_exe));

        assert!(is_launcher_process_name("conquest-launcher.exe"));
        assert!(is_launcher_process_name("Conquest-Launcher-Update.EXE"));
        assert!(is_launcher_process_name("Conquest Launcher.exe"));
        assert!(is_launcher_process_name("ConquestLauncher-3.1.6.exe"));
        assert!(is_launcher_process_name("Conquest Launcher"));
        assert!(is_launcher_process_name("conquest-launcher-update.AppImage"));
        assert!(is_launcher_process_name("Conquest Launch"));
        assert!(!is_launcher_process_name("javaw.exe"));
        assert!(!is_launcher_process_name("horizon-client.exe"));
    }

    #[test]
    fn resolves_appimage_bundle_path_over_mounted_inner_elf() {
        let inner = Path::new("/tmp/.mount_Conq123/usr/bin/Conquest Launcher");
        let appimg = resolve_self_bundle_path("linux", Some("/home/u/ConquestLauncher.AppImage"), inner);
        assert_eq!(appimg, PathBuf::from("/home/u/ConquestLauncher.AppImage"));

        let empty_env = resolve_self_bundle_path("linux", Some("   "), inner);
        assert_eq!(empty_env, inner.to_path_buf());

        let win = resolve_self_bundle_path("windows", Some("/ignored"), Path::new(r"C:\App\Conquest Launcher.exe"));
        assert_eq!(win, PathBuf::from(r"C:\App\Conquest Launcher.exe"));
    }

    #[test]
    fn builds_idempotent_low_memory_webview2_args() {
        let fresh = build_webview2_memory_args(None);
        assert!(fresh.contains("--in-process-gpu"));
        assert!(fresh.contains("--enable-low-end-device-mode"));
        assert!(fresh.contains("--js-flags=--max-old-space-size=80"));
        assert!(fresh.contains("--renderer-process-limit=2"));
        assert!(fresh.contains("--disk-cache-size=16777216"));
        assert!(fresh.contains("--media-cache-size=1"));
        assert!(fresh.contains("--disable-extensions"));

        let preserved = build_webview2_memory_args(Some("--js-flags=--max-old-space-size=128 --custom-flag"));
        assert!(preserved.contains("--js-flags=--max-old-space-size=128"));
        assert!(!preserved.contains("--max-old-space-size=80"));
        assert!(preserved.contains("--in-process-gpu"));
        assert!(preserved.contains("--custom-flag"));
        assert!(preserved.contains("--disable-component-update"));
    }
}
