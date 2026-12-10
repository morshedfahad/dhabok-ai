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
    pub secrets: &'a SecretBox,
    pub http: &'a ai::HttpClient,
    pub meta: &'a social::meta::Endpoints,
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
                            env.meta,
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
                code: e.code(),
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
                env.meta,
                &due.platform,
                &due.external_account,
                &token,
                &due.body,
                image.as_deref(),
            )
            .await
        }
        _ => Err(SocialError::Rejected("platform_not_ready".to_owned())),
    }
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
        let metrics =
            social::meta::metrics(env.http, env.meta, &p.platform, &p.external_id, &token).await;
        let comments =
            social::meta::comments(env.http, env.meta, &p.platform, &p.external_id, &token).await;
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
