use std::path::Path;

use base64::Engine;
use chrono::Utc;
use futures_util::future::join_all;
use reqwest::multipart;
use serde::Deserialize;
use sha1::{Digest, Sha1};

use crate::auth::{fetch_mc_profile, new_random_id, refresh_msa_account};
use crate::error::{AppResult, LauncherError};
use crate::models::{AccountPublic, AccountSkinProfile, CapeEntry, SkinEntry};
use crate::storage::Storage;

pub fn is_valid_png_bytes(bytes: &[u8]) -> bool {
    const PNG_MAGIC: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    bytes.len() >= 24 && bytes[..8] == PNG_MAGIC && &bytes[12..16] == b"IHDR"
}

pub fn validate_skin_png(bytes: &[u8]) -> AppResult<(u32, u32)> {
    const PNG_MAGIC: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    if bytes.len() < 24 || bytes[..8] != PNG_MAGIC {
        return Err(LauncherError::Validation(
            "Invalid skin file: expected PNG image".into(),
        ));
    }
    if &bytes[12..16] != b"IHDR" {
        return Err(LauncherError::Validation("Corrupted PNG header".into()));
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    match (width, height) {
        (64, 64) | (64, 32) | (128, 128) => Ok((width, height)),
        _ => Err(LauncherError::Validation(format!(
            "Unsupported Minecraft skin dimensions {width}x{height} (expected 64x64 or 64x32)"
        ))),
    }
}

pub fn encode_png_data_url(bytes: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:image/png;base64,{b64}")
}

pub fn read_file_as_png_data_url(path: &Path) -> AppResult<String> {
    let bytes = std::fs::read(path)?;
    Ok(encode_png_data_url(&bytes))
}

fn find_skin_by_sha1(
    storage: &Storage,
    target_hash: &[u8],
    required_variant: Option<&str>,
) -> Option<SkinEntry> {
    let existing = storage.list_skins().ok()?;
    for sk in existing {
        if let Some(req_var) = required_variant {
            if sk.variant != req_var {
                continue;
            }
        }
        if let Ok(existing_bytes) = std::fs::read(&sk.file_path) {
            if Sha1::digest(&existing_bytes).as_slice() == target_hash {
                return Some(sk);
            }
        }
    }
    None
}

fn save_skin_bytes_dedup(
    storage: &Storage,
    bytes: &[u8],
    name: &str,
    variant: &str,
    source_username: Option<String>,
    required_variant_match: Option<&str>,
) -> AppResult<(SkinEntry, bool)> {
    let _ = validate_skin_png(bytes)?;
    let clean_variant = if variant.eq_ignore_ascii_case("slim") {
        "slim".to_string()
    } else {
        "classic".to_string()
    };
    let display_name = {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            "Minecraft Skin".to_string()
        } else {
            trimmed.to_string()
        }
    };

    let target_hash = Sha1::digest(bytes);
    if let Some(existing) = find_skin_by_sha1(storage, target_hash.as_slice(), required_variant_match)
    {
        return Ok((existing, false));
    }

    let skin_id = new_random_id("skin");
    let dest_path = storage.skins_root().join(format!("{skin_id}.png"));
    std::fs::write(&dest_path, bytes)?;

    let entry = SkinEntry {
        id: skin_id,
        name: display_name,
        variant: clean_variant,
        file_path: dest_path.to_string_lossy().to_string(),
        source_username,
        created_at: Utc::now().to_rfc3339(),
    };
    storage.insert_skin(&entry)?;
    Ok((entry, true))
}

pub fn import_skin_from_path(
    storage: &Storage,
    src_path: &Path,
    name: Option<&str>,
    variant: &str,
) -> AppResult<SkinEntry> {
    let bytes = std::fs::read(src_path)?;
    let display_name = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| {
            src_path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(String::from)
        })
        .unwrap_or_else(|| "Custom Skin".to_string());

    let clean_variant = if variant.eq_ignore_ascii_case("slim") {
        "slim"
    } else {
        "classic"
    };
    let (entry, _) = save_skin_bytes_dedup(
        storage,
        &bytes,
        &display_name,
        clean_variant,
        None,
        Some(clean_variant),
    )?;
    Ok(entry)
}

pub fn import_skin_from_data_url(
    storage: &Storage,
    data_url: &str,
    name: &str,
    variant: &str,
) -> AppResult<SkinEntry> {
    let clean = data_url.trim();
    let b64 = clean
        .strip_prefix("data:image/png;base64,")
        .or_else(|| clean.split_once("base64,").map(|(_, rest)| rest))
        .unwrap_or(clean);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| LauncherError::Validation(format!("Invalid skin PNG data URL: {e}")))?;

    let clean_variant = if variant.eq_ignore_ascii_case("slim") {
        "slim"
    } else {
        "classic"
    };
    let (entry, _) = save_skin_bytes_dedup(
        storage,
        &bytes,
        name,
        clean_variant,
        None,
        Some(clean_variant),
    )?;
    Ok(entry)
}

