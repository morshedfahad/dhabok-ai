//! X (formerly Twitter): posting as the account that connects, with OAuth 2.0
//! and PKCE. Access tokens last two hours; the refresh token (which changes
//! on every refresh) keeps the account connected.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::{FoundAccount, Metrics, Published, SocialError};

/// Permissions asked for at consent.
pub const SCOPES: &str = "tweet.read tweet.write users.read offline.access media.write";

/// Where X is reached (tests point these at a stand-in).
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// `https://api.x.com`
    pub api: String,
    /// `https://x.com/i/oauth2/authorize`
    pub authorize: String,
}

impl Endpoints {
    #[must_use]
    pub fn live() -> Self {
        Self {
            api: "https://api.x.com".to_owned(),
            authorize: "https://x.com/i/oauth2/authorize".to_owned(),
        }
    }
}

/// The PKCE challenge for a verifier (S256).
#[must_use]
pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The consent address; `verifier` stays with the caller until the callback.
#[must_use]
pub fn auth_url(
    ep: &Endpoints,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    verifier: &str,
) -> String {
    url::Url::parse_with_params(
        &ep.authorize,
        &[
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", redirect_uri),
            ("scope", SCOPES),
            ("state", state),
            ("code_challenge", &challenge(verifier)),
            ("code_challenge_method", "S256"),
        ],
    )
    .map(String::from)
    .unwrap_or_default()
}

/// What is kept (sealed) for an X account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    #[serde(rename = "a")]
    pub access: String,
    #[serde(rename = "r")]
    pub refresh: String,
    /// Unix time the access token stops working.
    #[serde(rename = "x")]
    pub expires_at: i64,
}

impl Tokens {
    /// Read back from what was kept.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    /// To keep (sealed).
    #[must_use]
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Needs refreshing before use (less than a minute left).
    #[must_use]
    pub const fn stale(&self, now: i64) -> bool {
        self.expires_at - 60 <= now
    }
}

/// Maps an X error to a [`SocialError`].
#[must_use]
pub fn error_of(status: u16) -> SocialError {
    match status {
        401 => SocialError::Reconnect,
        403 => SocialError::Permission,
        429 => SocialError::RateLimited,
        s if s >= 500 => SocialError::Unavailable,
        s => SocialError::Rejected(format!("http_{s}")),
    }
}

async fn send(req: reqwest::RequestBuilder) -> Result<Value, SocialError> {
    let res = req.send().await.map_err(|e| {
        tracing::warn!(error = %e, "X request failed");
        SocialError::Unavailable
    })?;
    let status = res.status().as_u16();
    let body = res.text().await.map_err(|_| SocialError::BadResponse)?;
    if !(200..300).contains(&status) {
        // A refused refresh token means connecting again.
        if status == 400 && body.contains("invalid_grant") {
            return Err(SocialError::Reconnect);
        }
        return Err(error_of(status));
    }
    serde_json::from_str(&body).map_err(|_| SocialError::BadResponse)
}

fn tokens_of(v: &Value, now: i64) -> Result<Tokens, SocialError> {
    let access = v.get("access_token").and_then(Value::as_str);
    let refresh = v.get("refresh_token").and_then(Value::as_str);
    let (Some(access), Some(refresh)) = (access, refresh) else {
        return Err(SocialError::BadResponse);
    };
    let expires_in = v.get("expires_in").and_then(Value::as_i64).unwrap_or(7200);
    Ok(Tokens {
        access: access.to_owned(),
        refresh: refresh.to_owned(),
        expires_at: now + expires_in,
    })
}

/// Turns the consent code into tokens.
///
/// # Errors
/// See [`SocialError`].
pub async fn exchange(
    http: &reqwest::Client,
    ep: &Endpoints,
    (client_id, secret): (&str, &str),
    (redirect_uri, verifier): (&str, &str),
    code: &str,
    now: i64,
) -> Result<Tokens, SocialError> {
    let v = send(
        http.post(format!("{}/2/oauth2/token", ep.api))
            .basic_auth(client_id, Some(secret))
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", redirect_uri),
                ("code_verifier", verifier),
                ("client_id", client_id),
            ]),
    )
    .await?;
    tokens_of(&v, now)
}

