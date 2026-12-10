//! `TikTok`: posting a picture or a video to the account that connects
//! (Content Posting API, direct post). `TikTok` fetches the file from
//! Dhabok's signed address, so that address's site must be verified in the
//! `TikTok` app. Access tokens last a day; refresh tokens a year. Until
//! `TikTok` audits the app, posts are visible to the account only.

use serde_json::{Value, json};

use crate::{FoundAccount, Published, SocialError, Tokens};

/// Permissions asked for at consent.
pub const SCOPES: &str = "user.info.basic,video.publish";

/// Where `TikTok` is reached (tests point these at a stand-in).
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// `https://open.tiktokapis.com`
    pub api: String,
    /// `https://www.tiktok.com/v2/auth/authorize/`
    pub authorize: String,
}

impl Endpoints {
    #[must_use]
    pub fn live() -> Self {
        Self {
            api: "https://open.tiktokapis.com".to_owned(),
            authorize: "https://www.tiktok.com/v2/auth/authorize/".to_owned(),
        }
    }
}

/// The consent address.
#[must_use]
pub fn auth_url(ep: &Endpoints, client_key: &str, redirect_uri: &str, state: &str) -> String {
    url::Url::parse_with_params(
        &ep.authorize,
        &[
            ("client_key", client_key),
            ("response_type", "code"),
            ("scope", SCOPES),
            ("redirect_uri", redirect_uri),
            ("state", state),
        ],
    )
    .map(String::from)
    .unwrap_or_default()
}

/// Maps a `TikTok` error (its `error.code`) to a [`SocialError`].
#[must_use]
pub fn error_of(status: u16, body: &str) -> SocialError {
    let code = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/code")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| v.get("error").and_then(Value::as_str).map(str::to_owned))
        })
        .unwrap_or_default();
    match code.as_str() {
        "access_token_invalid" | "invalid_grant" | "token_expired" => SocialError::Reconnect,
        "scope_not_authorized" | "unaudited_client_can_only_post_to_private_accounts" => {
            SocialError::Permission
        }
        "rate_limit_exceeded" | "spam_risk_too_many_posts" => SocialError::RateLimited,
        "url_ownership_unverified" => SocialError::Rejected("site_not_verified".to_owned()),
        _ => match status {
            401 => SocialError::Reconnect,
            403 => SocialError::Permission,
            429 => SocialError::RateLimited,
            s if s >= 500 => SocialError::Unavailable,
            s => SocialError::Rejected(format!("http_{s}")),
        },
    }
}

async fn send(req: reqwest::RequestBuilder) -> Result<Value, SocialError> {
    let res = req.send().await.map_err(|e| {
        tracing::warn!(error = %e, "TikTok request failed");
        SocialError::Unavailable
    })?;
    let status = res.status().as_u16();
    let body = res.text().await.map_err(|_| SocialError::BadResponse)?;
    let v: Value = serde_json::from_str(&body).map_err(|_| SocialError::BadResponse)?;
    let failed_code = v
        .pointer("/error/code")
        .and_then(Value::as_str)
        .is_some_and(|c| c != "ok");
    if !(200..300).contains(&status) || failed_code || v.get("error").is_some_and(Value::is_string)
    {
        return Err(error_of(status, &body));
    }
    Ok(v)
}

fn tokens_of(v: &Value, now: i64) -> Result<(Tokens, Option<String>), SocialError> {
    let access = v.get("access_token").and_then(Value::as_str);
    let refresh = v.get("refresh_token").and_then(Value::as_str);
    let (Some(access), Some(refresh)) = (access, refresh) else {
        return Err(SocialError::BadResponse);
    };
    let expires_in = v
        .get("expires_in")
        .and_then(Value::as_i64)
        .unwrap_or(86_400);
    Ok((
        Tokens {
            access: access.to_owned(),
            refresh: refresh.to_owned(),
            expires_at: now + expires_in,
        },
        v.get("open_id").and_then(Value::as_str).map(str::to_owned),
    ))
}

async fn token(
    http: &reqwest::Client,
    ep: &Endpoints,
    form: &[(&str, &str)],
    now: i64,
) -> Result<(Tokens, Option<String>), SocialError> {
    let v = send(http.post(format!("{}/v2/oauth/token/", ep.api)).form(form)).await?;
    tokens_of(&v, now)
}

/// Turns the consent code into tokens.
///
/// # Errors
/// See [`SocialError`].
pub async fn exchange(
    http: &reqwest::Client,
    ep: &Endpoints,
    (client_key, secret): (&str, &str),
    redirect_uri: &str,
    code: &str,
    now: i64,
) -> Result<Tokens, SocialError> {
    token(
        http,
        ep,
        &[
            ("client_key", client_key),
            ("client_secret", secret),
            ("code", code),
            ("grant_type", "authorization_code"),
            ("redirect_uri", redirect_uri),
        ],
        now,
    )
    .await
    .map(|t| t.0)
}

