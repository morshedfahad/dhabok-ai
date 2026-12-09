//! Google: connecting an organization's account and the built-in Google
//! tools (roadmap step 8, part B).
//!
//! Connecting uses OAuth 2.0 with PKCE and asks for read-only access to
//! Calendar and Drive (plus the account's email address, to show who is
//! connected). Tokens never leave the server.

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::tools::CallOutcome;

/// What a connection may do: read-only.
pub const SCOPES: &str = "openid email https://www.googleapis.com/auth/calendar.readonly https://www.googleapis.com/auth/drive.readonly";

/// Tool kinds served by Google.
pub const KINDS: [&str; 3] = [
    "google_calendar_events",
    "google_drive_search",
    "google_drive_read",
];

/// Where Google is (tests point these at a stand-in).
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub auth: String,
    pub token: String,
    pub revoke: String,
    /// `https://www.googleapis.com`
    pub api: String,
}

impl Endpoints {
    #[must_use]
    pub fn google() -> Self {
        Self {
            auth: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token: "https://oauth2.googleapis.com/token".into(),
            revoke: "https://oauth2.googleapis.com/revoke".into(),
            api: "https://www.googleapis.com".into(),
        }
    }
}

/// Why talking to Google failed.
#[derive(Debug, thiserror::Error)]
pub enum GoogleError {
    /// Google refused the code or the refresh token (revoked, expired):
    /// the organization must connect again.
    #[error("Google refused the grant")]
    Refused,
    /// The client ID or secret is wrong.
    #[error("Google refused the client")]
    BadClient,
    #[error("Google could not be reached")]
    Unavailable,
}

/// 32 random bytes, URL-safe.
#[must_use]
pub fn random() -> String {
    let mut bytes = [0u8; 32];
    rand::fill(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// A random PKCE verifier and its challenge.
#[must_use]
pub fn pkce() -> (String, String) {
    let verifier = random();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

/// What signing in asks for: who the person is, nothing more.
pub const SIGN_IN_SCOPES: &str = "openid email profile";

fn base_url(ep: &Endpoints) -> url::Url {
    url::Url::parse(&ep.auth).unwrap_or_else(|_| {
        url::Url::parse("https://accounts.google.com/o/oauth2/v2/auth")
            .unwrap_or_else(|_| unreachable!())
    })
}

/// The consent page address.
#[must_use]
pub fn auth_url(
    ep: &Endpoints,
    client_id: &str,
    redirect: &str,
    state: &str,
    challenge: &str,
) -> String {
    let mut url = base_url(ep);
    url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect)
        .append_pair("response_type", "code")
        .append_pair("scope", SCOPES)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("include_granted_scopes", "true")
        .append_pair("state", state)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256");
    url.into()
}

/// The address of Google's sign-in page: no offline access, and the person
/// picks which account to use.
#[must_use]
pub fn sign_in_url(
    ep: &Endpoints,
    client_id: &str,
    redirect: &str,
    state: &str,
    challenge: &str,
    nonce: &str,
) -> String {
    let mut url = base_url(ep);
    url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect)
        .append_pair("response_type", "code")
        .append_pair("scope", SIGN_IN_SCOPES)
        .append_pair("prompt", "select_account")
        .append_pair("state", state)
        .append_pair("nonce", nonce)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256");
    url.into()
}

/// Who signed in, from the ID token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// Google's stable account ID.
    pub subject: String,
    /// Verified by Google.
    pub email: String,
    /// May be empty.
    pub name: String,
}