#[derive(Debug, Deserialize)]
struct McLauncherSkinRecord {
    #[serde(default)]
    name: String,
    #[serde(default)]
    slim: bool,
    #[serde(rename = "skinImage", default)]
    skin_image: String,
    #[serde(rename = "textureId", default)]
    texture_id: String,
}

fn decode_png_data_url_bytes(data_url: &str) -> Option<Vec<u8>> {
    let clean = data_url.trim();
    if clean.is_empty() {
        return None;
    }
    let b64 = clean
        .strip_prefix("data:image/png;base64,")
        .or_else(|| clean.split_once("base64,").map(|(_, rest)| rest))
        .unwrap_or(clean);
    base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()
        .filter(|b| validate_skin_png(b).is_ok())
}

pub fn sync_minecraft_launcher_skins_from_path(
    storage: &Storage,
    json_path: &Path,
) -> AppResult<usize> {
    if !json_path.is_file() {
        return Ok(0);
    }
    let raw = std::fs::read_to_string(json_path)?;
    let root: serde_json::Value = serde_json::from_str(&raw)?;
    let target_val = root.get("customSkins").unwrap_or(&root);

    let mut records: Vec<McLauncherSkinRecord> = Vec::new();
    if let Some(map) = target_val.as_object() {
        for v in map.values() {
            if let Ok(rec) = serde_json::from_value::<McLauncherSkinRecord>(v.clone()) {
                records.push(rec);
            }
        }
    } else if let Some(arr) = target_val.as_array() {
        for v in arr {
            if let Ok(rec) = serde_json::from_value::<McLauncherSkinRecord>(v.clone()) {
                records.push(rec);
            }
        }
    }

    let mut imported_count = 0usize;
    for rec in records {
        let mut bytes_opt = decode_png_data_url_bytes(&rec.skin_image);
        if bytes_opt.is_none() && !rec.texture_id.trim().is_empty() {
            let tid = rec.texture_id.trim();
            for url in [
                format!("http://textures.minecraft.net/texture/{tid}"),
                format!("https://textures.minecraft.net/texture/{tid}"),
            ] {
                let hash = hex::encode(Sha1::digest(url.as_bytes()));
                let cached = storage.skins_meta_root().join(format!("{hash}.png"));
                if cached.is_file() {
                    if let Ok(b) = std::fs::read(&cached) {
                        if validate_skin_png(&b).is_ok() {
                            bytes_opt = Some(b);
                            break;
                        }
                    }
                }
            }
        }
        let Some(bytes) = bytes_opt else {
            continue;
        };
        let variant = if rec.slim { "slim" } else { "classic" };
        let display_name = if rec.name.trim().is_empty() {
            "Minecraft Skin"
        } else {
            rec.name.trim()
        };
        if let Ok((_entry, inserted)) = save_skin_bytes_dedup(
            storage,
            &bytes,
            display_name,
            variant,
            Some("Minecraft Launcher".to_string()),
            None,
        ) {
            if inserted {
                imported_count += 1;
            }
        }
    }
    Ok(imported_count)
}

pub fn sync_minecraft_launcher_skins(storage: &Storage) -> AppResult<usize> {
    let Some(path) = dirs::data_dir().map(|d| d.join(".minecraft").join("launcher_custom_skins.json"))
    else {
        return Ok(0);
    };
    sync_minecraft_launcher_skins_from_path(storage, &path)
}

/// Fast mtime+size gated auto-sync of the official Minecraft Launcher's custom skins file.
/// Runs in sub-millisecond time when unchanged and immediately imports new skins when modified.
pub fn auto_sync_minecraft_launcher_skins_if_changed(storage: &Storage) -> AppResult<usize> {
    let Some(path) = dirs::data_dir().map(|d| d.join(".minecraft").join("launcher_custom_skins.json"))
    else {
        return Ok(0);
    };
    auto_sync_mc_launcher_skins_for_path(storage, &path)
}

pub fn auto_sync_mc_launcher_skins_for_path(
    storage: &Storage,
    json_path: &Path,
) -> AppResult<usize> {
    let Ok(meta) = std::fs::metadata(json_path) else {
        return Ok(0);
    };
    if !meta.is_file() {
        return Ok(0);
    }
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let sig = format!("{mtime_secs}:{}", meta.len());
    let marker = storage.meta_root().join("mc_launcher_skins_sync_sig.txt");
    if let Ok(prev) = std::fs::read_to_string(&marker) {
        if prev.trim() == sig {
            return Ok(0);
        }
    }
    let count = sync_minecraft_launcher_skins_from_path(storage, json_path)?;
    let _ = std::fs::write(&marker, sig);
    Ok(count)
}

pub fn auto_sync_mc_launcher_skins_once(storage: &Storage) -> AppResult<usize> {
    auto_sync_minecraft_launcher_skins_if_changed(storage)
}

