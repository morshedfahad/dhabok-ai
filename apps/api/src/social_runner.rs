//! Social media work for the worker: publishing due posts and refreshing
//! results and comments. Also the signed, short-lived address a platform
//! fetches a post's picture from (pictures are otherwise private).

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use infrastructure::crypto::SecretBox;
use serde_json::json;
use social::SocialError;
use sqlx::PgPool;
use tenancy::social::{self as store, Outcome};
use time::OffsetDateTime;
use uuid::Uuid;

const LINK_CONTEXT: &str = "social_media_link";
/// How long a picture address works, in seconds.
pub const LINK_SECONDS: i64 = 3_600;
/// Most posts published in one pass.
const PER_PASS: usize = 5;

/// What the social work needs.
#[derive(Clone, Copy)]
pub struct SocialEnv<'a> {
    pub pool: &'a PgPool,
    /// For the platforms' app keys (refreshing X tokens).
    pub admin_pool: &'a PgPool,
    pub secrets: &'a SecretBox,
    pub http: &'a ai::HttpClient,
    pub endpoints: &'a social::Endpoints,
    /// The site's public address (`https://dhabok.com`).
    pub public_url: &'a str,
}

/// A signed address for a picture, good for [`LINK_SECONDS`].
#[must_use]
pub fn media_link(secrets: &SecretBox, public_url: &str, media_id: Uuid) -> Option<String> {
    let expires = OffsetDateTime::now_utc().unix_timestamp() + LINK_SECONDS;
    let sealed = secrets
        .seal(format!("{media_id}|{expires}").as_bytes(), LINK_CONTEXT)
        .ok()?;
    Some(format!(
        "{}/api/v1/public/social-media/{}",
        public_url.trim_end_matches('/'),
        URL_SAFE_NO_PAD.encode(sealed)
    ))
}

/// The picture a signed address is for, while it is still good.
#[must_use]
pub fn open_media_link(secrets: &SecretBox, token: &str) -> Option<Uuid> {
    let bytes = URL_SAFE_NO_PAD.decode(token).ok()?;
    let opened = String::from_utf8(secrets.open(&bytes, LINK_CONTEXT).ok()?).ok()?;
    let (id, expires) = opened.split_once('|')?;
    let expires: i64 = expires.parse().ok()?;
    (expires >= OffsetDateTime::now_utc().unix_timestamp())
        .then(|| id.parse().ok())
        .flatten()
}

fn open_token(
    env: SocialEnv<'_>,
    tenant: Uuid,
    platform: &str,
    account: &str,
    sealed: &[u8],
) -> Option<String> {
    env.secrets
        .open(sealed, &store::token_context(tenant, platform, account))
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
}

/// Sends up to a few answers to Facebook, Instagram and WhatsApp
/// conversations; returns how many were tried.
pub async fn send_pass(env: SocialEnv<'_>) -> usize {
    use tenancy::customer_chat::{Sent, claim_answer, finish_answer};
    let mut tried = 0;
    while tried < PER_PASS * 4 {
        let due = match claim_answer(env.pool, 60).await {
            Ok(Some(d)) => d,
            Ok(None) => break,
            Err(e) => {
                tracing::warn!(error = %e, "claiming an answer to send failed");
                break;
            }
        };
        tried += 1;
        let outcome = match &due.account {
            None => Err(SocialError::Rejected("account_removed".to_owned())),
            Some((platform, external, sealed)) => {
                match open_token(env, due.tenant_id, platform, external, sealed) {
                    None => Err(SocialError::Reconnect),
                    Some(token) => {
                        social::meta::send_message(
                            env.http,
                            &env.endpoints.meta,
                            (platform, external),
                            &token,
                            &due.recipient,
                            &due.body,
                        )
                        .await
                    }
                }
            }
        };
        let code;
        let record = match &outcome {
            Ok(id) => Sent::Sent(id),
            Err(e) if e.retryable() && due.attempts < 5 => Sent::Retry(e.code()),
            Err(e) => {
                code = match e {
                    SocialError::Rejected(c) if c == "outside_window" || c == "account_removed" => {
                        c.as_str()
                    }
                    other => other.code(),
                };
                Sent::Failed {
                    code,
                    reconnect: *e == SocialError::Reconnect,
                }
            }
        };
        if let Err(e) = finish_answer(env.pool, due.outbox_id, &record).await {
            tracing::error!(error = %e, outbox = %due.outbox_id, "recording a sent answer failed");
        }
    }
    tried
}