fn claims(id_token: &str) -> Option<Value> {
    let payload = id_token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn verified_email(claims: &Value) -> Option<String> {
    let verified = claims["email_verified"].as_bool() == Some(true)
        || claims["email_verified"].as_str() == Some("true");
    let email = claims["email"].as_str()?;
    (verified && email.len() <= 320).then(|| email.to_owned())
}

/// The person in an ID token straight from Google's token endpoint (over
/// TLS, so its signature needn't be checked here). The token must be for
/// this client, carry the nonce we sent, and have a verified email.
#[must_use]
pub fn profile_from_id_token(id_token: &str, client_id: &str, nonce: &str) -> Option<Profile> {
    let c = claims(id_token)?;
    let aud_ok = match &c["aud"] {
        Value::String(a) => a == client_id,
        Value::Array(list) => list.iter().any(|a| a.as_str() == Some(client_id)),
        _ => false,
    };
    let iss_ok = matches!(
        c["iss"].as_str(),
        Some("https://accounts.google.com" | "accounts.google.com")
    );
    if !aud_ok || !iss_ok || c["nonce"].as_str() != Some(nonce) {
        return None;
    }
    let subject = c["sub"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 255)?;
    let name = c["name"]
        .as_str()
        .map(|n| n.trim().chars().take(100).collect::<String>())
        .unwrap_or_default();
    Some(Profile {
        subject: subject.to_owned(),
        email: verified_email(&c)?,
        name,
    })
}

/// Tokens from Google.
#[derive(Clone, Debug, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    #[serde(default)]
    pub expires_in: u64,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub id_token: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

async fn token_call(
    http: &reqwest::Client,
    ep: &Endpoints,
    form: &[(&str, &str)],
) -> Result<Tokens, GoogleError> {
    let res = http
        .post(&ep.token)
        .form(form)
        .send()
        .await
        .map_err(|_| GoogleError::Unavailable)?;
    let status = res.status();
    if status.is_success() {
        return res.json().await.map_err(|_| GoogleError::Unavailable);
    }
    let body: Value = res.json().await.unwrap_or_default();
    match body["error"].as_str() {
        Some("invalid_grant") => Err(GoogleError::Refused),
        Some("invalid_client" | "unauthorized_client") => Err(GoogleError::BadClient),
        _ if status.is_server_error() => Err(GoogleError::Unavailable),
        _ => Err(GoogleError::Refused),
    }
}

/// Swaps the code from the consent page for tokens.
///
/// # Errors
/// As [`GoogleError`].
pub async fn exchange(
    http: &reqwest::Client,
    ep: &Endpoints,
    client: (&str, &str),
    code: &str,
    redirect: &str,
    verifier: &str,
) -> Result<Tokens, GoogleError> {
    token_call(
        http,
        ep,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", client.0),
            ("client_secret", client.1),
            ("code", code),
            ("redirect_uri", redirect),
            ("code_verifier", verifier),
        ],
    )
    .await
}

/// A fresh access token from the refresh token.
///
/// # Errors
/// As [`GoogleError`]; `Refused` means the organization must connect again.
pub async fn refresh(
    http: &reqwest::Client,
    ep: &Endpoints,
    client: (&str, &str),
    refresh_token: &str,
) -> Result<Tokens, GoogleError> {
    token_call(
        http,
        ep,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client.0),
            ("client_secret", client.1),
            ("refresh_token", refresh_token),
        ],
    )
    .await
}

/// Tells Google to forget a token (best effort).
pub async fn revoke(http: &reqwest::Client, ep: &Endpoints, token: &str) {
    let _ = http.post(&ep.revoke).form(&[("token", token)]).send().await;
}

/// The verified email address in an ID token straight from Google's token
/// endpoint (over TLS, so its signature needn't be checked here).
#[must_use]
pub fn email_from_id_token(id_token: &str) -> Option<String> {
    verified_email(&claims(id_token)?)
}

fn failed(code: &'static str, started: Instant, text: &str) -> CallOutcome {
    CallOutcome {
        text: format!("The tool failed: {text}."),
        error: Some(code),
        http_status: None,
        latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
        response_bytes: 0,
    }
}

