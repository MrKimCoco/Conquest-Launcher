#[cfg(any(windows, unix))]
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Mutex;

use chrono::Utc;
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::{acquire_xbox_live_xsts_for_relying_party, new_random_id};
use crate::error::{AppResult, LauncherError};
use crate::models::{AccountRecord, FriendEntry, FriendsListResponse};
use crate::storage::Storage;

pub const DISCORD_OP_HANDSHAKE: u32 = 0;
pub const DISCORD_OP_FRAME: u32 = 1;
pub const DISCORD_OP_CLOSE: u32 = 2;

const DEFAULT_DISCORD_CLIENT_ID: &str = "450485984333660181";

#[derive(Debug, Clone)]
struct PresenceSession {
    instance_id: String,
    instance_name: String,
    mc_version: String,
    loader: String,
    server: Option<String>,
    started_at_unix: i64,
}

struct DiscordRpcInner {
    #[cfg(windows)]
    pipe: Option<std::fs::File>,
    #[cfg(unix)]
    pipe: Option<std::os::unix::net::UnixStream>,
    session: Option<PresenceSession>,
    launcher_started_at: i64,
    enabled: bool,
    share_server: bool,
}

pub struct DiscordRpcManager {
    client_id: String,
    inner: Mutex<DiscordRpcInner>,
}

impl Default for DiscordRpcManager {
    fn default() -> Self {
        let client_id = std::env::var("CONQUEST_DISCORD_APP_ID")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_DISCORD_CLIENT_ID.to_string());
        Self {
            client_id,
            inner: Mutex::new(DiscordRpcInner {
                #[cfg(any(windows, unix))]
                pipe: None,
                session: None,
                launcher_started_at: Utc::now().timestamp(),
                enabled: false,
                share_server: false,
            }),
        }
    }
}

pub fn encode_ipc_frame(opcode: u32, payload: &serde_json::Value) -> AppResult<Vec<u8>> {
    let body = serde_json::to_vec(payload)?;
    let len = body.len() as u32;
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

pub fn decode_ipc_frame(bytes: &[u8]) -> Option<(u32, serde_json::Value)> {
    if bytes.len() < 8 {
        return None;
    }
    let op = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let len = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
    if bytes.len() < 8 + len {
        return None;
    }
    let val: serde_json::Value = serde_json::from_slice(&bytes[8..8 + len]).ok()?;
    Some((op, val))
}

pub fn build_set_activity_payload(
    pid: u32,
    instance_name: &str,
    mc_version: &str,
    loader: &str,
    server: Option<&str>,
    share_server: bool,
    start_ts: i64,
    nonce: &str,
) -> serde_json::Value {
    let clean_loader = {
        let l = loader.trim();
        if l.is_empty() {
            "Vanilla".to_string()
        } else {
            let mut chars = l.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => "Vanilla".to_string(),
            }
        }
    };
    let details = format!("Playing {}", instance_name.trim());
    let state = match (share_server, server.map(str::trim).filter(|s| !s.is_empty())) {
        (true, Some(srv)) => format!("On {srv} · Minecraft {mc_version} ({clean_loader})"),
        _ => format!("Minecraft {mc_version} ({clean_loader})"),
    };

    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid,
            "activity": {
                "details": details,
                "state": state,
                "timestamps": {
                    "start": start_ts
                },
                "assets": {
                    "large_image": "overworld",
                    "large_text": "Conquest Launcher"
                }
            }
        },
        "nonce": nonce
    })
}

pub fn build_idle_activity_payload(pid: u32, start_ts: i64, nonce: &str) -> serde_json::Value {
    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid,
            "activity": {
                "details": "In Conquest Launcher",
                "state": "Browsing modpacks & instances",
                "timestamps": {
                    "start": start_ts
                },
                "assets": {
                    "large_image": "overworld",
                    "large_text": "Conquest Launcher"
                }
            }
        },
        "nonce": nonce
    })
}

pub fn build_clear_activity_payload(pid: u32, nonce: &str) -> serde_json::Value {
    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid
        },
        "nonce": nonce
    })
}

pub fn validate_ipc_response_frame(op: u32, body: &[u8]) -> std::io::Result<()> {
    if op == DISCORD_OP_CLOSE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "Discord IPC closed the connection",
        ));
    }
    if !body.is_empty() {
        if let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) {
            if val.get("evt").and_then(|v| v.as_str()) == Some("ERROR") {
                let msg = val
                    .get("data")
                    .and_then(|d| d.get("message"))
                    .and_then(|m| m.as_str())
                    .unwrap_or("Discord RPC error");
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    msg.to_string(),
                ));
            }
        }
    }
    Ok(())
}

