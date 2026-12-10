//! LinkedIn: posting as the person who connects (their profile), through
//! LinkedIn's REST API ("Sign In with LinkedIn using OpenID Connect" and
//! "Share on LinkedIn" products). Tokens last 60 days; after that the
//! account must be connected again.

use serde_json::{Value, json};

use crate::{FoundAccount, Published, SocialError};

/// Permissions asked for at consent.
pub const SCOPES: &str = "openid profile w_member_social";

/// The REST API version sent with each call (`YYYYMM`).
pub const VERSION: &str = "202606";

/// Where LinkedIn is reached (tests point these at a stand-in).
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// `https://api.linkedin.com`
    pub api: String,
    /// `https://www.linkedin.com/oauth/v2`
    pub oauth: String,
}

impl Endpoints {
    #[must_use]
    pub fn live() -> Self {
        Self {
            api: "https://api.linkedin.com".to_owned(),
            oauth: "https://www.linkedin.com/oauth/v2".to_owned(),
        }
    }
}

/// The consent address.
#[must_use]
pub fn auth_url(ep: &Endpoints, client_id: &str, redirect_uri: &str, state: &str) -> String {
    url::Url::parse_with_params(
        &format!("{}/authorization", ep.oauth),
        &[
            ("response_type", "code"),
            ("client_id", client_id),
            ("redirect_uri", redirect_uri),
            ("state", state),
            ("scope", SCOPES),
        ],
    )
    .map(String::from)
    .unwrap_or_default()
}

/// Maps a LinkedIn error to a [`SocialError`].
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

async fn send(
    req: reqwest::RequestBuilder,
) -> Result<(reqwest::header::HeaderMap, Value), SocialError> {
    let res = req.send().await.map_err(|e| {
        tracing::warn!(error = %e, "LinkedIn request failed");
        SocialError::Unavailable
    })?;
    let status = res.status().as_u16();
    let headers = res.headers().clone();
    let body = res.text().await.map_err(|_| SocialError::BadResponse)?;
    if !(200..300).contains(&status) {
        return Err(error_of(status));
    }
    let v = if body.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&body).map_err(|_| SocialError::BadResponse)?
    };
    Ok((headers, v))
}

fn rest(
    http: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    token: &str,
) -> reqwest::RequestBuilder {
    http.request(method, url)
        .bearer_auth(token)
        .header("LinkedIn-Version", VERSION)
        .header("X-Restli-Protocol-Version", "2.0.0")
}

/// Turns the consent code into an access token.
///
/// # Errors
/// See [`SocialError`].
pub async fn exchange(
    http: &reqwest::Client,
    ep: &Endpoints,
    (client_id, secret): (&str, &str),
    redirect_uri: &str,
    code: &str,
) -> Result<String, SocialError> {
    let (_, v) = send(http.post(format!("{}/accessToken", ep.oauth)).form(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("client_id", client_id),
        ("client_secret", secret),
    ]))
    .await?;
    v.get("access_token")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or(SocialError::BadResponse)
}

/// The person who connected, as an account to post to.
///
/// # Errors
/// See [`SocialError`].
pub async fn accounts(
    http: &reqwest::Client,
    ep: &Endpoints,
    token: &str,
) -> Result<Vec<FoundAccount>, SocialError> {
    let (_, v) = send(
        http.get(format!("{}/v2/userinfo", ep.api))
            .bearer_auth(token),
    )
    .await?;
    let id = v
        .get("sub")
        .and_then(Value::as_str)
        .ok_or(SocialError::BadResponse)?;
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .unwrap_or(id);
    Ok(vec![FoundAccount {
        platform: "linkedin".to_owned(),
        external_id: id.to_owned(),
        name: name.to_owned(),
        token: token.to_owned(),
    }])
}

/// Publishes a post as the person (`member` is their id), with a picture
/// from `image` (its bytes and content type) when given.
///
/// # Errors
/// See [`SocialError`].
pub async fn publish(
    http: &reqwest::Client,
    ep: &Endpoints,
    member: &str,
    token: &str,
    text: &str,
    image: Option<(Vec<u8>, &str)>,
) -> Result<Published, SocialError> {
    let author = format!("urn:li:person:{member}");
    let mut post = json!({
        "author": author,
        "commentary": text,
        "visibility": "PUBLIC",
        "distribution": {
            "feedDistribution": "MAIN_FEED",
            "targetEntities": [],
            "thirdPartyDistributionChannels": []
        },
        "lifecycleState": "PUBLISHED",
        "isReshareDisabledByAuthor": false
    });
    if let Some((bytes, content_type)) = image {
        let (_, v) = send(
            rest(
                http,
                reqwest::Method::POST,
                &format!("{}/rest/images?action=initializeUpload", ep.api),
                token,
            )
            .json(&json!({ "initializeUploadRequest": { "owner": author } })),
        )
        .await?;
        let upload = v
            .pointer("/value/uploadUrl")
            .and_then(Value::as_str)
            .ok_or(SocialError::BadResponse)?;
        let image_urn = v
            .pointer("/value/image")
            .and_then(Value::as_str)
            .ok_or(SocialError::BadResponse)?
            .to_owned();
        send(
            http.put(upload)
                .bearer_auth(token)
                .header(reqwest::header::CONTENT_TYPE, content_type)
                .body(bytes),
        )
        .await?;
        post["content"] = json!({ "media": { "id": image_urn } });
    }
    let (headers, _) = send(
        rest(
            http,
            reqwest::Method::POST,
            &format!("{}/rest/posts", ep.api),
            token,
        )
        .json(&post),
    )
    .await?;
    let id = headers
        .get("x-restli-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .ok_or(SocialError::BadResponse)?;
    Ok(Published {
        url: Some(format!("https://www.linkedin.com/feed/update/{id}/")),
        external_id: id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consent_address_and_errors() {
        let url = auth_url(&Endpoints::live(), "client", "https://d.example/cb", "st");
        assert!(url.starts_with("https://www.linkedin.com/oauth/v2/authorization?"));
        assert!(url.contains("w_member_social"));
        assert_eq!(error_of(401), SocialError::Reconnect);
        assert_eq!(error_of(429), SocialError::RateLimited);
    }
}