/// New tokens from the refresh token (the old refresh token stops working).
///
/// # Errors
/// See [`SocialError`]; `Reconnect` when X refuses the refresh token.
pub async fn refresh(
    http: &reqwest::Client,
    ep: &Endpoints,
    (client_id, secret): (&str, &str),
    tokens: &Tokens,
    now: i64,
) -> Result<Tokens, SocialError> {
    let v = send(
        http.post(format!("{}/2/oauth2/token", ep.api))
            .basic_auth(client_id, Some(secret))
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", tokens.refresh.as_str()),
                ("client_id", client_id),
            ]),
    )
    .await?;
    tokens_of(&v, now)
}

/// The account that connected (`token` is [`Tokens::to_text`]).
///
/// # Errors
/// See [`SocialError`].
pub async fn accounts(
    http: &reqwest::Client,
    ep: &Endpoints,
    tokens: &Tokens,
) -> Result<Vec<FoundAccount>, SocialError> {
    let v = send(
        http.get(format!("{}/2/users/me", ep.api))
            .bearer_auth(&tokens.access),
    )
    .await?;
    let id = v
        .pointer("/data/id")
        .and_then(Value::as_str)
        .ok_or(SocialError::BadResponse)?;
    let name = v
        .pointer("/data/username")
        .and_then(Value::as_str)
        .map_or_else(|| id.to_owned(), |u| format!("@{u}"));
    Ok(vec![FoundAccount {
        platform: "x".to_owned(),
        external_id: id.to_owned(),
        name,
        token: tokens.to_text(),
    }])
}

/// Publishes a post, with a picture (bytes and content type) when given.
///
/// # Errors
/// See [`SocialError`].
pub async fn publish(
    http: &reqwest::Client,
    ep: &Endpoints,
    access: &str,
    text: &str,
    image: Option<(Vec<u8>, &str)>,
) -> Result<Published, SocialError> {
    let mut post = json!({ "text": text });
    if let Some((bytes, content_type)) = image {
        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name("picture")
            .mime_str(content_type)
            .map_err(|_| SocialError::BadResponse)?;
        let form = reqwest::multipart::Form::new()
            .part("media", part)
            .text("media_category", "tweet_image");
        let v = send(
            http.post(format!("{}/2/media/upload", ep.api))
                .bearer_auth(access)
                .multipart(form),
        )
        .await?;
        let media = v
            .pointer("/data/id")
            .and_then(Value::as_str)
            .ok_or(SocialError::BadResponse)?;
        post["media"] = json!({ "media_ids": [media] });
    }
    let v = send(
        http.post(format!("{}/2/tweets", ep.api))
            .bearer_auth(access)
            .json(&post),
    )
    .await?;
    let id = v
        .pointer("/data/id")
        .and_then(Value::as_str)
        .ok_or(SocialError::BadResponse)?;
    Ok(Published {
        url: Some(format!("https://x.com/i/web/status/{id}")),
        external_id: id.to_owned(),
    })
}

/// A post's likes, replies and reposts.
///
/// # Errors
/// See [`SocialError`].
pub async fn metrics(
    http: &reqwest::Client,
    ep: &Endpoints,
    access: &str,
    post_id: &str,
) -> Result<Metrics, SocialError> {
    let v = send(
        http.get(format!(
            "{}/2/tweets/{post_id}?tweet.fields=public_metrics",
            ep.api
        ))
        .bearer_auth(access),
    )
    .await?;
    let n = |key: &str| {
        v.pointer(&format!("/data/public_metrics/{key}"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    Ok(Metrics {
        likes: n("like_count"),
        comments: n("reply_count"),
        shares: n("retweet_count") + n("quote_count"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_and_tokens() {
        // RFC 7636, appendix B.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let url = auth_url(&Endpoints::live(), "c", "https://d.example/cb", "s", "v");
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("offline.access"));
        let t = Tokens {
            access: "a".into(),
            refresh: "r".into(),
            expires_at: 1000,
        };
        assert_eq!(Tokens::parse(&t.to_text()), Some(t.clone()));
        assert!(t.stale(950));
        assert!(!t.stale(900));
        assert_eq!(error_of(401), SocialError::Reconnect);
    }
}