/// Reasons a post failed that the site explains.
const POST_REASONS: &[&str] = &[
    "video_required",
    "needs_jpeg",
    "site_not_verified",
    "app_off",
];

/// Publishes up to a few due posts; returns how many were tried.
pub async fn publish_pass(env: SocialEnv<'_>) -> usize {
    let mut tried = 0;
    while tried < PER_PASS {
        let due = match store::claim(env.pool, 120).await {
            Ok(Some(d)) => d,
            Ok(None) => break,
            Err(e) => {
                tracing::warn!(error = %e, "claiming a social post failed");
                break;
            }
        };
        tried += 1;
        let outcome = publish_one(env, &due).await;
        let record = match &outcome {
            Ok(p) => Outcome::Published {
                external_id: &p.external_id,
                url: p.url.as_deref(),
            },
            Err(e) if e.retryable() && due.attempts < 3 => Outcome::Retry(e.code()),
            Err(e) => Outcome::Failed {
                code: match e {
                    SocialError::Rejected(c) if POST_REASONS.contains(&c.as_str()) => c.as_str(),
                    other => other.code(),
                },
                reconnect: *e == SocialError::Reconnect,
            },
        };
        if let Err(e) = store::finish(env.pool, due.post_id, &record).await {
            tracing::error!(error = %e, post = %due.post_id, "recording a social post failed");
        }
    }
    tried
}

async fn publish_one(
    env: SocialEnv<'_>,
    due: &store::DuePost,
) -> Result<social::Published, SocialError> {
    let token = open_token(
        env,
        due.tenant_id,
        &due.platform,
        &due.external_account,
        &due.token_sealed,
    )
    .ok_or(SocialError::Reconnect)?;
    let image = match due.media_id {
        Some(m) => {
            Some(media_link(env.secrets, env.public_url, m).ok_or(SocialError::BadResponse)?)
        }
        None => None,
    };
    match due.platform.as_str() {
        "facebook" | "instagram" => {
            social::meta::publish(
                env.http,
                &env.endpoints.meta,
                &due.platform,
                &due.external_account,
                &token,
                &due.body,
                image.as_deref(),
            )
            .await
        }
        "linkedin" => {
            let picture = match due.media_id {
                Some(m) => Some(picture(env, m).await?),
                None => None,
            };
            social::linkedin::publish(
                env.http,
                &env.endpoints.linkedin,
                &due.external_account,
                &token,
                &due.body,
                picture.as_ref().map(|(b, t)| (b.clone(), t.as_str())),
            )
            .await
        }
        "x" => {
            let access = fresh_access(
                env,
                "x",
                due.tenant_id,
                due.account_id,
                &due.external_account,
            )
            .await?;
            let picture = match due.media_id {
                Some(m) => Some(picture(env, m).await?),
                None => None,
            };
            social::x::publish(
                env.http,
                &env.endpoints.x,
                &access,
                &due.body,
                picture.as_ref().map(|(b, t)| (b.clone(), t.as_str())),
            )
            .await
        }
        "youtube" => {
            let access = fresh_access(
                env,
                "youtube",
                due.tenant_id,
                due.account_id,
                &due.external_account,
            )
            .await?;
            let Some(m) = due.media_id else {
                return Err(SocialError::Rejected("video_required".to_owned()));
            };
            let (bytes, kind) = picture(env, m).await?;
            if kind != "video/mp4" {
                return Err(SocialError::Rejected("video_required".to_owned()));
            }
            social::youtube::publish(env.http, &env.endpoints.youtube, &access, &due.body, bytes)
                .await
        }
        "tiktok" => {
            let access = fresh_access(
                env,
                "tiktok",
                due.tenant_id,
                due.account_id,
                &due.external_account,
            )
            .await?;
            let Some(m) = due.media_id else {
                return Err(SocialError::NeedsPicture);
            };
            let kind = store::media_object(env.pool, m)
                .await
                .ok()
                .flatten()
                .map(|(_, kind)| kind)
                .ok_or(SocialError::BadResponse)?;
            // TikTok takes JPEG pictures (not PNG) and MP4 videos.
            if kind == "image/png" {
                return Err(SocialError::Rejected("needs_jpeg".to_owned()));
            }
            let link =
                media_link(env.secrets, env.public_url, m).ok_or(SocialError::BadResponse)?;
            social::tiktok::publish(
                env.http,
                &env.endpoints.tiktok,
                &access,
                &due.body,
                &link,
                kind == "video/mp4",
            )
            .await
        }
        _ => Err(SocialError::Rejected("platform_not_ready".to_owned())),
    }
}