fn archive_msa_skin_if_missing(storage: &Storage, username: &str, variant: &str, bytes: &[u8]) {
    if validate_skin_png(bytes).is_err() {
        return;
    }
    let backup_name = if username.trim().is_empty() {
        "Mojang Skin".to_string()
    } else {
        format!("{} (Mojang)", username.trim())
    };
    let _ = save_skin_bytes_dedup(
        storage,
        bytes,
        &backup_name,
        variant,
        Some(username.trim().to_string()),
        None,
    );
}

#[derive(Debug, Deserialize)]
struct MojangNameProfile {
    id: String,
    name: String,
}

#[derive(Debug, Deserialize)]
struct SessionProfile {
    #[serde(default)]
    properties: Vec<SessionProperty>,
}

#[derive(Debug, Deserialize)]
struct SessionProperty {
    name: String,
    value: String,
}

#[derive(Debug, Deserialize)]
struct DecodedTextures {
    textures: Option<DecodedTexturesInner>,
}

#[derive(Debug, Deserialize)]
struct DecodedTexturesInner {
    #[serde(rename = "SKIN")]
    skin: Option<DecodedSkinTexture>,
    #[serde(rename = "CAPE")]
    cape: Option<DecodedCapeTexture>,
}

#[derive(Debug, Deserialize)]
struct DecodedSkinTexture {
    url: String,
    metadata: Option<DecodedSkinMeta>,
}

#[derive(Debug, Deserialize)]
struct DecodedCapeTexture {
    url: String,
}

#[derive(Debug, Deserialize)]
struct DecodedSkinMeta {
    model: Option<String>,
}

pub fn parse_decoded_textures_json(
    bytes: &[u8],
) -> AppResult<(Option<(String, String)>, Option<String>)> {
    let parsed: DecodedTextures = serde_json::from_slice(bytes)?;
    let Some(tex) = parsed.textures else {
        return Ok((None, None));
    };
    let skin = tex.skin.map(|s| {
        let variant = s
            .metadata
            .and_then(|m| m.model)
            .map(|m| if m.eq_ignore_ascii_case("slim") { "slim" } else { "classic" })
            .unwrap_or("classic")
            .to_string();
        (s.url, variant)
    });
    let cape = tex.cape.map(|c| c.url);
    Ok((skin, cape))
}

pub async fn fetch_mojang_textures_by_uuid(
    client: &reqwest::Client,
    uuid: &str,
) -> AppResult<(Option<(String, String)>, Option<String>)> {
    let clean = uuid.replace('-', "");
    let url = format!(
        "https://sessionserver.mojang.com/session/minecraft/profile/{}",
        urlencoding::encode(&clean)
    );
    let resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        return Ok((None, None));
    }
    let prof: SessionProfile = resp.json().await?;
    let Some(prop) = prof.properties.into_iter().find(|p| p.name == "textures") else {
        return Ok((None, None));
    };
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(prop.value.as_bytes())
        .map_err(|e| LauncherError::Other(format!("Invalid Mojang texture payload: {e}")))?;
    parse_decoded_textures_json(&decoded)
}

pub async fn fetch_mojang_skin_url_by_uuid(
    client: &reqwest::Client,
    uuid: &str,
) -> AppResult<Option<(String, String)>> {
    let (skin, _cape) = fetch_mojang_textures_by_uuid(client, uuid).await?;
    Ok(skin)
}

pub async fn lookup_and_import_skin_by_username(
    client: &reqwest::Client,
    storage: &Storage,
    username: &str,
) -> AppResult<SkinEntry> {
    let trimmed = username.trim();
    if trimmed.is_empty() {
        return Err(LauncherError::Validation("Username cannot be empty".into()));
    }
    let profile_url = format!(
        "https://api.mojang.com/users/profiles/minecraft/{}",
        urlencoding::encode(trimmed)
    );
    let resp = client.get(profile_url).send().await?;
    if !resp.status().is_success() {
        return Err(LauncherError::NotFound(format!(
            "No official Mojang account found for '{trimmed}'"
        )));
    }
    let mp: MojangNameProfile = resp.json().await?;
    let Some((skin_url, variant)) = fetch_mojang_skin_url_by_uuid(client, &mp.id).await? else {
        return Err(LauncherError::NotFound(format!(
            "Player '{}' uses default skin (no custom texture set)",
            mp.name
        )));
    };
    let bytes = client.get(&skin_url).send().await?.error_for_status()?.bytes().await?;
    let (entry, _) = save_skin_bytes_dedup(
        storage,
        &bytes,
        &mp.name,
        &variant,
        Some(mp.name.clone()),
        Some(&variant),
    )?;
    Ok(entry)
}

