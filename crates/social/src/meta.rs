//! Facebook Pages and Instagram business accounts, through Meta's Graph API.
//!
//! Connecting: an organization owner consents with Facebook Login; the code
//! becomes a long-lived user token, which lists the Pages they manage with a
//! Page token each (these don't expire) and any Instagram business account
//! linked to a Page (it uses the Page's token).

use serde::Deserialize;
use serde_json::Value;

use crate::{Comment, FoundAccount, Metrics, Published, SocialError};

/// Permissions asked for at consent.
pub const SCOPES: &str = "pages_show_list,pages_read_engagement,pages_manage_posts,pages_manage_engagement,pages_read_user_content,instagram_basic,instagram_content_publish,instagram_manage_comments,business_management";

/// Where Meta is reached (tests point these at a stand-in).
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// `https://graph.facebook.com/v21.0`
    pub graph: String,
    /// `https://www.facebook.com/v21.0/dialog/oauth`
    pub dialog: String,
}

impl Endpoints {
    #[must_use]
    pub fn live() -> Self {
        Self {
            graph: "https://graph.facebook.com/v21.0".to_owned(),
            dialog: "https://www.facebook.com/v21.0/dialog/oauth".to_owned(),
        }
    }
}

/// The consent address.
#[must_use]
pub fn auth_url(ep: &Endpoints, app_id: &str, redirect_uri: &str, state: &str) -> String {
    url::Url::parse_with_params(
        &ep.dialog,
        &[
            ("client_id", app_id),
            ("redirect_uri", redirect_uri),
            ("state", state),
            ("response_type", "code"),
            ("scope", SCOPES),
        ],
    )
    .map(String::from)
    .unwrap_or_default()
}

#[derive(Deserialize)]
struct GraphError {
    #[serde(default)]
    code: i64,
}

#[derive(Deserialize)]
struct GraphErrorBody {
    error: Option<GraphError>,
}

/// Maps a Graph API error to a [`SocialError`].
#[must_use]
pub fn error_of(status: u16, body: &str) -> SocialError {
    let code = serde_json::from_str::<GraphErrorBody>(body)
        .ok()
        .and_then(|b| b.error)
        .map_or(0, |e| e.code);
    match code {
        190 | 102 => SocialError::Reconnect,
        4 | 17 | 32 | 613 | 80001 | 80002 => SocialError::RateLimited,
        10 | 200..=299 => SocialError::Permission,
        _ if status == 401 => SocialError::Reconnect,
        _ if status == 429 => SocialError::RateLimited,
        _ if status >= 500 => SocialError::Unavailable,
        0 => SocialError::Rejected(format!("http_{status}")),
        c => SocialError::Rejected(c.to_string()),
    }
}

async fn read(res: Result<reqwest::Response, reqwest::Error>) -> Result<Value, SocialError> {
    let res = res.map_err(|e| {
        tracing::warn!(error = %e, "Meta request failed");
        SocialError::Unavailable
    })?;
    let status = res.status().as_u16();
    let body = res.text().await.map_err(|_| SocialError::BadResponse)?;
    if !(200..300).contains(&status) {
        return Err(error_of(status, &body));
    }
    serde_json::from_str(&body).map_err(|_| SocialError::BadResponse)
}

async fn get(http: &reqwest::Client, url: &str, token: &str) -> Result<Value, SocialError> {
    read(http.get(url).bearer_auth(token).send().await).await
}

