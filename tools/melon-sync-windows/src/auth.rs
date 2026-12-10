use anyhow::{Context, Result};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

pub const SUPABASE_URL: &str = "https://egouusprtqrbdjobunrg.supabase.co";
pub const SUPABASE_PUBLISHABLE_KEY: &str = "sb_publishable_YtCuaIZmt6foaOPD5E_8Pg_kTdVoC0F";
const KEYRING_SERVICE: &str = "MelonSync.Supabase";

#[derive(Clone, Deserialize)]
pub struct Session {
    pub access_token: String,
    pub refresh_token: String,
    pub user: AuthUser,
}

#[derive(Clone, Deserialize)]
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

pub fn request_email_code(email: &str) -> Result<()> {
    let response = client()?.post(format!("{SUPABASE_URL}/auth/v1/otp"))
        .header("apikey", SUPABASE_PUBLISHABLE_KEY)
        .json(&json!({"email": email, "create_user": true}))
        .send()?;
    if !response.status().is_success() {
        anyhow::bail!("Supabase не отправил код: {}", response.text().unwrap_or_default());
    }
    Ok(())
}

pub fn verify_email_code(email: &str, token: &str) -> Result<Session> {
    let response = client()?.post(format!("{SUPABASE_URL}/auth/v1/verify"))
        .header("apikey", SUPABASE_PUBLISHABLE_KEY)
        .json(&json!({"type": "email", "email": email, "token": token}))
        .send()?;
    if !response.status().is_success() {
        anyhow::bail!("Код не принят: {}", response.text().unwrap_or_default());
    }
    let session: Session = response.json().context("Invalid Supabase session response")?;
    store_refresh_token(&session.refresh_token)?;
    Ok(session)
}

pub fn store_refresh_token(token: &str) -> Result<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, "current-session")?;
    entry.set_password(token)?;
    Ok(())
}

pub fn restore_session() -> Result<Option<Session>> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, "current-session")?;
    let refresh_token = match entry.get_password() {
        Ok(value) => value,
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let response = client()?.post(format!("{SUPABASE_URL}/auth/v1/token?grant_type=refresh_token"))
        .header("apikey", SUPABASE_PUBLISHABLE_KEY)
        .json(&json!({"refresh_token": refresh_token}))
        .send()?;
    if !response.status().is_success() {
        let _ = entry.delete_credential();
        anyhow::bail!("Сессия истекла, войдите снова: {}", response.text().unwrap_or_default());
    }
    let session: Session = response.json().context("Invalid refreshed Supabase session")?;
    store_refresh_token(&session.refresh_token)?;
    Ok(Some(session))
}

pub fn current_session() -> Result<Session> {
    restore_session()?.context("Not signed in to Melon Sync")
}

pub fn logout() -> Result<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, "current-session")?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(error.into()),
    }
}