/// New tokens from the refresh token.
///
/// # Errors
/// See [`SocialError`]; `Reconnect` when `TikTok` refuses it.
pub async fn refresh(
    http: &reqwest::Client,
    ep: &Endpoints,
    (client_key, secret): (&str, &str),
    tokens: &Tokens,
    now: i64,
) -> Result<Tokens, SocialError> {
    token(
        http,
        ep,
        &[
            ("client_key", client_key),
            ("client_secret", secret),
            ("grant_type", "refresh_token"),
            ("refresh_token", tokens.refresh.as_str()),
        ],
        now,
    )
    .await
    .map(|t| t.0)
}

/// The account that connected.
///
/// # Errors
/// See [`SocialError`].
pub async fn accounts(
    http: &reqwest::Client,
    ep: &Endpoints,
    tokens: &Tokens,
) -> Result<Vec<FoundAccount>, SocialError> {
    let v = send(
        http.get(format!(
            "{}/v2/user/info/?fields=open_id,display_name",
            ep.api
        ))
        .bearer_auth(&tokens.access),
    )
    .await?;
    let id = v
        .pointer("/data/user/open_id")
        .and_then(Value::as_str)
        .ok_or(SocialError::BadResponse)?;
    let name = v
        .pointer("/data/user/display_name")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .unwrap_or(id);
    Ok(vec![FoundAccount {
        platform: "tiktok".to_owned(),
        external_id: id.to_owned(),
        name: name.to_owned(),
        token: tokens.to_text(),
    }])
}

/// The most open privacy level the account allows (public when it may).
async fn privacy(
    http: &reqwest::Client,
    ep: &Endpoints,
    access: &str,
) -> Result<String, SocialError> {
    let v = send(
        http.post(format!("{}/v2/post/publish/creator_info/query/", ep.api))
            .bearer_auth(access)
            .json(&json!({})),
    )
    .await?;
    let options: Vec<&str> = v
        .pointer("/data/privacy_level_options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    Ok([
        "PUBLIC_TO_EVERYONE",
        "MUTUAL_FOLLOW_FRIENDS",
        "FOLLOWER_OF_CREATOR",
        "SELF_ONLY",
    ]
    .into_iter()
    .find(|o| options.contains(o))
    .unwrap_or("SELF_ONLY")
    .to_owned())
}

/// Posts a picture or a video (`TikTok` fetches it from `media_url`). The
/// post finishes on `TikTok`'s side; its publish id is kept.
///
/// # Errors
/// See [`SocialError`]; `Rejected("site_not_verified")` when the address's
/// site isn't verified in the `TikTok` app.
pub async fn publish(
    http: &reqwest::Client,
    ep: &Endpoints,
    access: &str,
    text: &str,
    media_url: &str,
    video: bool,
) -> Result<Published, SocialError> {
    let privacy_level = privacy(http, ep, access).await?;
    let title: String = text.chars().take(if video { 2200 } else { 90 }).collect();
    let (url, body) = if video {
        (
            format!("{}/v2/post/publish/video/init/", ep.api),
            json!({
                "post_info": { "title": title, "privacy_level": privacy_level },
                "source_info": { "source": "PULL_FROM_URL", "video_url": media_url }
            }),
        )
    } else {
        (
            format!("{}/v2/post/publish/content/init/", ep.api),
            json!({
                "post_info": {
                    "title": title,
                    "description": text.chars().take(4000).collect::<String>(),
                    "privacy_level": privacy_level
                },
                "source_info": {
                    "source": "PULL_FROM_URL",
                    "photo_images": [media_url],
                    "photo_cover_index": 0
                },
                "post_mode": "DIRECT_POST",
                "media_type": "PHOTO"
            }),
        )
    };
    let v = send(http.post(url).bearer_auth(access).json(&body)).await?;
    let id = v
        .pointer("/data/publish_id")
        .and_then(Value::as_str)
        .ok_or(SocialError::BadResponse)?;
    Ok(Published {
        external_id: id.to_owned(),
        url: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_and_consent() {
        let url = auth_url(&Endpoints::live(), "key", "https://d.example/cb", "s");
        assert!(url.contains("client_key=key"));
        assert!(url.contains("video.publish"));
        assert_eq!(
            error_of(401, r#"{"error":{"code":"access_token_invalid"}}"#),
            SocialError::Reconnect
        );
        assert_eq!(
            error_of(403, r#"{"error":{"code":"url_ownership_unverified"}}"#),
            SocialError::Rejected("site_not_verified".to_owned())
        );
        assert_eq!(error_of(503, "x"), SocialError::Unavailable);
    }
}