async fn cache_remote_texture_bytes(
    client: &reqwest::Client,
    storage: &Storage,
    texture_url: &str,
) -> AppResult<Vec<u8>> {
    let hash = hex::encode(Sha1::digest(texture_url.as_bytes()));
    let cached = storage.skins_meta_root().join(format!("{hash}.png"));
    if cached.is_file() {
        if let Ok(existing) = std::fs::read(&cached) {
            if is_valid_png_bytes(&existing) {
                return Ok(existing);
            }
        }
        let _ = std::fs::remove_file(&cached);
    }
    let fetch_url = if let Some(rest) = texture_url.strip_prefix("http://textures.minecraft.net/") {
        format!("https://textures.minecraft.net/{rest}")
    } else {
        texture_url.to_string()
    };
    let resp = match client.get(&fetch_url).send().await {
        Ok(r) if r.status().is_success() => r,
        _ if fetch_url != texture_url => client.get(texture_url).send().await?.error_for_status()?,
        Ok(r) => r.error_for_status()?,
        Err(e) => return Err(e.into()),
    };
    let bytes = resp.bytes().await?.to_vec();
    if !is_valid_png_bytes(&bytes) {
        return Err(LauncherError::Validation(format!(
            "Invalid PNG texture returned from {texture_url}"
        )));
    }
    std::fs::write(&cached, &bytes)?;
    Ok(bytes)
}

async fn cache_remote_skin_data_url(
    client: &reqwest::Client,
    storage: &Storage,
    skin_url: &str,
) -> AppResult<String> {
    let bytes = cache_remote_texture_bytes(client, storage, skin_url).await?;
    Ok(encode_png_data_url(&bytes))
}

fn cache_skin_bytes_for_url(storage: &Storage, skin_url: &str, bytes: &[u8]) {
    if !is_valid_png_bytes(bytes) {
        return;
    }
    let hash = hex::encode(Sha1::digest(skin_url.as_bytes()));
    let cached = storage.skins_meta_root().join(format!("{hash}.png"));
    let _ = std::fs::write(&cached, bytes);
}

pub async fn get_account_skin_data_url(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
) -> AppResult<Option<String>> {
    let Some(acc) = storage.get_account_record(account_id)? else {
        return Ok(None);
    };

    // 1. Explicit local library skin assigned
    if let Some(lid) = &acc.public.local_skin_id {
        if let Some(sk) = storage.get_skin(lid)? {
            let p = Path::new(&sk.file_path);
            if p.is_file() {
                return Ok(Some(read_file_as_png_data_url(p)?));
            }
        }
    }

    // 2. Saved official skin URL
    if let Some(url) = acc.public.skin_url.as_deref().filter(|u| !u.is_empty()) {
        if let Ok(data) = cache_remote_skin_data_url(client, storage, url).await {
            return Ok(Some(data));
        }
    }

    // 3. Look up by UUID (Microsoft accounts)
    if acc.public.kind == "msa" {
        if let Ok(Some((url, variant))) = fetch_mojang_skin_url_by_uuid(client, &acc.public.uuid).await {
            let _ = storage.update_account_skin_meta(
                &acc.public.id,
                Some(&url),
                &variant,
                acc.public.cape_id.as_deref(),
                acc.public.local_skin_id.as_deref(),
            );
            if let Ok(data) = cache_remote_skin_data_url(client, storage, &url).await {
                return Ok(Some(data));
            }
        }
    } else {
        // Offline account fallback: look up public Mojang skin by username once cleanly
        let lookup_url = format!(
            "https://api.mojang.com/users/profiles/minecraft/{}",
            urlencoding::encode(&acc.public.username)
        );
        if let Ok(resp) = client.get(lookup_url).send().await {
            if resp.status().is_success() {
                if let Ok(mp) = resp.json::<MojangNameProfile>().await {
                    if let Ok(Some((url, variant))) = fetch_mojang_skin_url_by_uuid(client, &mp.id).await {
                        let _ = storage.update_account_skin_meta(
                            &acc.public.id,
                            Some(&url),
                            &variant,
                            None,
                            acc.public.local_skin_id.as_deref(),
                        );
                        if let Ok(data) = cache_remote_skin_data_url(client, storage, &url).await {
                            return Ok(Some(data));
                        }
                    }
                }
            }
        }
    }

    Ok(None)
}

async fn ensure_fresh_msa_token(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
) -> AppResult<crate::models::AccountRecord> {
    let mut acc = storage
        .get_account_record(account_id)?
        .ok_or_else(|| LauncherError::NotFound("Account not found".into()))?;
    if acc.public.kind != "msa" {
        return Err(LauncherError::Validation("Not a Microsoft account".into()));
    }
    let now = Utc::now().timestamp();
    let needs_refresh = acc
        .public
        .expires_at
        .map(|exp| exp - now < 180)
        .unwrap_or(true);
    if needs_refresh {
        let settings = storage.get_settings()?;
        let refreshed = refresh_msa_account(client, &settings.msa_client_id, &acc).await?;
        storage.upsert_account(&refreshed)?;
        acc = refreshed;
    }
    Ok(acc)
}

