//! `YouTube`: uploading videos to the channel of the Google account that
//! connects (`YouTube` Data API v3), with the platform's Google client.
//! Access tokens last an hour; the refresh token keeps the channel
//! connected. Until Google audits the client, uploads stay private.

use serde_json::{Value, json};

use crate::{FoundAccount, Metrics, Published, SocialError, Tokens};

/// Permissions asked for at consent.
pub const SCOPES: &str = "https://www.googleapis.com/auth/youtube.upload https://www.googleapis.com/auth/youtube.readonly";

/// Where Google is reached (tests point these at a stand-in).
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// `https://www.googleapis.com/youtube/v3`
    pub api: String,
    /// `https://www.googleapis.com/upload/youtube/v3`
    pub upload: String,
    /// `https://oauth2.googleapis.com`
    pub oauth: String,
    /// `https://accounts.google.com/o/oauth2/v2/auth`
    pub authorize: String,
}

impl Endpoints {
    #[must_use]
    pub fn live() -> Self {
        Self {
            api: "https://www.googleapis.com/youtube/v3".to_owned(),
            upload: "https://www.googleapis.com/upload/youtube/v3".to_owned(),
            oauth: "https://oauth2.googleapis.com".to_owned(),
            authorize: "https://accounts.google.com/o/oauth2/v2/auth".to_owned(),
        }
    }
}

/// The consent address (offline access, so a refresh token comes back).
#[must_use]
pub fn auth_url(ep: &Endpoints, client_id: &str, redirect_uri: &str, state: &str) -> String {
    url::Url::parse_with_params(
        &ep.authorize,
        &[
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", redirect_uri),
            ("scope", SCOPES),
            ("state", state),
            ("access_type", "offline"),
            ("prompt", "consent"),
            ("include_granted_scopes", "true"),
        ],
    )
    .map(String::from)
    .unwrap_or_default()
}

/// Maps a Google error to a [`SocialError`].
#[must_use]
pub fn error_of(status: u16, body: &str) -> SocialError {
    if body.contains("invalid_grant") {
        return SocialError::Reconnect;
    }
    if body.contains("quotaExceeded") || body.contains("rateLimitExceeded") {
        return SocialError::RateLimited;
    }
    match status {
        401 => SocialError::Reconnect,
        403 => SocialError::Permission,
        429 => SocialError::RateLimited,
        s if s >= 500 => SocialError::Unavailable,
        s => SocialError::Rejected(format!("http_{s}")),
    }
}

async fn send(
    req: reqwest::RequestBuilder,
) -> Result<(reqwest::header::HeaderMap, Value), SocialError> {
    let res = req.send().await.map_err(|e| {
        tracing::warn!(error = %e, "Google request failed");
        SocialError::Unavailable
    })?;
    let status = res.status().as_u16();
    let headers = res.headers().clone();
    let body = res.text().await.map_err(|_| SocialError::BadResponse)?;
    if !(200..300).contains(&status) {
        return Err(error_of(status, &body));
    }
    let v = if body.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&body).map_err(|_| SocialError::BadResponse)?
    };
    Ok((headers, v))
}

fn tokens_of(v: &Value, now: i64, refresh: Option<&str>) -> Result<Tokens, SocialError> {
    let access = v.get("access_token").and_then(Value::as_str);
    // Google sends the refresh token only the first time; refreshing keeps it.
    let refresh = v.get("refresh_token").and_then(Value::as_str).or(refresh);
    let (Some(access), Some(refresh)) = (access, refresh) else {
        return Err(SocialError::BadResponse);
    };
    let expires_in = v.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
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
    redirect_uri: &str,
    code: &str,
    now: i64,
) -> Result<Tokens, SocialError> {
    let (_, v) = send(http.post(format!("{}/token", ep.oauth)).form(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("client_id", client_id),
        ("client_secret", secret),
    ]))
    .await?;
    tokens_of(&v, now, None)
}

/// A new access token from the refresh token.
///
/// # Errors
/// See [`SocialError`]; `Reconnect` when Google refuses the refresh token.
pub async fn refresh(
    http: &reqwest::Client,
    ep: &Endpoints,
    (client_id, secret): (&str, &str),
    tokens: &Tokens,
    now: i64,
) -> Result<Tokens, SocialError> {
    let (_, v) = send(http.post(format!("{}/token", ep.oauth)).form(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", tokens.refresh.as_str()),
        ("client_id", client_id),
        ("client_secret", secret),
    ]))
    .await?;
    tokens_of(&v, now, Some(&tokens.refresh))
}

