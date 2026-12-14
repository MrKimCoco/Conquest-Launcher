#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::time::Duration;

fn try_handle_self_update_args() -> bool {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--apply-update") {
        if let Some(target_raw) = args.get(pos + 1) {
            let target = PathBuf::from(target_raw);
            if let Ok(self_exe) = std::env::current_exe() {
                if self_exe != target && apply_binary_replacement(&self_exe, &target) {
                    let _ = std::process::Command::new(&target)
                        .arg("--cleanup-update")
                        .arg(&self_exe)
                        .spawn();
                    return true;
                }
            }
        }
    }

    if let Some(pos) = args.iter().position(|a| a == "--cleanup-update") {
        if let Some(temp_raw) = args.get(pos + 1) {
            let temp = PathBuf::from(temp_raw);
            std::thread::spawn(move || {
                for _ in 0..10 {
                    std::thread::sleep(Duration::from_millis(350));
                    if !temp.exists() || std::fs::remove_file(&temp).is_ok() {
                        break;
                    }
                }
            });
        }
    }
    false
}

fn apply_binary_replacement(source: &Path, target: &Path) -> bool {
    // Wait for parent launcher process to release the executable handle before replacing it in place.
    for _ in 0..80 {
        std::thread::sleep(Duration::from_millis(150));
        if std::fs::copy(source, target).is_ok() {
            return true;
        }
    }
    false
}

fn main() {
    if try_handle_self_update_args() {
        return;
    }
    conquest_launcher_lib::run()
}