async fn build_msa_skin_profile_from_resp(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
    fallback_skin_url: Option<&str>,
    fallback_variant: &str,
    profile: crate::auth::McProfileResp,
    warning: Option<String>,
) -> AppResult<AccountSkinProfile> {
    let active_skin = profile
        .skins
        .iter()
        .find(|s| s.state.eq_ignore_ascii_case("ACTIVE"))
        .or_else(|| profile.skins.first());
    let skin_url = active_skin
        .map(|s| s.url.clone())
        .or_else(|| fallback_skin_url.map(String::from));
    let variant = active_skin
        .and_then(|s| s.variant.as_deref())
        .map(|v| if v.eq_ignore_ascii_case("SLIM") { "slim" } else { "classic" })
        .unwrap_or(fallback_variant)
        .to_string();
    let active_cape_id = profile
        .capes
        .iter()
        .find(|c| c.state.eq_ignore_ascii_case("ACTIVE"))
        .map(|c| c.id.clone());

    storage.update_account_skin_meta(
        account_id,
        skin_url.as_deref(),
        &variant,
        active_cape_id.as_deref(),
        None,
    )?;

    let skin_fut = async {
        if let Some(u) = &skin_url {
            cache_remote_texture_bytes(client, storage, u).await.ok()
        } else {
            None
        }
    };
    let capes_fut = join_all(profile.capes.into_iter().map(|c| async move {
        let data_url = cache_remote_skin_data_url(client, storage, &c.url).await.ok();
        CapeEntry {
            id: c.id,
            alias: c.alias,
            url: c.url,
            state: c.state,
            data_url,
        }
    }));

    let (skin_bytes_opt, capes) = tokio::join!(skin_fut, capes_fut);
    let skin_data_url = skin_bytes_opt.as_ref().map(|bytes| {
        archive_msa_skin_if_missing(storage, &profile.name, &variant, bytes);
        encode_png_data_url(bytes)
    });
    let active_cape_data_url = active_cape_id.as_ref().and_then(|aid| {
        capes
            .iter()
            .find(|c| &c.id == aid)
            .and_then(|c| c.data_url.clone())
    });

    Ok(AccountSkinProfile {
        account_id: account_id.to_string(),
        username: profile.name,
        kind: "msa".into(),
        variant,
        skin_data_url,
        capes,
        active_cape_id,
        active_cape_data_url,
        warning,
    })
}

pub async fn get_msa_skin_profile(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
) -> AppResult<AccountSkinProfile> {
    let acc = storage
        .get_account_record(account_id)?
        .ok_or_else(|| LauncherError::NotFound("Account not found".into()))?;

    if acc.public.kind != "msa" {
        let skin_data_url = get_account_skin_data_url(client, storage, account_id).await?;
        return Ok(AccountSkinProfile {
            account_id: acc.public.id,
            username: acc.public.username,
            kind: acc.public.kind,
            variant: acc.public.skin_variant,
            skin_data_url,
            capes: vec![],
            active_cape_id: None,
            active_cape_data_url: None,
            warning: None,
        });
    }

    let profile_res = match ensure_fresh_msa_token(client, storage, account_id).await {
        Ok(fresh) => {
            let token = fresh.access_token.as_deref().unwrap_or("");
            fetch_mc_profile(client, token).await
        }
        Err(e) => Err(e),
    };

    let profile = match profile_res {
        Ok(p) => p,
        Err(err) => {
            let err_msg = err.to_string();
            let (skin_opt, cape_url_opt) = fetch_mojang_textures_by_uuid(client, &acc.public.uuid)
                .await
                .unwrap_or((None, None));
            let variant = skin_opt
                .as_ref()
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| acc.public.skin_variant.clone());
            let skin_data_url = if let Some((ref url, _)) = skin_opt {
                let _ = storage.update_account_skin_meta(
                    account_id,
                    Some(url.as_str()),
                    &variant,
                    acc.public.cape_id.as_deref(),
                    acc.public.local_skin_id.as_deref(),
                );
                if let Ok(bytes) = cache_remote_texture_bytes(client, storage, url).await {
                    archive_msa_skin_if_missing(storage, &acc.public.username, &variant, &bytes);
                    Some(encode_png_data_url(&bytes))
                } else {
                    get_account_skin_data_url(client, storage, account_id).await.ok().flatten()
                }
            } else {
                get_account_skin_data_url(client, storage, account_id).await.ok().flatten()
            };
            let active_cape_data_url = if let Some(ref c_url) = cape_url_opt {
                cache_remote_skin_data_url(client, storage, c_url).await.ok()
            } else {
                None
            };
            return Ok(AccountSkinProfile {
                account_id: acc.public.id,
                username: acc.public.username,
                kind: "msa".into(),
                variant,
                skin_data_url,
                capes: vec![],
                active_cape_id: acc.public.cape_id,
                active_cape_data_url,
                warning: Some(err_msg),
            });
        }
    };

    build_msa_skin_profile_from_resp(
        client,
        storage,
        account_id,
        acc.public.skin_url.as_deref(),
        &acc.public.skin_variant,
        profile,
        None,
    )
    .await
}