/// The request for a Google tool, from the model's arguments.
///
/// # Errors
/// `invalid_arguments`.
pub fn request_for(
    ep: &Endpoints,
    kind: &str,
    raw_args: &str,
    now: OffsetDateTime,
) -> Result<url::Url, &'static str> {
    let args: Value = if raw_args.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(raw_args).map_err(|_| "invalid_arguments")?
    };
    let text = |name: &str| -> Option<String> {
        args[name]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= 500)
            .map(str::to_owned)
    };
    let api = ep.api.trim_end_matches('/');
    match kind {
        "google_calendar_events" => {
            let days = match &args["days"] {
                Value::Null => 7,
                v => v
                    .as_i64()
                    .filter(|d| (1..=60).contains(d))
                    .ok_or("invalid_arguments")?,
            };
            let start = now.format(&Rfc3339).map_err(|_| "invalid_arguments")?;
            let end = (now + time::Duration::days(days))
                .format(&Rfc3339)
                .map_err(|_| "invalid_arguments")?;
            let mut url = url::Url::parse(&format!("{api}/calendar/v3/calendars/primary/events"))
                .map_err(|_| "invalid_arguments")?;
            {
                let mut q = url.query_pairs_mut();
                q.append_pair("timeMin", &start)
                    .append_pair("timeMax", &end)
                    .append_pair("singleEvents", "true")
                    .append_pair("orderBy", "startTime")
                    .append_pair("maxResults", "25")
                    .append_pair(
                        "fields",
                        "items(summary,start,end,location,status,attendees(email,responseStatus))",
                    );
                if let Some(query) = text("query") {
                    q.append_pair("q", &query);
                }
            }
            Ok(url)
        }
        "google_drive_search" => {
            let query = text("query").ok_or("invalid_arguments")?;
            // Drive's query language: quote the words safely.
            let escaped = query.replace('\\', "\\\\").replace('\'', "\\'");
            let mut url = url::Url::parse(&format!("{api}/drive/v3/files"))
                .map_err(|_| "invalid_arguments")?;
            url.query_pairs_mut()
                .append_pair(
                    "q",
                    &format!("(name contains '{escaped}' or fullText contains '{escaped}') and trashed = false"),
                )
                .append_pair("pageSize", "10")
                .append_pair("fields", "files(id,name,mimeType,modifiedTime,webViewLink)");
            Ok(url)
        }
        "google_drive_read" => {
            let id = text("file_id").ok_or("invalid_arguments")?;
            if !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                || id.len() > 200
            {
                return Err("invalid_arguments");
            }
            url::Url::parse(&format!(
                "{api}/drive/v3/files/{id}?fields=id,name,mimeType,size"
            ))
            .map_err(|_| "invalid_arguments")
        }
        _ => Err("invalid_arguments"),
    }
}

/// What to export a Google file as, or `None` to download it as is (text
/// files only).
fn export_type(mime: &str) -> Option<Option<&'static str>> {
    match mime {
        "application/vnd.google-apps.document" | "application/vnd.google-apps.presentation" => {
            Some(Some("text/plain"))
        }
        "application/vnd.google-apps.spreadsheet" => Some(Some("text/csv")),
        m if m.starts_with("text/") || m == "application/json" => Some(None),
        _ => None,
    }
}

async fn get_limited(
    http: &reqwest::Client,
    url: url::Url,
    token: &str,
    max: usize,
    timeout: Duration,
) -> Result<(u16, Vec<u8>, bool), &'static str> {
    use futures_util::StreamExt as _;
    let res = http
        .get(url)
        .bearer_auth(token)
        .timeout(timeout)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "timeout"
            } else {
                "unreachable"
            }
        })?;
    let status = res.status().as_u16();
    let mut stream = res.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "unreachable")?;
        let room = max.saturating_sub(bytes.len());
        if chunk.len() > room {
            bytes.extend_from_slice(&chunk[..room]);
            return Ok((status, bytes, true));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((status, bytes, false))
}

