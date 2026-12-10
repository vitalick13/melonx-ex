use anyhow::{Context, Result};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SUPABASE_URL: &str = "https://egouusprtqrbdjobunrg.supabase.co";
pub const SUPABASE_PUBLISHABLE_KEY: &str = "sb_publishable_YtCuaIZmt6foaOPD5E_8Pg_kTdVoC0F";
const KEYRING_SERVICE: &str = "MelonSync.Supabase";
static SESSION_CACHE: OnceLock<Mutex<Option<Session>>> = OnceLock::new();

#[derive(Clone, Deserialize, serde::Serialize)]
pub struct Session {
    pub access_token: String,
    pub refresh_token: String,
    #[serde(default)]
    pub expires_at: u64,
    pub user: AuthUser,
}

#[derive(Clone, Deserialize, serde::Serialize)]
pub struct AuthUser {
    pub id: String,
    pub email: Option<String>,
}

impl Session {
    pub fn email(&self) -> String {
        self.user.email.clone().unwrap_or_default()
    }
}

fn client() -> Result<Client> {
    Ok(Client::builder().timeout(Duration::from_secs(30)).build()?)
}

fn auth_request(path: &str, body: Value) -> Result<reqwest::blocking::Response> {
    Ok(client()?
        .post(format!("{SUPABASE_URL}/auth/v1/{path}"))
        .header("apikey", SUPABASE_PUBLISHABLE_KEY)
        .json(&body)
        .send()?)
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn decode_session(payload: Value) -> Result<Session> {
    let expires_at = payload.get("expires_at").and_then(Value::as_u64)
        .or_else(|| payload.get("expires_in").and_then(Value::as_u64).map(|seconds| unix_now() + seconds))
        .unwrap_or_else(|| unix_now() + 3600);
    let mut session: Session = serde_json::from_value(payload)
        .context("Invalid Supabase session response")?;
    session.expires_at = expires_at;
    Ok(session)
}

fn session_cache() -> &'static Mutex<Option<Session>> {
    SESSION_CACHE.get_or_init(|| Mutex::new(None))
}

fn cache_session(session: &Session) -> Result<()> {
    *session_cache().lock().map_err(|_| anyhow::anyhow!("Session cache is unavailable"))? = Some(session.clone());
    Ok(())
}

/// Windows Credential Manager limits the size of a generic credential.
/// Store only the rotating refresh token there; keep the larger access session
/// in memory for the lifetime of this process.
pub fn store_session(session: &Session) -> Result<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, "current-session")?;
    entry.set_password(&session.refresh_token)?;
    cache_session(session)
}

fn refresh_session(refresh_token: &str) -> Result<Session> {
    let response = auth_request(
        "token?grant_type=refresh_token",
        json!({ "refresh_token": refresh_token }),
    )?;
    if !response.status().is_success() {
        let message = response.text().unwrap_or_default();
        anyhow::bail!("Сессия истекла или отозвана. Войдите снова: {message}");
    }
    let payload: Value = response.json().context("Invalid refreshed Supabase session")?;
    let session = decode_session(payload)?;
    store_session(&session)?;
    Ok(session)
}

fn read_refresh_token(stored: &str) -> Result<String> {
    // Migrate older builds that stored the complete serialized session.
    if let Ok(session) = serde_json::from_str::<Session>(stored) {
        return Ok(session.refresh_token);
    }
    if stored.trim().is_empty() {
        anyhow::bail!("Сохранённый refresh token пуст");
    }
    Ok(stored.to_owned())
}

/// Creates a Supabase email/password account. When email confirmation is enabled,
/// Supabase sends its normal confirmation link and returns no active session.
pub fn sign_up_with_password(email: &str, password: &str) -> Result<Option<Session>> {
    let response = auth_request(
        "signup",
        json!({ "email": email, "password": password }),
    )?;
    if !response.status().is_success() {
        anyhow::bail!("Не удалось создать аккаунт: {}", response.text().unwrap_or_default());
    }

    let payload: Value = response.json().context("Invalid Supabase sign-up response")?;
    if payload.get("access_token").and_then(Value::as_str).is_some_and(|v| !v.is_empty()) {
        let session = decode_session(payload)?;
        store_session(&session)?;
        Ok(Some(session))
    } else {
        Ok(None)
    }
}

/// Signs in an existing, email-confirmed account using its password.
pub fn sign_in_with_password(email: &str, password: &str) -> Result<Session> {
    let response = auth_request(
        "token?grant_type=password",
        json!({ "email": email, "password": password }),
    )?;
    if !response.status().is_success() {
        anyhow::bail!("Не удалось войти: {}", response.text().unwrap_or_default());
    }
    let payload: Value = response.json().context("Invalid Supabase session response")?;
    let session = decode_session(payload)?;
    store_session(&session)?;
    Ok(session)
}

/// Restore the current session from memory or refresh the persisted token.
pub fn restore_session() -> Result<Option<Session>> {
    if let Some(session) = session_cache().lock()
        .map_err(|_| anyhow::anyhow!("Session cache is unavailable"))?.clone()
    {
        if session.expires_at > unix_now() + 60 {
            return Ok(Some(session));
        }
    }

    let entry = keyring::Entry::new(KEYRING_SERVICE, "current-session")?;
    let stored = match entry.get_password() {
        Ok(value) => value,
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let refresh_token = read_refresh_token(&stored)?;
    refresh_session(&refresh_token).map(Some)
}

/// Verify the access token with Supabase before any cloud operation. If the
/// access token was revoked/expired earlier than its local expiry timestamp,
/// refresh it once and persist the rotated refresh token.
pub fn current_session() -> Result<Session> {
    let session = restore_session()?.context("Not signed in to Melon Sync")?;
    let response = client()?
        .get(format!("{SUPABASE_URL}/auth/v1/user"))
        .header("apikey", SUPABASE_PUBLISHABLE_KEY)
        .bearer_auth(&session.access_token)
        .send()?;

    if response.status().is_success() {
        return Ok(session);
    }
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        return refresh_session(&session.refresh_token);
    }

    let status = response.status();
    let message = response.text().unwrap_or_default();
    anyhow::bail!("Не удалось проверить сессию Supabase (HTTP {status}): {message}")
}

pub fn logout() -> Result<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, "current-session")?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(error.into()),
    }
}
