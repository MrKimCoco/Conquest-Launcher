use chrono::Utc;
use md5::{Digest, Md5};
use serde::Deserialize;
use uuid::Uuid;

use crate::error::{AppResult, LauncherError};
use crate::models::{AccountPublic, AccountRecord, MsaDeviceCodePrompt};

pub const LIVE_CLIENT_ID: &str = "00000000402b5328";
pub const LIVE_REDIRECT_URI: &str = "https://login.live.com/oauth20_desktop.srf";

pub fn build_live_authorize_url() -> String {
    format!(
        "https://login.live.com/oauth20_authorize.srf?client_id={}&response_type=code&redirect_uri={}&scope={}&prompt=select_account",
        LIVE_CLIENT_ID,
        urlencoding::encode(LIVE_REDIRECT_URI),
        urlencoding::encode("service::user.auth.xboxlive.com::MBI_SSL")
    )
}

pub fn extract_live_oauth_code(nav_url: &str) -> Option<Result<String, String>> {
    if !nav_url.starts_with(LIVE_REDIRECT_URI) {
        return None;
    }
    let Ok(parsed) = url::Url::parse(nav_url) else {
        return None;
    };
    let mut code: Option<String> = None;
    let mut err: Option<String> = None;
    let mut err_desc: Option<String> = None;
    for (k, v) in parsed.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.to_string()),
            "error" => err = Some(v.to_string()),
            "error_description" => err_desc = Some(v.to_string()),
            _ => {}
        }
    }
    if let Some(c) = code {
        return Some(Ok(c));
    }
    if let Some(e) = err {
        return Some(Err(err_desc.unwrap_or(e)));
    }
    None
}

pub fn offline_uuid(username: &str) -> String {
    let input = format!("OfflinePlayer:{username}");
    let mut bytes: [u8; 16] = Md5::digest(input.as_bytes()).into();
    // Standard Java UUID.nameUUIDFromBytes version 3 + RFC 4122 variant
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    hex::encode(bytes)
}