/// Runs a Google tool with an access token. Never fails: problems are
/// described in the outcome.
pub async fn call(
    http: &reqwest::Client,
    ep: &Endpoints,
    kind: &str,
    raw_args: &str,
    token: &str,
    max_bytes: usize,
    timeout: Duration,
) -> CallOutcome {
    let started = Instant::now();
    let url = match request_for(ep, kind, raw_args, OffsetDateTime::now_utc()) {
        Ok(u) => u,
        Err(code) => return failed(code, started, "the arguments don't fit the tool"),
    };
    let mut result = get_limited(http, url.clone(), token, max_bytes, timeout).await;
    if kind == "google_drive_read" {
        // First the file's details, then its text.
        let meta = match &result {
            Ok((200, body, false)) => serde_json::from_slice::<Value>(body).unwrap_or_default(),
            _ => Value::Null,
        };
        if let Some(mime) = meta["mimeType"].as_str() {
            let Some(export) = export_type(mime) else {
                return failed(
                    "unsupported_file",
                    started,
                    "this kind of file can't be read as text",
                );
            };
            let mut content = url.clone();
            content.set_query(None);
            match export {
                Some(as_type) => {
                    let path = format!("{}/export", content.path());
                    content.set_path(&path);
                    content.query_pairs_mut().append_pair("mimeType", as_type);
                }
                None => {
                    content.query_pairs_mut().append_pair("alt", "media");
                }
            }
            result = get_limited(http, content, token, max_bytes, timeout).await;
        }
    }
    let (status, bytes, cut) = match result {
        Ok(r) => r,
        Err(code) => return failed(code, started, "Google could not be reached"),
    };
    let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if cut {
        text.push_str("\n[The answer was cut short.]");
    }
    let error = match status {
        200..=299 => None,
        401 => Some("google_unauthorized"),
        403 => Some("google_forbidden"),
        404 => Some("not_found"),
        _ => Some("http_error"),
    };
    CallOutcome {
        text: if error.is_some() {
            format!("Google answered with HTTP {status}: {text}")
        } else {
            text
        },
        error,
        http_status: Some(status),
        latency_ms,
        response_bytes: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_and_consent_link() {
        let (verifier, challenge) = pkce();
        assert_eq!(verifier.len(), 43);
        assert_eq!(
            challenge,
            URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
        );
        let url = auth_url(
            &Endpoints::google(),
            "cid",
            "https://x.test/cb",
            "st",
            &challenge,
        );
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?client_id=cid"));
        assert!(url.contains("access_type=offline"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("calendar.readonly"));
    }

    #[test]
    fn email_comes_from_a_verified_id_token() {
        let token = |claims: Value| format!("h.{}.s", URL_SAFE_NO_PAD.encode(claims.to_string()));
        assert_eq!(
            email_from_id_token(&token(
                json!({ "email": "a@b.com", "email_verified": true })
            )),
            Some("a@b.com".to_owned())
        );
        assert_eq!(
            email_from_id_token(&token(
                json!({ "email": "a@b.com", "email_verified": false })
            )),
            None
        );
        assert_eq!(email_from_id_token("nonsense"), None);
    }

    #[test]
    fn sign_in_link_asks_only_who_you_are() {
        let url = sign_in_url(
            &Endpoints::google(),
            "cid",
            "https://x.test/cb",
            "st",
            "ch",
            "n1",
        );
        assert!(url.contains("scope=openid+email+profile"));
        assert!(url.contains("prompt=select_account"));
        assert!(url.contains("nonce=n1"));
        assert!(!url.contains("access_type=offline"));
    }

    #[test]
    fn sign_in_profile_checks_audience_issuer_nonce_and_email() {
        let token = |claims: Value| format!("h.{}.s", URL_SAFE_NO_PAD.encode(claims.to_string()));
        let good = json!({
            "iss": "https://accounts.google.com", "aud": "cid", "nonce": "n1", "sub": "123",
            "email": "a@b.com", "email_verified": true, "name": "  Rahim Uddin "
        });
        assert_eq!(
            profile_from_id_token(&token(good.clone()), "cid", "n1"),
            Some(Profile {
                subject: "123".into(),
                email: "a@b.com".into(),
                name: "Rahim Uddin".into()
            })
        );
        let with = |key: &str, value: Value| {
            let mut c = good.clone();
            c[key] = value;
            profile_from_id_token(&token(c), "cid", "n1")
        };
        assert_eq!(with("aud", json!("other")), None);
        assert_eq!(with("iss", json!("https://evil.test")), None);
        assert_eq!(with("nonce", json!("n2")), None);
        assert_eq!(with("email_verified", json!(false)), None);
        assert_eq!(with("sub", json!("")), None);
        assert!(with("aud", json!(["x", "cid"])).is_some());
    }

    #[test]
    fn tool_requests() {
        let ep = Endpoints::google();
        let now =
            OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap_or_else(|e| panic!("{e}"));
        let cal = request_for(&ep, "google_calendar_events", r#"{"days": 2}"#, now)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(cal.as_str().starts_with("https://www.googleapis.com/calendar/v3/calendars/primary/events?timeMin=2027-01-15T08%3A00%3A00Z&timeMax=2027-01-17"));
        assert_eq!(
            request_for(&ep, "google_calendar_events", r#"{"days": 99}"#, now),
            Err("invalid_arguments")
        );
        let search = request_for(&ep, "google_drive_search", r#"{"query": "it's"}"#, now)
            .unwrap_or_else(|e| panic!("{e}"));
        let q: String = search
            .query_pairs()
            .find(|(k, _)| k == "q")
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default();
        assert!(q.contains(r"name contains 'it\'s'"), "{q}");
        assert_eq!(
            request_for(&ep, "google_drive_search", "{}", now),
            Err("invalid_arguments")
        );
        assert_eq!(
            request_for(&ep, "google_drive_read", r#"{"file_id": "../x"}"#, now),
            Err("invalid_arguments")
        );
        assert!(request_for(&ep, "google_drive_read", r#"{"file_id": "abc_D-1"}"#, now).is_ok());
        assert_eq!(
            export_type("application/vnd.google-apps.spreadsheet"),
            Some(Some("text/csv"))
        );
        assert_eq!(export_type("image/png"), None);
    }
}
