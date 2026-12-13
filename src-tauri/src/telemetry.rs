use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::process::ProcessManager;
use crate::storage::Storage;

pub const DEFAULT_TELEMETRY_ENDPOINT: &str = "https://www.conquestmc.top/api/telemetry/heartbeat";
const TELEMETRY_INTERVAL_SECS: u64 = 300;
const INITIAL_DELAY_SECS: u64 = 5;

pub fn build_launcher_heartbeat_payload(
    node_id: &str,
    license_key: &str,
    owner_label: &str,
    app_version: &str,
    mc_version: &str,
) -> Value {
    json!({
        "productType": "launcher",
        "nodeId": node_id.trim(),
        "licenseKey": license_key.trim(),
        "ownerLabel": owner_label.trim(),
        "appVersion": app_version.trim(),
        "mcVersion": mc_version.trim(),
        "osName": format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
        "playerCount": 0,
        "tps": 20.0,
        "mspt": 0.0
    })
}

async fn send_heartbeat_once(
    http: &reqwest::Client,
    storage: &Storage,
    procs: &ProcessManager,
) {
    let Ok(node_id) = storage.get_or_create_telemetry_node_id() else {
        return;
    };
    let settings = storage.get_settings().ok();
    let license_key = settings
        .as_ref()
        .map(|s| s.telemetry_license_key.trim().to_string())
        .unwrap_or_default();
    let owner_label = storage
        .get_active_account_record()
        .ok()
        .flatten()
        .map(|acc| acc.public.username)
        .unwrap_or_default();

    let running_count = procs
        .all_statuses()
        .values()
        .filter(|s| s.as_str() == "running")
        .count();
    let mc_state = if running_count > 0 {
        format!("running:{running_count}")
    } else {
        "idle".to_string()
    };

    let mut payload = build_launcher_heartbeat_payload(
        &node_id,
        &license_key,
        &owner_label,
        env!("CARGO_PKG_VERSION"),
        &mc_state,
    );
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("playerCount".to_string(), json!(running_count));
    }

    let _ = http
        .post(DEFAULT_TELEMETRY_ENDPOINT)
        .timeout(Duration::from_secs(6))
        .header("User-Agent", concat!("Conquest-Launcher/", env!("CARGO_PKG_VERSION")))
        .json(&payload)
        .send()
        .await;
}

pub fn spawn_telemetry_loop(
    http: reqwest::Client,
    storage: Arc<Storage>,
    procs: Arc<ProcessManager>,
) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(INITIAL_DELAY_SECS)).await;
        loop {
            send_heartbeat_once(&http, &storage, &procs).await;
            tokio::time::sleep(Duration::from_secs(TELEMETRY_INTERVAL_SECS)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_launcher_heartbeat_payload() {
        let payload = build_launcher_heartbeat_payload(
            " lch-1234567890abcdef ",
            " CMCT-AAAA-BBBB-CCCC ",
            " Steve ",
            "2.4.0",
            "idle",
        );

        assert_eq!(payload["productType"], "launcher");
        assert_eq!(payload["nodeId"], "lch-1234567890abcdef");
        assert_eq!(payload["licenseKey"], "CMCT-AAAA-BBBB-CCCC");
        assert_eq!(payload["ownerLabel"], "Steve");
        assert_eq!(payload["appVersion"], "2.4.0");
        assert_eq!(payload["mcVersion"], "idle");
        assert!(payload["osName"]
            .as_str()
            .is_some_and(|s| !s.is_empty()));
        assert_eq!(payload["playerCount"], 0);
    }

    #[test]
    fn storage_persists_telemetry_node_id_and_license_key() {
        let dir = std::env::temp_dir().join(format!(
            "conquest_telemetry_test_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let storage = Storage::open(dir.clone(), 4096, "balanced").expect("open test db");
        let id1 = storage.get_or_create_telemetry_node_id().expect("node id 1");
        assert!(id1.starts_with("lch-"));
        assert_eq!(id1.len(), 20);
        let id2 = storage.get_or_create_telemetry_node_id().expect("node id 2");
        assert_eq!(id1, id2);

        let mut settings = storage.get_settings().expect("get settings");
        assert_eq!(settings.telemetry_license_key, "");
        settings.telemetry_license_key = "  CMCT-TEST-1234  ".to_string();
        let saved = storage.save_settings(&settings).expect("save settings");
        assert_eq!(saved.telemetry_license_key, "CMCT-TEST-1234");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