pub async fn apply_skin_to_account(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
    skin_id: &str,
    variant: &str,
) -> AppResult<AccountPublic> {
    let skin = storage
        .get_skin(skin_id)?
        .ok_or_else(|| LauncherError::NotFound("Skin not found in library".into()))?;
    let bytes = std::fs::read(&skin.file_path)?;
    let _ = validate_skin_png(&bytes)?;

    let clean_variant = if variant.eq_ignore_ascii_case("slim") {
        "slim"
    } else {
        "classic"
    };

    let acc = storage
        .get_account_record(account_id)?
        .ok_or_else(|| LauncherError::NotFound("Account not found".into()))?;

    if acc.public.kind != "msa" {
        return storage.update_account_skin_meta(
            account_id,
            acc.public.skin_url.as_deref(),
            clean_variant,
            None,
            Some(skin_id),
        );
    }

    if let Some(old_url) = acc.public.skin_url.as_deref().filter(|u| !u.is_empty()) {
        if let Ok(old_bytes) = cache_remote_texture_bytes(client, storage, old_url).await {
            archive_msa_skin_if_missing(
                storage,
                &acc.public.username,
                &acc.public.skin_variant,
                &old_bytes,
            );
        }
    }

    let fresh = ensure_fresh_msa_token(client, storage, account_id).await?;
    let token = fresh.access_token.as_deref().unwrap_or("");
    let part = multipart::Part::bytes(bytes.clone())
        .file_name("skin.png")
        .mime_str("image/png")
        .map_err(|e| LauncherError::Other(e.to_string()))?;
    let form = multipart::Form::new()
        .text("variant", clean_variant.to_string())
        .part("file", part);

    let resp = client
        .post("https://api.minecraftservices.com/minecraft/profile/skins")
        .bearer_auth(token)
        .multipart(form)
        .send()
        .await?;

    let status = resp.status();
    let body_text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(LauncherError::Auth(format!(
            "Minecraft skin upload failed ({status}): {body_text}"
        )));
    }

    let profile = match serde_json::from_str::<crate::auth::McProfileResp>(&body_text) {
        Ok(p) => p,
        Err(_) => fetch_mc_profile(client, token).await?,
    };
    let active_skin = profile
        .skins
        .iter()
        .find(|s| s.state.eq_ignore_ascii_case("ACTIVE"))
        .or_else(|| profile.skins.first());
    let skin_url = active_skin.map(|s| s.url.clone());

    if let Some(ref url) = skin_url {
        cache_skin_bytes_for_url(storage, url, &bytes);
    }

    storage.update_account_skin_meta(
        account_id,
        skin_url.as_deref(),
        clean_variant,
        fresh.public.cape_id.as_deref(),
        None,
    )
}

pub async fn set_msa_cape(
    client: &reqwest::Client,
    storage: &Storage,
    account_id: &str,
    cape_id: Option<String>,
) -> AppResult<AccountSkinProfile> {
    let fresh = ensure_fresh_msa_token(client, storage, account_id).await?;
    let token = fresh.access_token.as_deref().unwrap_or("");

    let resp = if let Some(cid) = cape_id.as_deref().filter(|s| !s.trim().is_empty()) {
        client
            .put("https://api.minecraftservices.com/minecraft/profile/capes/active")
            .bearer_auth(token)
            .json(&serde_json::json!({ "capeId": cid }))
            .send()
            .await?
    } else {
        client
            .delete("https://api.minecraftservices.com/minecraft/profile/capes/active")
            .bearer_auth(token)
            .send()
            .await?
    };

    let status = resp.status();
    let body_text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(LauncherError::Auth(format!(
            "Cape update failed ({status}): {body_text}"
        )));
    }

    let profile = match serde_json::from_str::<crate::auth::McProfileResp>(&body_text) {
        Ok(p) => p,
        Err(_) => fetch_mc_profile(client, token).await?,
    };

    build_msa_skin_profile_from_resp(
        client,
        storage,
        account_id,
        fresh.public.skin_url.as_deref(),
        &fresh.public.skin_variant,
        profile,
        None,
    )
    .await
}