async fn post(
    http: &reqwest::Client,
    url: &str,
    token: &str,
    form: &[(&str, &str)],
) -> Result<Value, SocialError> {
    read(http.post(url).bearer_auth(token).form(form).send().await).await
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn id_of(v: &Value) -> Result<String, SocialError> {
    text(v, "id").ok_or(SocialError::BadResponse)
}

/// Turns the consent code into a long-lived user token.
///
/// # Errors
/// See [`SocialError`].
pub async fn exchange(
    http: &reqwest::Client,
    ep: &Endpoints,
    (app_id, secret): (&str, &str),
    redirect_uri: &str,
    code: &str,
) -> Result<String, SocialError> {
    let url = format!("{}/oauth/access_token", ep.graph);
    let with = |pairs: &[(&str, &str)]| {
        url::Url::parse_with_params(&url, pairs).map_err(|_| SocialError::BadResponse)
    };
    let short = read(
        http.get(with(&[
            ("client_id", app_id),
            ("client_secret", secret),
            ("redirect_uri", redirect_uri),
            ("code", code),
        ])?)
        .send()
        .await,
    )
    .await?;
    let short = text(&short, "access_token").ok_or(SocialError::BadResponse)?;
    let long = read(
        http.get(with(&[
            ("grant_type", "fb_exchange_token"),
            ("client_id", app_id),
            ("client_secret", secret),
            ("fb_exchange_token", &short),
        ])?)
        .send()
        .await,
    )
    .await?;
    text(&long, "access_token").ok_or(SocialError::BadResponse)
}

/// Pages the person manages, and the Instagram accounts linked to them.
///
/// # Errors
/// See [`SocialError`].
pub async fn accounts(
    http: &reqwest::Client,
    ep: &Endpoints,
    user_token: &str,
) -> Result<Vec<FoundAccount>, SocialError> {
    let v = get(
        http,
        &format!(
            "{}/me/accounts?fields=id,name,access_token,instagram_business_account%7Bid,username%7D&limit=100",
            ep.graph
        ),
        user_token,
    )
    .await?;
    let mut out = Vec::new();
    for page in v
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let (Some(id), Some(name), Some(token)) = (
            text(page, "id"),
            text(page, "name"),
            text(page, "access_token"),
        ) else {
            continue;
        };
        if let Some(ig) = page.get("instagram_business_account")
            && let Some(ig_id) = text(ig, "id")
        {
            out.push(FoundAccount {
                platform: "instagram".to_owned(),
                external_id: ig_id,
                name: text(ig, "username").map_or_else(|| name.clone(), |u| format!("@{u}")),
                token: token.clone(),
            });
        }
        out.push(FoundAccount {
            platform: "facebook".to_owned(),
            external_id: id,
            name,
            token,
        });
    }
    Ok(out)
}

/// Publishes a post. `image_url` must be reachable by Meta; Instagram needs one.
///
/// # Errors
/// See [`SocialError`].
pub async fn publish(
    http: &reqwest::Client,
    ep: &Endpoints,
    platform: &str,
    account_id: &str,
    token: &str,
    text_body: &str,
    image_url: Option<&str>,
) -> Result<Published, SocialError> {
    match (platform, image_url) {
        ("facebook", None) => {
            let v = post(
                http,
                &format!("{}/{account_id}/feed", ep.graph),
                token,
                &[("message", text_body)],
            )
            .await?;
            let id = id_of(&v)?;
            Ok(Published {
                url: Some(format!("https://www.facebook.com/{id}")),
                external_id: id,
            })
        }
        ("facebook", Some(image)) => {
            let v = post(
                http,
                &format!("{}/{account_id}/photos", ep.graph),
                token,
                &[("url", image), ("caption", text_body)],
            )
            .await?;
            let id = text(&v, "post_id").map_or_else(|| id_of(&v), Ok)?;
            Ok(Published {
                url: Some(format!("https://www.facebook.com/{id}")),
                external_id: id,
            })
        }
        ("instagram", None) => Err(SocialError::NeedsPicture),
        ("instagram", Some(image)) => {
            let container = post(
                http,
                &format!("{}/{account_id}/media", ep.graph),
                token,
                &[("image_url", image), ("caption", text_body)],
            )
            .await?;
            let creation = id_of(&container)?;
            let done = post(
                http,
                &format!("{}/{account_id}/media_publish", ep.graph),
                token,
                &[("creation_id", &creation)],
            )
            .await?;
            let id = id_of(&done)?;
            let url = get(http, &format!("{}/{id}?fields=permalink", ep.graph), token)
                .await
                .ok()
                .and_then(|v| text(&v, "permalink"));
            Ok(Published {
                external_id: id,
                url,
            })
        }
        _ => Err(SocialError::Rejected("platform".to_owned())),
    }
}