pub fn create_offline_account_record(username: &str, active: bool) -> AppResult<AccountRecord> {
    let trimmed = username.trim();
    if trimmed.len() < 3 || trimmed.len() > 16 {
        return Err(LauncherError::Validation(
            "Offline username must be 3-16 characters".into(),
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(LauncherError::Validation(
            "Username may only contain letters, digits, and underscore (_)".into(),
        ));
    }
    let uuid = offline_uuid(trimmed);
    Ok(AccountRecord {
        public: AccountPublic {
            id: format!("offline_{uuid}"),
            kind: "offline".into(),
            auth_flow: "offline".into(),
            username: trimmed.to_string(),
            uuid,
            active,
            expires_at: None,
            created_at: Utc::now().to_rfc3339(),
            skin_url: None,
            skin_variant: "classic".into(),
            cape_id: None,
            local_skin_id: None,
        },
        access_token: None,
        refresh_token: None,
    })
}

#[derive(Debug, Deserialize)]
struct DeviceCodeResp {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    #[serde(default = "default_interval")]
    interval: u64,
}

fn default_interval() -> u64 {
    5
}

pub async fn start_msa_device_login(
    client: &reqwest::Client,
    client_id: &str,
) -> AppResult<MsaDeviceCodePrompt> {
    let cid = client_id.trim();
    if cid.is_empty() {
        return Err(LauncherError::MissingApiKey(
            "Microsoft Azure Client ID is empty. Use the built-in Microsoft WebView login button, or configure a custom Azure App ID in Settings -> Integrations.".into(),
        ));
    }

    let resp = client
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode")
        .form(&[
            ("client_id", cid),
            ("scope", "XboxLive.signin offline_access"),
        ])
        .send()
        .await?;

    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(LauncherError::Auth(format!(
            "Microsoft device code request failed: {body}"
        )));
    }
    let parsed: DeviceCodeResp = resp.json().await?;
    Ok(MsaDeviceCodePrompt {
        user_code: parsed.user_code,
        device_code: parsed.device_code,
        verification_uri: parsed.verification_uri,
        expires_in: parsed.expires_in,
        interval: parsed.interval,
    })
}

#[derive(Debug, Deserialize)]
struct OAuthTokenSuccess {
    access_token: String,
    refresh_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OAuthTokenErr {
    error: String,
    error_description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct XblResp {
    #[serde(rename = "Token")]
    token: String,
    #[serde(rename = "DisplayClaims")]
    display_claims: XblDisplayClaims,
}

#[derive(Debug, Deserialize)]
struct XblDisplayClaims {
    xui: Vec<XblXui>,
}

#[derive(Debug, Deserialize)]
struct XblXui {
    uhs: String,
}

#[derive(Debug, Deserialize)]
struct XstsErrResp {
    #[serde(rename = "XErr")]
    x_err: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct McAuthResp {
    access_token: String,
    #[serde(default = "default_mc_expires")]
    expires_in: i64,
}

fn default_mc_expires() -> i64 {
    86400
}

#[derive(Debug, Deserialize)]
pub struct McSkinResp {
    #[serde(default)]
    pub state: String,
    pub url: String,
    #[serde(default)]
    pub variant: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct McCapeResp {
    pub id: String,
    #[serde(default)]
    pub state: String,
    pub url: String,
    #[serde(default)]
    pub alias: String,
}

#[derive(Debug, Deserialize)]
pub struct McProfileResp {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub skins: Vec<McSkinResp>,
    #[serde(default)]
    pub capes: Vec<McCapeResp>,
}

pub enum MsaPollOutcome {
    Pending,
    Completed(AccountRecord),
}

pub async fn exchange_live_code_for_account(
    client: &reqwest::Client,
    code: &str,
) -> AppResult<AccountRecord> {
    let resp = client
        .post("https://login.live.com/oauth20_token.srf")
        .form(&[
            ("client_id", LIVE_CLIENT_ID),
            ("code", code),
            ("grant_type", "authorization_code"),
            ("redirect_uri", LIVE_REDIRECT_URI),
            ("scope", "service::user.auth.xboxlive.com::MBI_SSL"),
        ])
        .send()
        .await?;

    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(LauncherError::Auth(format!(
            "Microsoft Live OAuth token exchange failed: {body}"
        )));
    }
    let oauth: OAuthTokenSuccess = resp.json().await?;
    complete_xbox_mc_chain(
        client,
        &oauth.access_token,
        oauth.refresh_token,
        "live_webview",
        "",
    )
    .await
}

pub async fn poll_msa_device_login(
    client: &reqwest::Client,
    client_id: &str,
    device_code: &str,
) -> AppResult<MsaPollOutcome> {
    let cid = client_id.trim();
    if cid.is_empty() {
        return Err(LauncherError::MissingApiKey(
            "Microsoft Azure Client ID is missing".into(),
        ));
    }

    let resp = client
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
        .form(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("client_id", cid),
            ("device_code", device_code),
        ])
        .send()
        .await?;

    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        if let Ok(err) = serde_json::from_str::<OAuthTokenErr>(&text) {
            if err.error == "authorization_pending" || err.error == "slow_down" {
                return Ok(MsaPollOutcome::Pending);
            }
            return Err(LauncherError::Auth(
                err.error_description.unwrap_or(err.error),
            ));
        }
        return Err(LauncherError::Auth(format!(
            "Microsoft token polling failed ({status}): {text}"
        )));
    }

    let oauth: OAuthTokenSuccess = serde_json::from_str(&text)?;
    let record = complete_xbox_mc_chain(
        client,
        &oauth.access_token,
        oauth.refresh_token,
        "azure_device",
        "d=",
    )
    .await?;
    Ok(MsaPollOutcome::Completed(record))
}

pub async fn refresh_msa_account(
    client: &reqwest::Client,
    client_id: &str,
    existing: &AccountRecord,
) -> AppResult<AccountRecord> {
    let refresh_token = existing.refresh_token.as_deref().ok_or_else(|| {
        LauncherError::Auth("Missing Microsoft refresh token (please sign in again)".into())
    })?;

    if existing.public.auth_flow == "live_webview" {
        let resp = client
            .post("https://login.live.com/oauth20_token.srf")
            .form(&[
                ("client_id", LIVE_CLIENT_ID),
                ("refresh_token", refresh_token),
                ("grant_type", "refresh_token"),
                ("redirect_uri", LIVE_REDIRECT_URI),
                ("scope", "service::user.auth.xboxlive.com::MBI_SSL"),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(LauncherError::Auth(format!(
                "Failed to refresh Microsoft session (please sign in again): {body}"
            )));
        }

        let oauth: OAuthTokenSuccess = resp.json().await?;
        let next_refresh = oauth
            .refresh_token
            .or_else(|| Some(refresh_token.to_string()));
        complete_xbox_mc_chain(
            client,
            &oauth.access_token,
            next_refresh,
            "live_webview",
            "",
        )
        .await
    } else {
        let cid = client_id.trim();
        if cid.is_empty() {
            return Err(LauncherError::MissingApiKey(
                "Microsoft Azure Client ID is missing in Settings".into(),
            ));
        }

        let resp = client
            .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
            .form(&[
                ("client_id", cid),
                ("refresh_token", refresh_token),
                ("grant_type", "refresh_token"),
                ("scope", "XboxLive.signin offline_access"),
            ])
            .send()
            .await?;

        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(LauncherError::Auth(format!(
                "Failed to refresh Microsoft session (please sign in again): {body}"
            )));
        }

        let oauth: OAuthTokenSuccess = resp.json().await?;
        let next_refresh = oauth
            .refresh_token
            .or_else(|| Some(refresh_token.to_string()));
        complete_xbox_mc_chain(
            client,
            &oauth.access_token,
            next_refresh,
            "azure_device",
            "d=",
        )
        .await
    }
}

pub async fn fetch_mc_profile(
    client: &reqwest::Client,
    mc_access_token: &str,
) -> AppResult<McProfileResp> {
    let profile_resp = client
        .get("https://api.minecraftservices.com/minecraft/profile")
        .bearer_auth(mc_access_token)
        .send()
        .await?;

    if !profile_resp.status().is_success() {
        return Err(LauncherError::Auth(
            "This Microsoft account does not own Minecraft: Java Edition.".into(),
        ));
    }
    Ok(profile_resp.json().await?)
}

async fn complete_xbox_mc_chain(
    client: &reqwest::Client,
    ms_access_token: &str,
    ms_refresh_token: Option<String>,
    auth_flow: &str,
    rps_prefix: &str,
) -> AppResult<AccountRecord> {
    let rps_ticket = if rps_prefix.is_empty() {
        ms_access_token.to_string()
    } else {
        format!("{rps_prefix}{ms_access_token}")
    };

    let xbl_body = serde_json::json!({
        "Properties": {
            "AuthMethod": "RPS",
            "SiteName": "user.auth.xboxlive.com",
            "RpsTicket": rps_ticket,
        },
        "RelyingParty": "http://auth.xboxlive.com",
        "TokenType": "JWT"
    });
    let xbl_resp: XblResp = client
        .post("https://user.auth.xboxlive.com/user/authenticate")
        .json(&xbl_body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let uhs = xbl_resp
        .display_claims
        .xui
        .first()
        .map(|x| x.uhs.clone())
        .ok_or_else(|| LauncherError::Auth("Missing Xbox Live UHS claim".into()))?;

    let xsts_body = serde_json::json!({
        "Properties": {
            "SandboxId": "RETAIL",
            "UserTokens": [xbl_resp.token]
        },
        "RelyingParty": "rp://api.minecraftservices.com/",
        "TokenType": "JWT"
    });
    let xsts_raw = client
        .post("https://xsts.auth.xboxlive.com/xsts/authorize")
        .json(&xsts_body)
        .send()
        .await?;

    if !xsts_raw.status().is_success() {
        let body = xsts_raw.text().await.unwrap_or_default();
        if let Ok(err) = serde_json::from_str::<XstsErrResp>(&body) {
            let reason = match err.x_err {
                Some(2148916233) => "This Microsoft account does not have an Xbox Live profile.",
                Some(2148916238) => "Child account requires Xbox Family approval.",
                _ => "Xbox Live XSTS authorization declined.",
            };
            return Err(LauncherError::Auth(reason.to_string()));
        }
        return Err(LauncherError::Auth(format!("XSTS error: {body}")));
    }
    let xsts: XblResp = xsts_raw.json().await?;

    let mc_auth_body = serde_json::json!({
        "identityToken": format!("XBL3.0 x={uhs};{}", xsts.token)
    });
    let mc_auth: McAuthResp = client
        .post("https://api.minecraftservices.com/authentication/login_with_xbox")
        .json(&mc_auth_body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let profile = fetch_mc_profile(client, &mc_auth.access_token).await?;
    let active_skin = profile
        .skins
        .iter()
        .find(|s| s.state.eq_ignore_ascii_case("ACTIVE"))
        .or_else(|| profile.skins.first());
    let skin_url = active_skin.map(|s| s.url.clone());
    let skin_variant = active_skin
        .and_then(|s| s.variant.as_deref())
        .map(|v| {
            if v.eq_ignore_ascii_case("SLIM") {
                "slim".to_string()
            } else {
                "classic".to_string()
            }
        })
        .unwrap_or_else(|| "classic".to_string());
    let cape_id = profile
        .capes
        .iter()
        .find(|c| c.state.eq_ignore_ascii_case("ACTIVE"))
        .map(|c| c.id.clone());

    let now = Utc::now().timestamp();
    let expires_at = now + mc_auth.expires_in;

    Ok(AccountRecord {
        public: AccountPublic {
            id: format!("msa_{}", profile.id),
            kind: "msa".into(),
            auth_flow: auth_flow.into(),
            username: profile.name,
            uuid: profile.id,
            active: true,
            expires_at: Some(expires_at),
            created_at: Utc::now().to_rfc3339(),
            skin_url,
            skin_variant,
            cape_id,
            local_skin_id: None,
        },
        access_token: Some(mc_auth.access_token),
        refresh_token: ms_refresh_token,
    })
}

pub fn new_random_id(prefix: &str) -> String {
    let raw = Uuid::new_v4().simple().to_string();
    format!("{prefix}_{}", &raw[..10])
}

/// Acquires an Xbox Live XSTS token for a given relying party (e.g. `"http://xboxlive.com"`
/// for PeopleHub social endpoints) using the stored Microsoft refresh token.
pub async fn acquire_xbox_live_xsts_for_relying_party(
    client: &reqwest::Client,
    client_id: &str,
    account: &AccountRecord,
    relying_party: &str,
) -> AppResult<(String, String)> {
    if account.public.kind != "msa" {
        return Err(LauncherError::Validation(
            "Xbox Live token requires a Microsoft account".into(),
        ));
    }
    let refresh_token = account.refresh_token.as_deref().ok_or_else(|| {
        LauncherError::Auth("Missing Microsoft refresh token".into())
    })?;

    let (ms_access, rps_prefix) = if account.public.auth_flow == "live_webview" {
        let resp = client
            .post("https://login.live.com/oauth20_token.srf")
            .form(&[
                ("client_id", LIVE_CLIENT_ID),
                ("refresh_token", refresh_token),
                ("grant_type", "refresh_token"),
                ("redirect_uri", LIVE_REDIRECT_URI),
                ("scope", "service::user.auth.xboxlive.com::MBI_SSL"),
            ])
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(LauncherError::Auth(
                "Unable to refresh Live OAuth token for Xbox Live".into(),
            ));
        }
        let oauth: OAuthTokenSuccess = resp.json().await?;
        (oauth.access_token, "")
    } else {
        let cid = client_id.trim();
        if cid.is_empty() {
            return Err(LauncherError::MissingApiKey(
                "Microsoft Azure Client ID is missing".into(),
            ));
        }
        let resp = client
            .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
            .form(&[
                ("client_id", cid),
                ("refresh_token", refresh_token),
                ("grant_type", "refresh_token"),
                ("scope", "XboxLive.signin offline_access"),
            ])
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(LauncherError::Auth(
                "Unable to refresh Azure OAuth token for Xbox Live".into(),
            ));
        }
        let oauth: OAuthTokenSuccess = resp.json().await?;
        (oauth.access_token, "d=")
    };

    let rps_ticket = if rps_prefix.is_empty() {
        ms_access
    } else {
        format!("{rps_prefix}{ms_access}")
    };

    let xbl_body = serde_json::json!({
        "Properties": {
            "AuthMethod": "RPS",
            "SiteName": "user.auth.xboxlive.com",
            "RpsTicket": rps_ticket,
        },
        "RelyingParty": "http://auth.xboxlive.com",
        "TokenType": "JWT"
    });
    let xbl_resp: XblResp = client
        .post("https://user.auth.xboxlive.com/user/authenticate")
        .json(&xbl_body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    let uhs = xbl_resp
        .display_claims
        .xui
        .first()
        .map(|x| x.uhs.clone())
        .ok_or_else(|| LauncherError::Auth("Missing Xbox Live UHS claim".into()))?;

    let xsts_body = serde_json::json!({
        "Properties": {
            "SandboxId": "RETAIL",
            "UserTokens": [xbl_resp.token]
        },
        "RelyingParty": relying_party,
        "TokenType": "JWT"
    });
    let xsts: XblResp = client
        .post("https://xsts.auth.xboxlive.com/xsts/authorize")
        .json(&xsts_body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;

    Ok((uhs, xsts.token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_uuid_matches_minecraft_standard() {
        // Java UUID.nameUUIDFromBytes("OfflinePlayer:<name>".getBytes(UTF_8))
        let steve = offline_uuid("Steve");
        assert_eq!(steve, "5627dd98e6be3c21b8a8e92344183641");
        assert_eq!(steve.chars().nth(12), Some('3'));
        assert_eq!(offline_uuid("MrKimReal"), "b7e21f5fba9837c3a4300b33a62caa3e");
    }

    #[test]
    fn validates_offline_username() {
        assert!(create_offline_account_record("ab", true).is_err());
        assert!(create_offline_account_record("bad name!", true).is_err());
        let ok = create_offline_account_record("MrKimReal", true).unwrap();
        assert_eq!(ok.public.kind, "offline");
        assert_eq!(ok.public.username, "MrKimReal");
    }

    #[test]
    fn parses_live_oauth_redirect_code_and_errors() {
        assert!(extract_live_oauth_code("https://login.live.com/oauth20_authorize.srf?client_id=1").is_none());
        let ok = extract_live_oauth_code(
            "https://login.live.com/oauth20_desktop.srf?code=M.C501_SN1.2.U.abc-123&lc=1033",
        )
        .unwrap();
        assert_eq!(ok.unwrap(), "M.C501_SN1.2.U.abc-123");

        let denied = extract_live_oauth_code(
            "https://login.live.com/oauth20_desktop.srf?error=access_denied&error_description=User+cancelled",
        )
        .unwrap();
        assert_eq!(denied.unwrap_err(), "User cancelled");
    }
}
