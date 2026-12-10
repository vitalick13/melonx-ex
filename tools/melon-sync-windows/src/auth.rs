use anyhow::{Context, Result};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::{json, Value};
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

fn auth_request(path: &str, body: Value) -> Result<reqwest::blocking::Response> {
    Ok(client()?
        .post(format!("{SUPABASE_URL}/auth/v1/{path}"))
        .header("apikey", SUPABASE_PUBLISHABLE_KEY)
        .json(&body)
        .send()?)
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
        let session: Session = serde_json::from_value(payload)
            .context("Supabase returned an invalid sign-up session")?;
        store_refresh_token(&session.refresh_token)?;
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
    let session: Session = response.json().context("Invalid Supabase session response")?;
    store_refresh_token(&session.refresh_token)?;
    Ok(session)
}


/// Requests a passwordless sign-in link for an existing Supabase account.
pub fn request_magic_link(email: &str) -> Result<()> {
    let response = auth_request(
        "otp",
        json!({ "email": email, "create_user": false }),
    )?;
    if !response.status().is_success() {
        anyhow::bail!("Не удалось отправить ссылку для входа: {}", response.text().unwrap_or_default());
    }
    Ok(())
}

/// Verifies a Supabase email URL copied from the message. Supports both the
/// standard /verify?token=... URL and token_hash links.
pub fn verify_email_link(email: &str, link: &str) -> Result<Session> {
    let parsed = url::Url::parse(link.trim())
        .context("Вставьте полную ссылку из письма Supabase")?;
    // Supabase may redirect to localhost with the session in the URL fragment:
    // http://localhost:3000/#access_token=...&refresh_token=...&type=magiclink
    // URL fragments are not part of query_pairs(), so parse both locations.
    let mut params = parsed.query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect::<std::collections::HashMap<String, String>>();
    if let Some(fragment) = parsed.fragment() {
        for (key, value) in url::form_urlencoded::parse(fragment.as_bytes()) {
            params.insert(key.into_owned(), value.into_owned());
        }
    }

    if let (Some(access_token), Some(refresh_token)) =
        (params.get("access_token"), params.get("refresh_token"))
    {
        if let Some(link_email) = params.get("email") {
            if !email.is_empty() && !link_email.eq_ignore_ascii_case(email) {
                anyhow::bail!("Ссылка предназначена для другого адреса электронной почты.");
            }
        }

        // Validate the access token with Supabase Auth and obtain the canonical
        // user object rather than trusting data decoded from the URL.
        let response = client()?
            .get(format!("{SUPABASE_URL}/auth/v1/user"))
            .header("apikey", SUPABASE_PUBLISHABLE_KEY)
            .bearer_auth(access_token)
            .send()?;
        if !response.status().is_success() {
            anyhow::bail!("Supabase отклонил ссылку или сессия уже истекла: {}", response.text().unwrap_or_default());
        }
        let user: AuthUser = response.json().context("Supabase returned an invalid user")?;
        let session = Session {
            access_token: access_token.clone(),
            refresh_token: refresh_token.clone(),
            user,
        };
        store_refresh_token(&session.refresh_token)?;
        return Ok(session);
    }

    let link_type = params.get("type")
        .cloned()
        .unwrap_or_else(|| "email".to_string());

    let body = if let Some(token_hash) = params.get("token_hash") {
        json!({ "type": link_type, "token_hash": token_hash })
    } else if let Some(token) = params.get("token") {
        json!({ "type": link_type, "email": email, "token": token })
    } else {
        anyhow::bail!("В ссылке не найдены access_token/refresh_token или token_hash. Вставьте полную ссылку Supabase целиком.");
    };

    let response = auth_request("verify", body)?;
    if !response.status().is_success() {
        anyhow::bail!("Ссылка не принята или уже использована: {}", response.text().unwrap_or_default());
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
    let response = auth_request(
        "token?grant_type=refresh_token",
        json!({ "refresh_token": refresh_token }),
    )?;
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