#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn discord_unix_socket_candidates(env_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in env_dirs {
        for idx in 0..10 {
            let sock = format!("discord-ipc-{idx}");
            out.push(dir.join(&sock));
            out.push(dir.join("snap.discord").join(&sock));
            out.push(dir.join("app/com.discordapp.Discord").join(&sock));
        }
    }
    out
}

#[cfg(any(windows, unix))]
fn read_ipc_response<R: Read>(pipe: &mut R) -> std::io::Result<()> {
    let mut header = [0u8; 8];
    pipe.read_exact(&mut header)?;
    let op = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let capped = len.min(64 * 1024);
    let mut buf = vec![0u8; capped];
    if capped > 0 {
        pipe.read_exact(&mut buf)?;
    }
    if len > capped {
        let mut discard = [0u8; 1024];
        let mut remaining = len - capped;
        while remaining > 0 {
            let chunk = remaining.min(discard.len());
            pipe.read_exact(&mut discard[..chunk])?;
            remaining -= chunk;
        }
    }
    validate_ipc_response_frame(op, &buf)
}

#[cfg(windows)]
fn open_and_handshake_discord_pipe(client_id: &str) -> Option<std::fs::File> {
    use std::fs::OpenOptions;
    let handshake = serde_json::json!({
        "v": 1,
        "client_id": client_id
    });
    let frame = encode_ipc_frame(DISCORD_OP_HANDSHAKE, &handshake).ok()?;

    for idx in 0..10 {
        let pipe_path = format!(r"\\.\pipe\discord-ipc-{idx}");
        let Ok(mut file) = OpenOptions::new().read(true).write(true).open(&pipe_path) else {
            continue;
        };
        if file.write_all(&frame).is_ok() && file.flush().is_ok() {
            if read_ipc_response(&mut file).is_ok() {
                return Some(file);
            }
        }
    }
    None
}

#[cfg(unix)]
fn open_and_handshake_discord_pipe(client_id: &str) -> Option<std::os::unix::net::UnixStream> {
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let handshake = serde_json::json!({
        "v": 1,
        "client_id": client_id
    });
    let frame = encode_ipc_frame(DISCORD_OP_HANDSHAKE, &handshake).ok()?;
    let mut dirs = Vec::new();
    for key in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Ok(v) = std::env::var(key) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if !dirs.contains(&p) {
                    dirs.push(p);
                }
            }
        }
    }
    let tmp = PathBuf::from("/tmp");
    if !dirs.contains(&tmp) {
        dirs.push(tmp);
    }

    for sock_path in discord_unix_socket_candidates(&dirs) {
        let Ok(mut stream) = UnixStream::connect(&sock_path) else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(800)));
        if stream.write_all(&frame).is_ok() && stream.flush().is_ok() {
            if read_ipc_response(&mut stream).is_ok() {
                return Some(stream);
            }
        }
    }
    None
}

impl DiscordRpcManager {
    fn send_frame_locked(&self, inner: &mut DiscordRpcInner, payload: &serde_json::Value) {
        #[cfg(any(windows, unix))]
        {
            let Ok(frame) = encode_ipc_frame(DISCORD_OP_FRAME, payload) else {
                return;
            };
            if inner.pipe.is_none() {
                inner.pipe = open_and_handshake_discord_pipe(&self.client_id);
            }
            if let Some(pipe) = inner.pipe.as_mut() {
                let sent = pipe.write_all(&frame).is_ok()
                    && pipe.flush().is_ok()
                    && read_ipc_response(pipe).is_ok();
                if !sent {
                    // Discord may have restarted; drop handle and retry once silently
                    inner.pipe = open_and_handshake_discord_pipe(&self.client_id);
                    if let Some(p2) = inner.pipe.as_mut() {
                        let ok2 = p2.write_all(&frame).is_ok()
                            && p2.flush().is_ok()
                            && read_ipc_response(p2).is_ok();
                        if !ok2 {
                            inner.pipe = None;
                        }
                    }
                }
            }
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = (inner, payload);
        }
    }

    fn close_pipe_locked(inner: &mut DiscordRpcInner) {
        #[cfg(any(windows, unix))]
        {
            if let Some(mut pipe) = inner.pipe.take() {
                let close_payload = serde_json::json!({});
                if let Ok(frame) = encode_ipc_frame(DISCORD_OP_CLOSE, &close_payload) {
                    let _ = pipe.write_all(&frame);
                    let _ = pipe.flush();
                }
            }
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = inner;
        }
    }