/// A post's picture or video, through its signed address (the worker has
/// no storage).
async fn picture(env: SocialEnv<'_>, media_id: Uuid) -> Result<(Vec<u8>, String), SocialError> {
    let link = media_link(env.secrets, env.public_url, media_id).ok_or(SocialError::BadResponse)?;
    let res = env
        .http
        .get(&link)
        .send()
        .await
        .map_err(|_| SocialError::Unavailable)?;
    if !res.status().is_success() {
        return Err(SocialError::Unavailable);
    }
    let kind = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .filter(|t| matches!(*t, "image/png" | "image/jpeg" | "video/mp4"))
        .unwrap_or("image/jpeg")
        .to_owned();
    let bytes = res.bytes().await.map_err(|_| SocialError::Unavailable)?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err(SocialError::BadResponse);
    }
    Ok((bytes.to_vec(), kind))
}

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

/// A working access token for X, `YouTube` or `TikTok`: refreshed (and kept)
/// when it is about to end, one refresh at a time per account.
async fn fresh_access(
    env: SocialEnv<'_>,
    platform: &str,
    tenant: Uuid,
    account_id: Uuid,
    external: &str,
) -> Result<String, SocialError> {
    let unavailable = |e: sqlx::Error| {
        tracing::warn!(error = %e, "reading a social token failed");
        SocialError::Unavailable
    };
    let mut tx = env.pool.begin().await.map_err(unavailable)?;
    let sealed = store::lock_token(&mut tx, account_id)
        .await
        .map_err(unavailable)?
        .ok_or(SocialError::Reconnect)?;
    let tokens = open_token(env, tenant, platform, external, &sealed)
        .and_then(|t| social::Tokens::parse(&t))
        .ok_or(SocialError::Reconnect)?;
    if !tokens.stale(now()) {
        return Ok(tokens.access);
    }
    // YouTube uses the platform's Google client.
    let app = if platform == "youtube" {
        "google"
    } else {
        platform
    };
    let client = {
        let mut conn = env.admin_pool.acquire().await.map_err(unavailable)?;
        admin::social::runtime(&mut conn, env.secrets, app)
            .await
            .map_err(|_| SocialError::Unavailable)?
    }
    .ok_or_else(|| SocialError::Rejected("app_off".to_owned()))?;
    let client = (client.0.as_str(), client.1.as_str());
    let fresh = match platform {
        "x" => social::x::refresh(env.http, &env.endpoints.x, client, &tokens, now()).await?,
        "youtube" => {
            social::youtube::refresh(env.http, &env.endpoints.youtube, client, &tokens, now())
                .await?
        }
        "tiktok" => {
            social::tiktok::refresh(env.http, &env.endpoints.tiktok, client, &tokens, now()).await?
        }
        _ => return Err(SocialError::Reconnect),
    };
    let resealed = env
        .secrets
        .seal(
            fresh.to_text().as_bytes(),
            &store::token_context(tenant, platform, external),
        )
        .map_err(|_| SocialError::BadResponse)?;
    store::set_token(&mut tx, account_id, &resealed)
        .await
        .map_err(unavailable)?;
    tx.commit().await.map_err(unavailable)?;
    Ok(fresh.access)
}

