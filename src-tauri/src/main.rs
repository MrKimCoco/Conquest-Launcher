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
    lower == "conquest-launcher.exe"
        || lower == "conquest-launcher"
        || lower == "conquest-launcher-update.exe"
        || lower == "conquest-launcher-update"
        || lower == "conquest launcher.exe"
        || lower == "conquest launcher"
        || (lower.starts_with("conquestlauncher")
            && (lower.ends_with(".exe") || !lower.contains('.')))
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

fn apply_binary_replacement(source: &Path, target: &Path, parent_pid: Option<u32>) -> bool {
    if paths_match(source, target) {
        return false;
    }

    // Phase 1: Give the previous launcher ~1.2s to finish shutting down gracefully on its own.
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(120));
        if std::fs::copy(source, target).is_ok() {
            return true;
        }
    }

    // Phase 2: Ensure any lingering previous launcher instance is closed so it releases the binary.
    let _ = terminate_other_launcher_processes(parent_pid, Some(target));

    for _ in 0..45 {
        std::thread::sleep(Duration::from_millis(120));
        if std::fs::copy(source, target).is_ok() {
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

fn try_handle_self_update_args() -> bool {
    let args: Vec<String> = std::env::args().collect();
    match parse_self_update_args(&args) {
        SelfUpdateAction::ApplyUpdate { target, parent_pid } => {
            if let Ok(self_exe) = std::env::current_exe() {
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
            if let Ok(self_exe) = std::env::current_exe() {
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

fn main() {
    if try_handle_self_update_args() {
        return;
    }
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
        assert!(is_updates_dir_exe(Path::new(
            r"C:\Users\Test\AppData\Roaming\ConquestLauncher\meta\updates\conquest-launcher.exe"
        )));
        assert!(!is_updates_dir_exe(Path::new(
            r"C:\Users\Test\AppData\Local\Conquest Launcher\conquest-launcher.exe"
        )));

        assert!(is_launcher_process_name("conquest-launcher.exe"));
        assert!(is_launcher_process_name("Conquest-Launcher-Update.EXE"));
        assert!(is_launcher_process_name("Conquest Launcher.exe"));
        assert!(is_launcher_process_name("ConquestLauncher-3.1.6.exe"));
        assert!(!is_launcher_process_name("javaw.exe"));
        assert!(!is_launcher_process_name("horizon-client.exe"));
    }
}