    pub fn set_playing(
        &self,
        instance_id: String,
        instance_name: String,
        mc_version: String,
        loader: String,
        server: Option<String>,
        share_server: bool,
        enabled: bool,
    ) {
        let now = Utc::now().timestamp();
        let session = PresenceSession {
            instance_id,
            instance_name,
            mc_version,
            loader,
            server,
            started_at_unix: now,
        };
        let mut inner = match self.inner.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        inner.session = Some(session.clone());
        inner.enabled = enabled;
        inner.share_server = share_server;
        if !enabled {
            Self::close_pipe_locked(&mut inner);
            return;
        }
        let nonce = Uuid::new_v4().to_string();
        let payload = build_set_activity_payload(
            std::process::id(),
            &session.instance_name,
            &session.mc_version,
            &session.loader,
            session.server.as_deref(),
            share_server,
            session.started_at_unix,
            &nonce,
        );
        self.send_frame_locked(&mut inner, &payload);
    }

    pub fn update_server(
        &self,
        instance_id: &str,
        server: Option<String>,
        share_server: bool,
        enabled: bool,
    ) {
        let mut inner = match self.inner.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        let Some(sess) = inner.session.as_mut() else {
            return;
        };
        if sess.instance_id != instance_id {
            return;
        }
        sess.server = server;
        let snapshot = sess.clone();
        inner.enabled = enabled;
        inner.share_server = share_server;
        if !enabled {
            return;
        }
        let nonce = Uuid::new_v4().to_string();
        let payload = build_set_activity_payload(
            std::process::id(),
            &snapshot.instance_name,
            &snapshot.mc_version,
            &snapshot.loader,
            snapshot.server.as_deref(),
            share_server,
            snapshot.started_at_unix,
            &nonce,
        );
        self.send_frame_locked(&mut inner, &payload);
    }

    pub fn clear_for_instance(&self, instance_id: &str) {
        let mut inner = match self.inner.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        let matches = inner
            .session
            .as_ref()
            .is_some_and(|s| s.instance_id == instance_id);
        if !matches {
            return;
        }
        inner.session = None;
        let nonce = Uuid::new_v4().to_string();
        if inner.enabled {
            let payload =
                build_idle_activity_payload(std::process::id(), inner.launcher_started_at, &nonce);
            self.send_frame_locked(&mut inner, &payload);
        } else {
            let payload = build_clear_activity_payload(std::process::id(), &nonce);
            self.send_frame_locked(&mut inner, &payload);
            Self::close_pipe_locked(&mut inner);
        }
    }

    pub fn clear(&self) {
        let mut inner = match self.inner.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        inner.session = None;
        let nonce = Uuid::new_v4().to_string();
        let payload = build_clear_activity_payload(std::process::id(), &nonce);
        self.send_frame_locked(&mut inner, &payload);
        Self::close_pipe_locked(&mut inner);
    }

    pub fn sync_presence(&self, discord_rpc_enabled: bool, privacy_share_server: bool) {
        self.apply_settings(discord_rpc_enabled, privacy_share_server);
    }

    pub fn apply_settings(&self, discord_rpc_enabled: bool, privacy_share_server: bool) {
        let mut inner = match self.inner.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        inner.enabled = discord_rpc_enabled;
        inner.share_server = privacy_share_server;
        if !discord_rpc_enabled {
            let nonce = Uuid::new_v4().to_string();
            let payload = build_clear_activity_payload(std::process::id(), &nonce);
            self.send_frame_locked(&mut inner, &payload);
            Self::close_pipe_locked(&mut inner);
            return;
        }
        let nonce = Uuid::new_v4().to_string();
        let payload = if let Some(snapshot) = inner.session.clone() {
            build_set_activity_payload(
                std::process::id(),
                &snapshot.instance_name,
                &snapshot.mc_version,
                &snapshot.loader,
                snapshot.server.as_deref(),
                privacy_share_server,
                snapshot.started_at_unix,
                &nonce,
            )
        } else {
            build_idle_activity_payload(std::process::id(), inner.launcher_started_at, &nonce)
        };
        self.send_frame_locked(&mut inner, &payload);
    }
}

pub fn is_microsoft_account(acc: &AccountRecord) -> bool {
    acc.public.kind.eq_ignore_ascii_case("msa")
        || acc.public.kind.eq_ignore_ascii_case("microsoft")
}

pub fn mojang_avatar_url(uuid: &str) -> String {
    let clean = uuid.replace('-', "");
    format!("https://mc-heads.net/avatar/{clean}/64")
}

fn resolve_account_for_friends(
    storage: &Storage,
    account_id: &str,
) -> AppResult<Option<AccountRecord>> {
    let trimmed = account_id.trim();
    if trimmed.is_empty() {
        storage.get_active_account_record()
    } else {
        storage.get_account_record(trimmed)
    }
}