const LOBBY_TEXTURE_KEYS: &[(&str, &[&str])] = &[
    ("snow", &["assets/minecraft/textures/block/snow.png"]),
    ("grass_snow", &["assets/minecraft/textures/block/grass_block_snow.png"]),
    ("podzol_top", &["assets/minecraft/textures/block/podzol_top.png"]),
    ("podzol_side", &["assets/minecraft/textures/block/podzol_side.png"]),
    ("dirt", &["assets/minecraft/textures/block/dirt.png"]),
    ("cobblestone", &["assets/minecraft/textures/block/cobblestone.png"]),
    ("mossy_cobblestone", &["assets/minecraft/textures/block/mossy_cobblestone.png"]),
    ("stone", &["assets/minecraft/textures/block/stone.png"]),
    ("gravel", &["assets/minecraft/textures/block/gravel.png"]),
    ("spruce_log", &["assets/minecraft/textures/block/spruce_log.png"]),
    ("spruce_log_top", &["assets/minecraft/textures/block/spruce_log_top.png"]),
    ("spruce_planks", &["assets/minecraft/textures/block/spruce_planks.png"]),
    ("spruce_leaves", &["assets/minecraft/textures/block/spruce_leaves.png"]),
    ("oak_planks", &["assets/minecraft/textures/block/oak_planks.png"]),
    ("lantern", &["assets/minecraft/textures/block/lantern.png"]),
    ("chain", &["assets/minecraft/textures/block/iron_chain.png", "assets/minecraft/textures/block/chain.png"]),
    ("spruce_door_top", &["assets/minecraft/textures/block/spruce_door_top.png"]),
    ("spruce_door_bottom", &["assets/minecraft/textures/block/spruce_door_bottom.png"]),
    ("spruce_trapdoor", &["assets/minecraft/textures/block/spruce_trapdoor.png"]),
    ("red_wool", &["assets/minecraft/textures/block/red_wool.png"]),
    ("barrel_side", &["assets/minecraft/textures/block/barrel_side.png"]),
    ("barrel_top", &["assets/minecraft/textures/block/barrel_top.png"]),
    ("glass", &["assets/minecraft/textures/block/glass.png"]),
    ("glowstone", &["assets/minecraft/textures/block/ochre_froglight_side.png", "assets/minecraft/textures/block/glowstone.png"]),
    ("sweet_berry", &["assets/minecraft/textures/block/sweet_berry_bush_stage3.png"]),
    ("stone_bricks", &["assets/minecraft/textures/block/stone_bricks.png"]),
    ("campfire_log", &["assets/minecraft/textures/block/campfire_log.png"]),
    ("campfire_log_lit", &["assets/minecraft/textures/block/campfire_log_lit.png"]),
    ("campfire_fire", &["assets/minecraft/textures/block/campfire_fire.png"]),
    ("big_smoke", &["assets/minecraft/textures/particle/big_smoke_3.png"]),
    ("env_snow", &["assets/minecraft/textures/environment/snow.png"]),
    ("env_clouds", &["assets/minecraft/textures/environment/clouds.png"]),
    ("env_moon", &["assets/minecraft/textures/environment/celestial/moon/full_moon.png", "assets/minecraft/textures/environment/moon_phases.png"]),
    ("font_ascii", &["assets/minecraft/textures/font/ascii.png"]),
];