/// Refreshes results and comments of recent posts; returns new comments.
pub async fn sync_pass(env: SocialEnv<'_>) -> i32 {
    let posts = match store::to_sync(env.pool, 30).await {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(error = %e, "listing social posts to refresh failed");
            return 0;
        }
    };
    let mut new = 0;
    for p in posts {
        if matches!(p.platform.as_str(), "x" | "youtube") {
            let metrics = match fresh_access(
                env,
                &p.platform,
                p.tenant_id,
                p.account_id,
                &p.account_external,
            )
            .await
            {
                Ok(access) if p.platform == "youtube" => {
                    social::youtube::metrics(
                        env.http,
                        &env.endpoints.youtube,
                        &access,
                        &p.external_id,
                    )
                    .await
                }
                Ok(access) => {
                    social::x::metrics(env.http, &env.endpoints.x, &access, &p.external_id).await
                }
                Err(e) => Err(e),
            };
            match metrics {
                Ok(m) => {
                    if let Err(e) = store::store_results(
                        env.pool,
                        p.post_id,
                        (m.likes, m.comments, m.shares),
                        &json!([]),
                    )
                    .await
                    {
                        tracing::warn!(error = %e, "storing social results failed");
                    }
                }
                Err(SocialError::Reconnect) => {
                    if let Err(e) = store::needs_reconnect(env.pool, p.account_id).await {
                        tracing::warn!(error = %e, "marking a social account failed");
                    }
                }
                Err(_) => {}
            }
            continue;
        }
        if !matches!(p.platform.as_str(), "facebook" | "instagram") {
            continue;
        }
        let Some(token) = open_token(
            env,
            p.tenant_id,
            &p.platform,
            &p.account_external,
            &p.token_sealed,
        ) else {
            continue;
        };
        let metrics = social::meta::metrics(
            env.http,
            &env.endpoints.meta,
            &p.platform,
            &p.external_id,
            &token,
        )
        .await;
        let comments = social::meta::comments(
            env.http,
            &env.endpoints.meta,
            &p.platform,
            &p.external_id,
            &token,
        )
        .await;
        if matches!(metrics, Err(SocialError::Reconnect))
            || matches!(comments, Err(SocialError::Reconnect))
        {
            if let Err(e) = store::needs_reconnect(env.pool, p.account_id).await {
                tracing::warn!(error = %e, "marking a social account failed");
            }
            continue;
        }
        let m = metrics.unwrap_or_default();
        let list = comments.unwrap_or_default();
        let fresh = json!(list
            .iter()
            .map(|c| json!({ "external_id": c.external_id, "author": c.author, "text": c.text, "posted_at": c.posted_at }))
            .collect::<Vec<_>>());
        match store::store_results(env.pool, p.post_id, (m.likes, m.comments, m.shares), &fresh)
            .await
        {
            Ok(n) => new += n,
            Err(e) => tracing::warn!(error = %e, "storing social results failed"),
        }
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_picture_links() {
        let secrets = SecretBox::from_key_text(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )
        .unwrap_or_else(|_| panic!("key"));
        let id = Uuid::now_v7();
        let link = media_link(&secrets, "https://dhabok.com/", id).unwrap_or_default();
        let token = link.rsplit('/').next().unwrap_or_default();
        assert!(link.starts_with("https://dhabok.com/api/v1/public/social-media/"));
        assert_eq!(open_media_link(&secrets, token), Some(id));
        assert_eq!(open_media_link(&secrets, "nonsense"), None);
    }
}