pub fn list_friends(storage: &Storage, account_id: &str) -> AppResult<FriendsListResponse> {
    let Some(acc) = resolve_account_for_friends(storage, account_id)? else {
        return Ok(FriendsListResponse {
            account_type: "offline".into(),
            locked_reason: Some("no_account".into()),
            friends: vec![],
            requests: vec![],
            backend_mode: "local".into(),
            self_username: None,
            status_note: Some("Sign in or create an account to manage friends.".into()),
        });
    };

    let friends = storage.list_friends_raw(&acc.public.id)?;
    let has_cloud = social_api_base(storage).is_some();

    Ok(FriendsListResponse {
        account_type: if is_microsoft_account(&acc) {
            "microsoft".into()
        } else {
            "offline".into()
        },
        locked_reason: None,
        friends,
        requests: vec![],
        backend_mode: if has_cloud {
            "mongodb".into()
        } else {
            "local".into()
        },
        self_username: Some(acc.public.username),
        status_note: None,
    })
}

#[derive(Debug, Deserialize)]
struct MojangProfileLookup {
    id: String,
    name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SocialFriendItem {
    username: String,
    #[serde(default)]
    uuid: String,
    #[serde(default)]
    online: bool,
    #[serde(default)]
    playing_instance: Option<String>,
    #[serde(default)]
    playing_mc_version: Option<String>,
    #[serde(default)]
    playing_server: Option<String>,
    #[serde(default)]
    last_seen: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SocialRequestItem {
    id: String,
    from_username: String,
    to_username: String,
    #[serde(default)]
    created_at: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SocialFriendsPayload {
    ok: bool,
    #[serde(default)]
    friends: Vec<SocialFriendItem>,
    #[serde(default)]
    incoming: Vec<SocialRequestItem>,
    #[serde(default)]
    outgoing: Vec<SocialRequestItem>,
}

#[derive(Debug, Deserialize)]
struct SocialStatusPayload {
    ok: bool,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

pub const DEFAULT_SOCIAL_API_URL: &str = "https://conquest-social.mrkim0912051624.workers.dev";

pub fn social_endpoint(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim().trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

fn social_api_base(storage: &Storage) -> Option<String> {
    let raw = storage
        .get_settings()
        .ok()
        .map(|s| s.social_api_url)
        .unwrap_or_default();
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.eq_ignore_ascii_case("local") || trimmed.eq_ignore_ascii_case("offline") {
        return None;
    }
    if trimmed.is_empty() {
        return Some(DEFAULT_SOCIAL_API_URL.to_string());
    }
    if trimmed.starts_with("https://")
        || trimmed.starts_with("http://127.0.0.1")
        || trimmed.starts_with("http://localhost")
    {
        return Some(trimmed.to_string());
    }
    Some(DEFAULT_SOCIAL_API_URL.to_string())
}

fn offline_friend_uuid(username: &str) -> String {
    use md5::{Digest, Md5};
    let digest = Md5::digest(format!("OfflinePlayer:{}", username.trim()).as_bytes());
    hex::encode(digest)
}

pub async fn upsert_presence(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
    online: bool,
    playing_instance: Option<&str>,
    server_address: Option<&str>,
    status_text: Option<&str>,
) -> AppResult<bool> {
    let Some(base_url) = social_api_base(storage) else {
        return Ok(false);
    };
    let Some(acc) = resolve_account_for_friends(storage, account_id)? else {
        return Ok(false);
    };
    let payload = serde_json::json!({
        "username": acc.public.username,
        "uuid": acc.public.uuid.replace('-', ""),
        "online": online,
        "instanceName": playing_instance,
        "mcVersion": status_text,
        "serverAddress": server_address,
    });
    let resp = client
        .post(social_endpoint(&base_url, "/v1/presence"))
        .json(&payload)
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await;
    Ok(resp.is_ok_and(|r| r.status().is_success()))
}

pub async fn list_friends_full(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
) -> AppResult<FriendsListResponse> {
    let mut base = list_friends(storage, account_id)?;
    if base.locked_reason.is_some() {
        return Ok(base);
    }
    let Some(acc) = resolve_account_for_friends(storage, account_id)? else {
        return Ok(base);
    };
    let Some(base_url) = social_api_base(storage) else {
        base.backend_mode = "local".into();
        base.status_note = Some("Local friends mode is active.".into());
        return Ok(base);
    };

    let url = format!(
        "{}?username={}",
        social_endpoint(&base_url, "/v1/friends"),
        urlencoding::encode(&acc.public.username)
    );
    let resp = client
        .get(&url)
        .timeout(std::time::Duration::from_secs(7))
        .send()
        .await;

    let Ok(r) = resp else {
        base.backend_mode = "local".into();
        base.status_note = Some("Cloud friends service is unreachable right now. Showing local friends.".into());
        return Ok(base);
    };
    if !r.status().is_success() {
        base.backend_mode = "local".into();
        base.status_note = Some("Cloud friends service returned an error. Showing local friends.".into());
        return Ok(base);
    }
    let Ok(payload) = r.json::<SocialFriendsPayload>().await else {
        base.backend_mode = "local".into();
        base.status_note = Some("Could not parse cloud friends response. Showing local friends.".into());
        return Ok(base);
    };
    if !payload.ok {
        base.backend_mode = "local".into();
        base.status_note = Some("Cloud friends service unavailable. Showing local friends.".into());
        return Ok(base);
    }

    let mut cloud_friends: Vec<FriendEntry> = payload
        .friends
        .into_iter()
        .map(|row| {
            let clean_uuid = if row.uuid.trim().is_empty() {
                offline_friend_uuid(&row.username)
            } else {
                row.uuid.replace('-', "")
            };
            FriendEntry {
                id: format!("mongo_{}", row.username.to_ascii_lowercase()),
                owner_account_id: acc.public.id.clone(),
                avatar_url: mojang_avatar_url(&clean_uuid),
                username: row.username,
                uuid: clean_uuid,
                note: String::new(),
                last_server: row.playing_server,
                source: "mongodb".into(),
                added_at: row.created_at.unwrap_or_else(|| Utc::now().to_rfc3339()),
                online: row.online,
                playing_instance: row.playing_instance,
                status_text: row.playing_mc_version,
                updated_at: row.last_seen,
            }
        })
        .collect();

    let mut requests = Vec::new();
    for req in payload.incoming {
        let from_uuid = offline_friend_uuid(&req.from_username);
        requests.push(crate::models::FriendRequestEntry {
            id: req.id,
            avatar_url: mojang_avatar_url(&from_uuid),
            from_uuid,
            from_username: req.from_username,
            to_username: req.to_username,
            direction: "incoming".into(),
            created_at: req.created_at.unwrap_or_else(|| Utc::now().to_rfc3339()),
        });
    }
    for req in payload.outgoing {
        let to_uuid = offline_friend_uuid(&req.to_username);
        requests.push(crate::models::FriendRequestEntry {
            id: req.id,
            avatar_url: mojang_avatar_url(&to_uuid),
            from_uuid: acc.public.uuid.replace('-', ""),
            from_username: req.from_username,
            to_username: req.to_username,
            direction: "outgoing".into(),
            created_at: req.created_at.unwrap_or_else(|| Utc::now().to_rfc3339()),
        });
    }

    let cloud_names: std::collections::HashSet<String> = cloud_friends
        .iter()
        .map(|f| f.username.to_ascii_lowercase())
        .collect();
    for local in base.friends {
        if !cloud_names.contains(&local.username.to_ascii_lowercase()) {
            cloud_friends.push(local);
        }
    }
    cloud_friends.sort_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then_with(|| a.username.to_ascii_lowercase().cmp(&b.username.to_ascii_lowercase()))
    });

    base.friends = cloud_friends;
    base.requests = requests;
    base.backend_mode = "mongodb".into();
    base.status_note = None;
    Ok(base)
}

pub async fn add_friend(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
    username: &str,
    note: Option<&str>,
) -> AppResult<FriendEntry> {
    let acc = resolve_account_for_friends(storage, account_id)?.ok_or_else(|| {
        LauncherError::Validation("Select an active account before adding friends".into())
    })?;

    let trimmed = username.trim();
    if trimmed.len() < 3
        || trimmed.len() > 16
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(LauncherError::Validation(
            "Minecraft username must be 3 to 16 letters, digits, or underscores".into(),
        ));
    }
    if trimmed.eq_ignore_ascii_case(&acc.public.username) {
        return Err(LauncherError::Validation(
            "You cannot add yourself as a friend".into(),
        ));
    }

    let lookup_url = format!(
        "https://api.mojang.com/users/profiles/minecraft/{}",
        urlencoding::encode(trimmed)
    );
    let (resolved_name, clean_uuid) = match client
        .get(&lookup_url)
        .timeout(std::time::Duration::from_secs(4))
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => match resp.json::<MojangProfileLookup>().await {
            Ok(mp) => (mp.name, mp.id.replace('-', "")),
            Err(_) => (trimmed.to_string(), offline_friend_uuid(trimmed)),
        },
        _ => (trimmed.to_string(), offline_friend_uuid(trimmed)),
    };

    if let Some(base_url) = social_api_base(storage) {
        let payload = serde_json::json!({
            "fromUsername": acc.public.username,
            "toUsername": resolved_name,
        });
        let resp = client
            .post(social_endpoint(&base_url, "/v1/friends/request"))
            .json(&payload)
            .timeout(std::time::Duration::from_secs(7))
            .send()
            .await?;
        let parsed: SocialStatusPayload = resp.json().await.unwrap_or(SocialStatusPayload {
            ok: false,
            status: None,
            error: Some("Invalid cloud friends response".into()),
        });
        if !parsed.ok {
            return Err(LauncherError::Other(
                parsed
                    .error
                    .unwrap_or_else(|| "Cloud friends service rejected the request".into()),
            ));
        }
        let status_label = match parsed.status.as_deref() {
            Some("accepted") => "Accepted",
            Some("already_friends") => "Already friends",
            _ => "Request sent",
        };
        return Ok(FriendEntry {
            id: format!("mongo_{}", resolved_name.to_ascii_lowercase()),
            owner_account_id: acc.public.id.clone(),
            username: resolved_name,
            avatar_url: mojang_avatar_url(&clean_uuid),
            uuid: clean_uuid,
            note: note.unwrap_or("").trim().to_string(),
            last_server: None,
            source: "mongodb".into(),
            added_at: Utc::now().to_rfc3339(),
            online: false,
            playing_instance: None,
            status_text: Some(status_label.into()),
            updated_at: None,
        });
    }

    let entry = FriendEntry {
        id: new_random_id("fr"),
        owner_account_id: acc.public.id.clone(),
        username: resolved_name,
        avatar_url: mojang_avatar_url(&clean_uuid),
        uuid: clean_uuid,
        note: note.unwrap_or("").trim().to_string(),
        last_server: None,
        source: "manual".into(),
        added_at: Utc::now().to_rfc3339(),
        online: false,
        playing_instance: None,
        status_text: None,
        updated_at: None,
    };
    storage.upsert_friend(&entry)
}

pub async fn respond_friend_request(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
    request_id: &str,
    accept: bool,
) -> AppResult<()> {
    let acc = resolve_account_for_friends(storage, account_id)?.ok_or_else(|| {
        LauncherError::Validation("Select an active account first".into())
    })?;
    let base_url = social_api_base(storage).ok_or_else(|| {
        LauncherError::Validation("Cloud friends service is disabled".into())
    })?;

    let payload = serde_json::json!({
        "username": acc.public.username,
        "requestId": request_id.trim(),
        "accept": accept,
    });
    let resp = client
        .post(social_endpoint(&base_url, "/v1/friends/respond"))
        .json(&payload)
        .timeout(std::time::Duration::from_secs(7))
        .send()
        .await?;
    let parsed: SocialStatusPayload = resp.json().await.unwrap_or(SocialStatusPayload {
        ok: false,
        status: None,
        error: Some("Invalid cloud friends response".into()),
    });
    if !parsed.ok {
        return Err(LauncherError::Other(
            parsed
                .error
                .unwrap_or_else(|| "Could not update friend request".into()),
        ));
    }
    Ok(())
}

pub async fn remove_friend_full(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
    friend_id: &str,
) -> AppResult<()> {
    let acc = resolve_account_for_friends(storage, account_id)?.ok_or_else(|| {
        LauncherError::Validation("Select an active account first".into())
    })?;
    let trimmed = friend_id.trim();
    if let Some(target_username) = trimmed.strip_prefix("mongo_") {
        if let Some(base_url) = social_api_base(storage) {
            let _ = client
                .post(social_endpoint(&base_url, "/v1/friends/remove"))
                .json(&serde_json::json!({
                    "username": acc.public.username,
                    "targetUsername": target_username,
                }))
                .timeout(std::time::Duration::from_secs(7))
                .send()
                .await;
        }
    }
    let _ = storage.delete_friend(&acc.public.id, trimmed);
    Ok(())
}

pub fn remove_friend(storage: &Storage, account_id: &str, friend_id: &str) -> AppResult<()> {
    let acc = resolve_account_for_friends(storage, account_id)?.ok_or_else(|| {
        LauncherError::Validation("Select an active account first".into())
    })?;
    storage.delete_friend(&acc.public.id, friend_id.trim())?;
    Ok(())
}

#[derive(Debug, Deserialize)]
struct PeopleHubResp {
    #[serde(default)]
    people: Vec<PeopleHubPerson>,
}

#[derive(Debug, Deserialize)]
struct PeopleHubPerson {
    #[serde(default)]
    gamertag: String,
    #[serde(rename = "modernGamertag", default)]
    modern_gamertag: String,
}

pub async fn sync_xbox_friends(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
) -> AppResult<FriendsListResponse> {
    let Some(acc) = resolve_account_for_friends(storage, account_id)? else {
        return list_friends_full(client, storage, account_id).await;
    };
    if !is_microsoft_account(&acc) {
        let mut resp = list_friends_full(client, storage, account_id).await?;
        resp.status_note = Some(
            "Xbox Live sync applies to Microsoft accounts; showing your Conquest friends list."
                .into(),
        );
        return Ok(resp);
    }

    let settings = storage.get_settings()?;
    let xsts_res = acquire_xbox_live_xsts_for_relying_party(
        client,
        &settings.msa_client_id,
        &acc,
        "http://xboxlive.com",
    )
    .await;

    let status_note = match xsts_res {
        Ok((uhs, token)) => {
            let resp = client
                .get("https://peoplehub.xboxlive.com/users/me/people/social/decoration/detail")
                .header("Authorization", format!("XBL3.0 x={uhs};{token}"))
                .header("x-xbl-contract-version", "5")
                .header("Accept-Language", "en-US")
                .send()
                .await;
            match resp {
                Ok(r) if r.status().is_success() => {
                    let parsed: PeopleHubResp = r.json().await.unwrap_or(PeopleHubResp {
                        people: vec![],
                    });
                    let mut synced = 0usize;
                    for person in parsed.people.into_iter().take(25) {
                        let gt = if !person.modern_gamertag.trim().is_empty() {
                            person.modern_gamertag.trim().to_string()
                        } else {
                            person.gamertag.trim().to_string()
                        };
                        if gt.len() < 3
                            || gt.len() > 16
                            || !gt.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                        {
                            continue;
                        }
                        let url = format!(
                            "https://api.mojang.com/users/profiles/minecraft/{}",
                            urlencoding::encode(&gt)
                        );
                        if let Ok(mr) = client.get(&url).send().await {
                            if mr.status().is_success() {
                                if let Ok(mp) = mr.json::<MojangProfileLookup>().await {
                                    let clean_uuid = mp.id.replace('-', "");
                                    let entry = FriendEntry {
                                        id: new_random_id("fr"),
                                        owner_account_id: acc.public.id.clone(),
                                        username: mp.name,
                                        avatar_url: mojang_avatar_url(&clean_uuid),
                                        uuid: clean_uuid,
                                        note: "Xbox Live".into(),
                                        last_server: None,
                                        source: "xbox".into(),
                                        added_at: Utc::now().to_rfc3339(),
                                        online: false,
                                        playing_instance: None,
                                        status_text: None,
                                        updated_at: None,
                                    };
                                    if storage.upsert_friend(&entry).is_ok() {
                                        synced += 1;
                                    }
                                }
                            }
                        }
                    }
                    Some(format!("Synced {synced} Xbox Live friends"))
                }
                _ => Some(
                    "Xbox Live PeopleHub access is not granted for this sign-in token; showing saved friends."
                        .into(),
                ),
            }
        }
        Err(_) => Some(
            "Xbox Live session scope unavailable for PeopleHub sync; showing saved friends.".into(),
        ),
    };

    let mut full = list_friends_full(client, storage, account_id).await?;
    full.status_note = status_note;
    Ok(full)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::create_offline_account_record;
    use crate::models::AccountPublic;

    #[test]
    fn encodes_and_decodes_discord_ipc_frames_and_respects_server_privacy() {
        let payload_with_server = build_set_activity_payload(
            4242,
            "Conquest SMP",
            "1.21.4",
            "fabric",
            Some("play.conquestmc.top"),
            true,
            1_700_000_000,
            "nonce-1",
        );
        let state_str = payload_with_server["args"]["activity"]["state"]
            .as_str()
            .unwrap();
        assert!(state_str.contains("play.conquestmc.top"));
        assert!(state_str.contains("Minecraft 1.21.4 (Fabric)"));

        let payload_private = build_set_activity_payload(
            4242,
            "Conquest SMP",
            "1.21.4",
            "fabric",
            Some("play.conquestmc.top"),
            false,
            1_700_000_000,
            "nonce-2",
        );
        let state_priv = payload_private["args"]["activity"]["state"]
            .as_str()
            .unwrap();
        assert!(!state_priv.contains("play.conquestmc.top"));
        assert_eq!(state_priv, "Minecraft 1.21.4 (Fabric)");

        let wire = encode_ipc_frame(DISCORD_OP_FRAME, &payload_private).unwrap();
        let (op, decoded) = decode_ipc_frame(&wire).unwrap();
        assert_eq!(op, DISCORD_OP_FRAME);
        assert_eq!(decoded["nonce"], "nonce-2");
        assert_eq!(
            decoded["args"]["activity"]["assets"]["large_image"],
            "overworld"
        );
    }

    #[test]
    fn builds_idle_launcher_presence_and_rejects_ipc_error_frames() {
        let idle = build_idle_activity_payload(101, 1_700_000_000, "nonce-idle");
        assert_eq!(idle["args"]["activity"]["details"], "In Conquest Launcher");
        assert_eq!(
            idle["args"]["activity"]["assets"]["large_image"],
            "overworld"
        );

        assert!(validate_ipc_response_frame(
            DISCORD_OP_FRAME,
            br#"{"cmd":"DISPATCH","evt":"READY","data":{}}"#,
        )
        .is_ok());
        assert!(validate_ipc_response_frame(DISCORD_OP_CLOSE, b"").is_err());
        assert!(validate_ipc_response_frame(
            DISCORD_OP_FRAME,
            br#"{"evt":"ERROR","data":{"code":4000,"message":"Invalid Client ID"}}"#,
        )
        .is_err());
    }

    #[test]
    fn supports_friends_for_both_offline_and_microsoft_accounts() {
        let tmp = std::env::temp_dir().join(format!("conq_friends_test_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();

        let offline = create_offline_account_record("OfflineSteve", true).unwrap();
        db.upsert_account(&offline).unwrap();

        let unlocked = list_friends(&db, &offline.public.id).unwrap();
        assert_eq!(unlocked.account_type, "offline");
        assert_eq!(unlocked.locked_reason, None);
        assert!(unlocked.friends.is_empty());

        let msa = AccountRecord {
            public: AccountPublic {
                id: "msa_12345".into(),
                kind: "msa".into(),
                auth_flow: "live_webview".into(),
                username: "RealPlayer".into(),
                uuid: "12345678123456781234567812345678".into(),
                active: true,
                expires_at: Some(9_999_999_999),
                created_at: Utc::now().to_rfc3339(),
                skin_url: None,
                skin_variant: "classic".into(),
                cape_id: None,
                local_skin_id: None,
            },
            access_token: Some("tok".into()),
            refresh_token: None,
        };
        db.upsert_account(&msa).unwrap();

        let friend = FriendEntry {
            id: "fr_001".into(),
            owner_account_id: msa.public.id.clone(),
            username: "Notch".into(),
            uuid: "069a79f444e94726a5befca90e38aaf5".into(),
            avatar_url: mojang_avatar_url("069a79f444e94726a5befca90e38aaf5"),
            note: "Teammate".into(),
            last_server: Some("play.conquestmc.top".into()),
            source: "manual".into(),
            added_at: Utc::now().to_rfc3339(),
            online: false,
            playing_instance: None,
            status_text: None,
            updated_at: None,
        };
        db.upsert_friend(&friend).unwrap();

        let resp = list_friends(&db, &msa.public.id).unwrap();
        assert_eq!(resp.account_type, "microsoft");
        assert_eq!(resp.locked_reason, None);
        assert_eq!(resp.friends.len(), 1);
        assert_eq!(resp.friends[0].username, "Notch");
        assert!(resp.friends[0]
            .avatar_url
            .contains("069a79f444e94726a5befca90e38aaf5"));

        remove_friend(&db, &msa.public.id, "fr_001").unwrap();
        assert!(list_friends(&db, &msa.public.id).unwrap().friends.is_empty());

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn builds_social_api_endpoints_cleanly() {
        assert!(DEFAULT_SOCIAL_API_URL.starts_with("https://"));
        assert!(!DEFAULT_SOCIAL_API_URL.ends_with('/'));
        assert_eq!(
            social_endpoint(DEFAULT_SOCIAL_API_URL, "/v1/friends"),
            format!("{DEFAULT_SOCIAL_API_URL}/v1/friends")
        );
        assert_eq!(
            social_endpoint("https://example.workers.dev/", "/v1/presence"),
            "https://example.workers.dev/v1/presence"
        );
    }

    #[tokio::test]
    async fn falls_back_to_local_when_social_api_unreachable() {
        let tmp = std::env::temp_dir().join(format!("conq_social_fb_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.social_api_url = "http://127.0.0.1:1".into();
        db.save_settings(&settings).unwrap();

        let offline = create_offline_account_record("LocalHero", true).unwrap();
        db.upsert_account(&offline).unwrap();

        let client = crate::downloader::build_http_client().unwrap();
        let resp = list_friends_full(&client, &db, &offline.public.id).await.unwrap();
        assert_eq!(resp.backend_mode, "local");
        assert!(resp.status_note.is_some());

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn enumerates_discord_unix_socket_candidates() {
        let dirs = vec![std::path::PathBuf::from("/run/user/1000")];
        let cands = discord_unix_socket_candidates(&dirs);
        assert!(cands.iter().any(|p| p == std::path::Path::new("/run/user/1000/discord-ipc-0")));
        assert!(cands
            .iter()
            .any(|p| p == std::path::Path::new("/run/user/1000/snap.discord/discord-ipc-0")));
        assert!(cands
            .iter()
            .any(|p| p == std::path::Path::new("/run/user/1000/app/com.discordapp.Discord/discord-ipc-0")));
    }
}