pub fn extract_lobby_textures_from_jar(
    jar_path: &Path,
) -> Option<std::collections::HashMap<String, String>> {
    use std::io::Read;
    let file = std::fs::File::open(jar_path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut out = std::collections::HashMap::new();
    for (key, candidates) in LOBBY_TEXTURE_KEYS {
        for entry_name in *candidates {
            if let Ok(mut entry) = archive.by_name(entry_name) {
                let mut bytes = Vec::new();
                if entry.read_to_end(&mut bytes).is_ok() && is_valid_png_bytes(&bytes) {
                    out.insert((*key).to_string(), encode_png_data_url(&bytes));
                    break;
                }
            }
        }
    }
    if out.contains_key("snow") && out.contains_key("cobblestone") && out.contains_key("spruce_planks") {
        Some(out)
    } else {
        None
    }
}

fn collect_candidate_minecraft_jars(storage: &Storage) -> Vec<std::path::PathBuf> {
    let mut version_roots = Vec::new();
    version_roots.push(storage.meta_root().join("versions"));
    if let Ok(settings) = storage.get_settings() {
        let custom = settings.official_minecraft_dir.trim();
        if !custom.is_empty() {
            let p = std::path::PathBuf::from(custom);
            version_roots.push(p.join("versions"));
        }
    }
    #[cfg(target_os = "windows")]
    if let Some(roaming) = dirs::data_dir() {
        version_roots.push(roaming.join(".minecraft").join("versions"));
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = dirs::home_dir() {
        version_roots.push(home.join("Library/Application Support/minecraft/versions"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(home) = dirs::home_dir() {
        version_roots.push(home.join(".minecraft/versions"));
    }

    let mut jars: Vec<(u64, std::path::PathBuf)> = Vec::new();
    for root in version_roots {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for ent in rd.flatten() {
            let dir_path = ent.path();
            if !dir_path.is_dir() {
                continue;
            }
            let Ok(sub) = std::fs::read_dir(&dir_path) else { continue };
            for f in sub.flatten() {
                let p = f.path();
                if p.extension().and_then(|e| e.to_str()).map(|s| s.eq_ignore_ascii_case("jar")).unwrap_or(false) {
                    if let Ok(meta) = p.metadata() {
                        if meta.len() >= 5_000_000 {
                            let mtime = meta
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            jars.push((mtime, p));
                        }
                    }
                }
            }
        }
    }
    jars.sort_by(|a, b| b.0.cmp(&a.0));
    jars.into_iter().take(16).map(|(_, p)| p).collect()
}

pub fn get_minecraft_lobby_textures(
    storage: &Storage,
) -> std::collections::HashMap<String, String> {
    let cache_path = storage.skins_meta_root().join("lobby_textures_v4.json");
    if let Ok(raw) = std::fs::read_to_string(&cache_path) {
        if let Ok(cached) = serde_json::from_str::<std::collections::HashMap<String, String>>(&raw) {
            if cached.contains_key("snow") && cached.contains_key("spruce_planks") {
                return cached;
            }
        }
    }
    for jar in collect_candidate_minecraft_jars(storage) {
        if let Some(map) = extract_lobby_textures_from_jar(&jar) {
            if let Ok(json) = serde_json::to_string(&map) {
                let _ = std::fs::write(&cache_path, json);
            }
            return map;
        }
    }
    std::collections::HashMap::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_png_with_dims(w: u32, h: u32) -> Vec<u8> {
        let mut buf = vec![137, 80, 78, 71, 13, 10, 26, 10];
        buf.extend_from_slice(&13u32.to_be_bytes());
        buf.extend_from_slice(b"IHDR");
        buf.extend_from_slice(&w.to_be_bytes());
        buf.extend_from_slice(&h.to_be_bytes());
        buf.extend_from_slice(&[8, 6, 0, 0, 0]);
        buf
    }

    #[test]
    fn validates_png_skin_dimensions() {
        assert_eq!(validate_skin_png(&fake_png_with_dims(64, 64)).unwrap(), (64, 64));
        assert_eq!(validate_skin_png(&fake_png_with_dims(64, 32)).unwrap(), (64, 32));
        assert!(validate_skin_png(&fake_png_with_dims(100, 50)).is_err());
        assert!(validate_skin_png(b"not a png file").is_err());
    }

    #[test]
    fn imports_skin_from_data_url_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("conq_skin_test_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let png = fake_png_with_dims(64, 64);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let data_url = format!("data:image/png;base64,{b64}");
        let entry = import_skin_from_data_url(&db, &data_url, "Alex", "slim").unwrap();
        assert_eq!(entry.name, "Alex");
        assert_eq!(entry.variant, "slim");
        assert!(Path::new(&entry.file_path).is_file());
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn sync_minecraft_launcher_skins_imports_and_deduplicates() {
        let tmp = std::env::temp_dir().join(format!("conq_mc_skins_{}", uuid::Uuid::new_v4()));
        let db = Storage::open(tmp.clone(), 4096, "modpack_g1gc").unwrap();
        let png = fake_png_with_dims(64, 64);
        let data_url = encode_png_data_url(&png);
        let json_path = tmp.join("launcher_custom_skins.json");
        let payload = serde_json::json!({
            "customSkins": {
                "skin_1": {
                    "id": "skin_1",
                    "name": "kIM",
                    "slim": false,
                    "skinImage": data_url
                }
            },
            "version": 1
        });
        std::fs::write(&json_path, serde_json::to_string_pretty(&payload).unwrap()).unwrap();

        let first = sync_minecraft_launcher_skins_from_path(&db, &json_path).unwrap();
        assert_eq!(first, 1);
        let list = db.list_skins().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "kIM");
        assert_eq!(list[0].variant, "classic");

        let second = sync_minecraft_launcher_skins_from_path(&db, &json_path).unwrap();
        assert_eq!(second, 0);
        assert_eq!(db.list_skins().unwrap().len(), 1);

        // Verify mtime-gated auto-sync skips unchanged file cleanly
        let auto1 = auto_sync_mc_launcher_skins_for_path(&db, &json_path).unwrap();
        assert_eq!(auto1, 0);
        let auto2 = auto_sync_mc_launcher_skins_for_path(&db, &json_path).unwrap();
        assert_eq!(auto2, 0);
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn parses_session_textures_with_skin_and_cape() {
        let payload = serde_json::json!({
            "textures": {
                "SKIN": {
                    "url": "http://textures.minecraft.net/texture/abc123",
                    "metadata": { "model": "slim" }
                },
                "CAPE": {
                    "url": "http://textures.minecraft.net/texture/cape999"
                }
            }
        });
        let raw = serde_json::to_vec(&payload).unwrap();
        let (skin, cape) = parse_decoded_textures_json(&raw).unwrap();
        assert_eq!(
            skin,
            Some(("http://textures.minecraft.net/texture/abc123".into(), "slim".into()))
        );
        assert_eq!(
            cape,
            Some("http://textures.minecraft.net/texture/cape999".into())
        );
    }

    #[test]
    fn extracts_official_lobby_textures_from_client_jar() {
        use std::io::Write;
        let tmp = std::env::temp_dir().join(format!("conq_mc_jar_{}.jar", uuid::Uuid::new_v4()));
        {
            let f = std::fs::File::create(&tmp).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            let png = fake_png_with_dims(16, 16);
            for path in [
                "assets/minecraft/textures/block/snow.png",
                "assets/minecraft/textures/block/cobblestone.png",
                "assets/minecraft/textures/block/spruce_planks.png",
                "assets/minecraft/textures/block/iron_chain.png",
            ] {
                z.start_file(path, opts).unwrap();
                z.write_all(&png).unwrap();
            }
            z.finish().unwrap();
        }
        let map = extract_lobby_textures_from_jar(&tmp).expect("should extract lobby textures");
        assert!(map.get("snow").unwrap().starts_with("data:image/png;base64,"));
        assert!(map.contains_key("chain"));
        let _ = std::fs::remove_file(tmp);
    }
}