/// The channel of the account that connected.
///
/// # Errors
/// See [`SocialError`]; `Rejected("no_channel")` when it has none.
pub async fn accounts(
    http: &reqwest::Client,
    ep: &Endpoints,
    tokens: &Tokens,
) -> Result<Vec<FoundAccount>, SocialError> {
    let (_, v) = send(
        http.get(format!("{}/channels?part=snippet&mine=true", ep.api))
            .bearer_auth(&tokens.access),
    )
    .await?;
    Ok(v.get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let id = c.get("id").and_then(Value::as_str)?;
            let name = c
                .pointer("/snippet/title")
                .and_then(Value::as_str)
                .unwrap_or(id);
            Some(FoundAccount {
                platform: "youtube".to_owned(),
                external_id: id.to_owned(),
                name: name.to_owned(),
                token: tokens.to_text(),
            })
        })
        .collect())
}

/// The title (first line, up to 100 characters) and description (the rest).
#[must_use]
pub fn title_and_description(text: &str) -> (String, String) {
    let text = text.trim();
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let title: String = first
        .trim()
        .chars()
        .filter(|c| *c != '<' && *c != '>')
        .take(100)
        .collect();
    let title = if title.is_empty() {
        "Video".to_owned()
    } else {
        title
    };
    let description = if rest.trim().is_empty() {
        text
    } else {
        rest.trim()
    };
    (
        title,
        description
            .chars()
            .filter(|c| *c != '<' && *c != '>')
            .take(5000)
            .collect(),
    )
}

/// Uploads a video (`bytes`, `video/mp4`) with the text as title and
/// description; public (Google keeps it private until the client is audited).
///
/// # Errors
/// See [`SocialError`].
pub async fn publish(
    http: &reqwest::Client,
    ep: &Endpoints,
    access: &str,
    text: &str,
    video: Vec<u8>,
) -> Result<Published, SocialError> {
    let (title, description) = title_and_description(text);
    let (headers, _) = send(
        http.post(format!(
            "{}/videos?uploadType=resumable&part=snippet,status",
            ep.upload
        ))
        .bearer_auth(access)
        .header("X-Upload-Content-Type", "video/mp4")
        .header("X-Upload-Content-Length", video.len().to_string())
        .json(&json!({
            "snippet": { "title": title, "description": description },
            "status": { "privacyStatus": "public", "selfDeclaredMadeForKids": false }
        })),
    )
    .await?;
    let session = headers
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .ok_or(SocialError::BadResponse)?
        .to_owned();
    let (_, v) = send(
        http.put(&session)
            .bearer_auth(access)
            .header(reqwest::header::CONTENT_TYPE, "video/mp4")
            .body(video),
    )
    .await?;
    let id = v
        .get("id")
        .and_then(Value::as_str)
        .ok_or(SocialError::BadResponse)?;
    Ok(Published {
        url: Some(format!("https://www.youtube.com/watch?v={id}")),
        external_id: id.to_owned(),
    })
}

/// A video's likes and comments (shares aren't shown by the API).
///
/// # Errors
/// See [`SocialError`].
pub async fn metrics(
    http: &reqwest::Client,
    ep: &Endpoints,
    access: &str,
    video_id: &str,
) -> Result<Metrics, SocialError> {
    let (_, v) = send(
        http.get(format!("{}/videos?part=statistics&id={video_id}", ep.api))
            .bearer_auth(access),
    )
    .await?;
    let n = |key: &str| {
        v.pointer(&format!("/items/0/statistics/{key}"))
            .and_then(|x| {
                x.as_str()
                    .and_then(|s| s.parse().ok())
                    .or_else(|| x.as_i64())
            })
            .unwrap_or(0)
    };
    Ok(Metrics {
        likes: n("likeCount"),
        comments: n("commentCount"),
        shares: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_and_consent() {
        assert_eq!(
            title_and_description("Eid sale!\nAll shirts 20% off."),
            ("Eid sale!".to_owned(), "All shirts 20% off.".to_owned())
        );
        assert_eq!(title_and_description("Short <b>one</b>").0, "Short bone/b");
        assert_eq!(title_and_description("").0, "Video");
        let url = auth_url(&Endpoints::live(), "c", "https://d.example/cb", "s");
        assert!(url.contains("access_type=offline"));
        assert_eq!(
            error_of(400, r#"{"error":"invalid_grant"}"#),
            SocialError::Reconnect
        );
        assert_eq!(error_of(403, "quotaExceeded"), SocialError::RateLimited);
    }
}