fn count(v: &Value, path: &[&str]) -> i64 {
    path.iter()
        .try_fold(v, |v, k| v.get(*k))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

/// A post's likes, comments and shares.
///
/// # Errors
/// See [`SocialError`].
pub async fn metrics(
    http: &reqwest::Client,
    ep: &Endpoints,
    platform: &str,
    post_id: &str,
    token: &str,
) -> Result<Metrics, SocialError> {
    if platform == "instagram" {
        let v = get(
            http,
            &format!("{}/{post_id}?fields=like_count,comments_count", ep.graph),
            token,
        )
        .await?;
        return Ok(Metrics {
            likes: count(&v, &["like_count"]),
            comments: count(&v, &["comments_count"]),
            shares: 0,
        });
    }
    let v = get(
        http,
        &format!(
            "{}/{post_id}?fields=shares,reactions.summary(total_count).limit(0),comments.summary(total_count).limit(0)",
            ep.graph
        ),
        token,
    )
    .await?;
    Ok(Metrics {
        likes: count(&v, &["reactions", "summary", "total_count"]),
        comments: count(&v, &["comments", "summary", "total_count"]),
        shares: count(&v, &["shares", "count"]),
    })
}

/// The latest comments on a post (up to 50).
///
/// # Errors
/// See [`SocialError`].
pub async fn comments(
    http: &reqwest::Client,
    ep: &Endpoints,
    platform: &str,
    post_id: &str,
    token: &str,
) -> Result<Vec<Comment>, SocialError> {
    let url = if platform == "instagram" {
        format!(
            "{}/{post_id}/comments?fields=id,text,username,timestamp&limit=50",
            ep.graph
        )
    } else {
        format!(
            "{}/{post_id}/comments?fields=id,message,from%7Bname%7D,created_time&order=reverse_chronological&limit=50",
            ep.graph
        )
    };
    let v = get(http, &url, token).await?;
    Ok(v.get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(Comment {
                external_id: text(c, "id")?,
                author: text(c, "username")
                    .or_else(|| c.get("from").and_then(|f| text(f, "name")))
                    .unwrap_or_default(),
                text: text(c, "text").or_else(|| text(c, "message"))?,
                posted_at: text(c, "timestamp").or_else(|| text(c, "created_time")),
            })
        })
        .collect())
}

/// Replies to a comment; returns the reply's id.
///
/// # Errors
/// See [`SocialError`].
pub async fn reply(
    http: &reqwest::Client,
    ep: &Endpoints,
    platform: &str,
    comment_id: &str,
    token: &str,
    message: &str,
) -> Result<String, SocialError> {
    let edge = if platform == "instagram" {
        "replies"
    } else {
        "comments"
    };
    let v = post(
        http,
        &format!("{}/{comment_id}/{edge}", ep.graph),
        token,
        &[("message", message)],
    )
    .await?;
    id_of(&v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_consent_address() {
        let u = auth_url(&Endpoints::live(), "123", "https://dhabok.com/cb", "st");
        assert!(u.starts_with("https://www.facebook.com/v21.0/dialog/oauth?client_id=123&redirect_uri=https%3A%2F%2Fdhabok.com%2Fcb&state=st"));
        assert!(u.contains("instagram_content_publish"));
    }

    #[test]
    fn maps_errors() {
        assert_eq!(
            error_of(400, r#"{"error":{"code":190}}"#),
            SocialError::Reconnect
        );
        assert_eq!(
            error_of(400, r#"{"error":{"code":4}}"#),
            SocialError::RateLimited
        );
        assert_eq!(
            error_of(403, r#"{"error":{"code":200}}"#),
            SocialError::Permission
        );
        assert_eq!(
            error_of(400, r#"{"error":{"code":100}}"#),
            SocialError::Rejected("100".into())
        );
        assert_eq!(error_of(503, ""), SocialError::Unavailable);
    }
}
