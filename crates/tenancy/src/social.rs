//! Social media (module `social`): accounts an organization connected,
//! posts to them, comments and replies.
//!
//! Who may do what (any workspace role giving it counts):
//! - `social.read`: see accounts, posts, results and comments;
//! - `social.post`: write posts and replies (they wait for approval unless
//!   the account posts automatically);
//! - `social.publish`: approve, connect and set up accounts.
//!
//! Posts go out from the worker ([`crate::social`] only stores them); a
//! reply is sent by the API as soon as it may go.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::{Access, Permission};
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::modules::{keys, require_module};
use crate::tenants::require_member;

/// What the caller may do.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct SocialRights {
    pub read: bool,
    pub post: bool,
    pub publish: bool,
}

fn rights(access: &Access) -> SocialRights {
    let has = |p| access.workspaces_with(p).is_none_or(|ws| !ws.is_empty());
    SocialRights {
        read: has(Permission::SocialRead),
        post: has(Permission::SocialPost),
        publish: has(Permission::SocialPublish),
    }
}

async fn open(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<(Transaction<'static, Postgres>, SocialRights), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    require_module(&mut tx, tenant_id, keys::SOCIAL).await?;
    let r = rights(&access);
    if !r.read {
        return Err(TenancyError::Forbidden);
    }
    Ok((tx, r))
}

/// The sealing context of an account's token.
#[must_use]
pub fn token_context(tenant_id: Uuid, platform: &str, external_id: &str) -> String {
    format!("social_token:{tenant_id}:{platform}:{external_id}")
}

/// A connected account.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AccountView {
    pub id: Uuid,
    /// `facebook`, `instagram`, …
    pub platform: String,
    pub name: String,
    /// `ok`, or `reconnect` when the platform refused its token.
    pub status: String,
    /// Posts and replies go out without approval.
    pub auto_post: bool,
    /// The chat box that answers its messages (Facebook, Instagram, WhatsApp).
    pub chat_widget_id: Option<Uuid>,
    pub connected_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// A chat box that can answer an account's messages.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ChatBoxRef {
    pub id: Uuid,
    pub name: String,
}

/// The Social page's top.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct SocialOverview {
    pub rights: SocialRights,
    pub accounts: Vec<AccountView>,
    /// Chat boxes (switched on) that can answer messages.
    pub chat_boxes: Vec<ChatBoxRef>,
    /// Posts and replies waiting for approval.
    pub waiting_posts: i64,
    pub waiting_replies: i64,
}

async fn accounts(
    tx: &mut Transaction<'static, Postgres>,
) -> Result<Vec<AccountView>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT a.id, a.platform, a.name, a.status, a.auto_post, u.display_name, a.created_at,
                a.chat_widget_id
           FROM social_accounts a LEFT JOIN users u ON u.id = a.connected_by
          ORDER BY a.platform, a.name",
    )
    .fetch_all(&mut **tx)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(AccountView {
                id: r.try_get(0)?,
                platform: r.try_get(1)?,
                name: r.try_get(2)?,
                status: r.try_get(3)?,
                auto_post: r.try_get(4)?,
                chat_widget_id: r.try_get(7)?,
                connected_by_name: r.try_get(5)?,
                created_at: r.try_get(6)?,
            })
        })
        .collect()
}

/// Accounts, what the caller may do, and what waits.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; `Forbidden`; database errors.
pub async fn overview(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<SocialOverview, TenancyError> {
    let (mut tx, rights) = open(pool, actor, tenant_id).await?;
    let accounts = accounts(&mut tx).await?;
    let chat_boxes = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM chat_widgets WHERE enabled ORDER BY name",
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|(id, name)| ChatBoxRef { id, name })
    .collect();
    let (waiting_posts, waiting_replies): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM social_posts WHERE status = 'pending'),
                (SELECT count(*) FROM social_comments WHERE reply_status = 'pending')",
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(SocialOverview {
        rights,
        accounts,
        chat_boxes,
        waiting_posts,
        waiting_replies,
    })
}

/// Refuses unless the caller may connect accounts (`social.publish`).
///
/// # Errors
/// As [`overview`].
pub async fn require_publish(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<(), TenancyError> {
    let (tx, r) = open(pool, actor, tenant_id).await?;
    tx.commit().await?;
    if r.publish {
        Ok(())
    } else {
        Err(TenancyError::Forbidden)
    }
}

/// An account found at the platform, with its token sealed under
/// [`token_context`].
pub struct NewAccount<'a> {
    pub platform: &'a str,
    pub external_id: &'a str,
    pub name: &'a str,
    pub token_sealed: Vec<u8>,
}

/// Saves connected accounts: new ones are added, known ones get the new
/// token and are marked working again. Returns how many.
///
/// # Errors
/// As [`require_publish`]; database errors.
pub async fn save_accounts(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    found: &[NewAccount<'_>],
    meta: &RequestMeta,
) -> Result<usize, TenancyError> {
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    if !r.publish {
        return Err(TenancyError::Forbidden);
    }
    for a in found {
        let name: String = a.name.chars().take(200).collect();
        sqlx::query(
            "INSERT INTO social_accounts (id, tenant_id, platform, external_id, name, token_sealed, connected_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (tenant_id, platform, external_id) DO UPDATE
                SET name = EXCLUDED.name, token_sealed = EXCLUDED.token_sealed, status = 'ok',
                    connected_by = EXCLUDED.connected_by, updated_at = now()",
        )
        .bind(Uuid::now_v7())
        .bind(tenant_id)
        .bind(a.platform)
        .bind(a.external_id)
        .bind(if name.is_empty() { a.external_id.to_owned() } else { name })
        .bind(&a.token_sealed)
        .bind(actor)
        .execute(&mut *tx)
        .await?;
    }
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "social.accounts.connected",
            target_type: "social_account",
            target_id: None,
            metadata: json!({ "accounts": found.iter().map(|a| json!({ "platform": a.platform, "name": a.name })).collect::<Vec<_>>() }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(found.len())
}

/// Changes an account's settings.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct AccountUpdate {
    /// Posts and replies go out without approval (unchanged when left out).
    #[serde(default)]
    pub auto_post: Option<bool>,
    /// The chat box that answers its messages; `null` stops taking them in
    /// (unchanged when left out).
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<Uuid>)]
    pub chat_widget_id: Option<Option<Uuid>>,
}

/// A field that was sent, even as `null`.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<Uuid>>, D::Error> {
    Option::<Uuid>::deserialize(d).map(Some)
}

/// Switches automatic posting for an account. Needs `social.publish`.
///
/// # Errors
/// As [`require_publish`]; `NotFound`; database errors.
pub async fn update_account(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    account_id: Uuid,
    input: &AccountUpdate,
    meta: &RequestMeta,
) -> Result<(), TenancyError> {
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    if !r.publish {
        return Err(TenancyError::Forbidden);
    }
    let platform: Option<String> =
        sqlx::query_scalar("SELECT platform FROM social_accounts WHERE id = $1")
            .bind(account_id)
            .fetch_optional(&mut *tx)
            .await?;
    let platform = platform.ok_or(TenancyError::NotFound)?;
    if let Some(Some(widget)) = input.chat_widget_id {
        let known: Option<bool> = sqlx::query_scalar("SELECT true FROM chat_widgets WHERE id = $1")
            .bind(widget)
            .fetch_optional(&mut *tx)
            .await?;
        if known.is_none() || !matches!(platform.as_str(), "facebook" | "instagram" | "whatsapp") {
            return Err(TenancyError::field("chat_widget_id", "invalid"));
        }
    }
    let name: String = sqlx::query_scalar(
        "UPDATE social_accounts
            SET auto_post = coalesce($2, auto_post),
                chat_widget_id = CASE WHEN $3 THEN $4 ELSE chat_widget_id END,
                updated_at = now()
          WHERE id = $1 RETURNING name",
    )
    .bind(account_id)
    .bind(input.auto_post)
    .bind(input.chat_widget_id.is_some())
    .bind(input.chat_widget_id.flatten())
    .fetch_one(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "social.account.updated",
            target_type: "social_account",
            target_id: Some(account_id.to_string()),
            metadata: json!({ "name": name, "auto_post": input.auto_post, "chat_widget_id": input.chat_widget_id }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Removes an account with its posts. Needs `social.publish`.
///
/// # Errors
/// As [`update_account`].
pub async fn remove_account(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    account_id: Uuid,
    meta: &RequestMeta,
) -> Result<(), TenancyError> {
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    if !r.publish {
        return Err(TenancyError::Forbidden);
    }
    let gone: Option<(String, String)> =
        sqlx::query_as("DELETE FROM social_accounts WHERE id = $1 RETURNING platform, name")
            .bind(account_id)
            .fetch_optional(&mut *tx)
            .await?;
    let (platform, name) = gone.ok_or(TenancyError::NotFound)?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "social.account.removed",
            target_type: "social_account",
            target_id: Some(account_id.to_string()),
            metadata: json!({ "platform": platform, "name": name }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---------- pictures ----------

/// Records an uploaded or drawn picture (already stored). Needs `social.post`.
///
/// # Errors
/// `Forbidden`; database errors.
#[allow(clippy::too_many_arguments)]
pub async fn add_media(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    id: Uuid,
    storage_key: &str,
    content_type: &str,
    bytes: i32,
    source: &str,
) -> Result<(), TenancyError> {
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    if !r.post {
        return Err(TenancyError::Forbidden);
    }
    sqlx::query(
        "INSERT INTO social_media (id, tenant_id, storage_key, content_type, bytes, source, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(storage_key)
    .bind(content_type)
    .bind(bytes)
    .bind(source)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Refuses unless the caller may add pictures (`social.post`).
///
/// # Errors
/// As [`overview`].
pub async fn require_post(pool: &PgPool, actor: Uuid, tenant_id: Uuid) -> Result<(), TenancyError> {
    let (tx, r) = open(pool, actor, tenant_id).await?;
    tx.commit().await?;
    if r.post {
        Ok(())
    } else {
        Err(TenancyError::Forbidden)
    }
}

/// A picture's stored key (as recorded) and type, for showing it to members.
///
/// # Errors
/// As [`overview`]; `NotFound`.
pub async fn media(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    id: Uuid,
) -> Result<(String, String), TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id).await?;
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT storage_key, content_type FROM social_media WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    tx.commit().await?;
    row.ok_or(TenancyError::NotFound)
}

/// A picture's organization and type, for the signed public address (no
/// session).
///
/// # Errors
/// Database errors.
pub async fn media_object(pool: &PgPool, id: Uuid) -> Result<Option<(Uuid, String)>, TenancyError> {
    Ok(
        sqlx::query_as("SELECT tenant_id, content_type FROM social_media_object($1)")
            .bind(id)
            .fetch_optional(pool)
            .await?,
    )
}

// ---------- posts ----------

/// A post to one account.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PostView {
    pub id: Uuid,
    pub account_id: Uuid,
    pub platform: String,
    pub account_name: String,
    pub body: String,
    pub media_id: Option<Uuid>,
    /// `image/png`, `image/jpeg` or `video/mp4` when there is a file.
    pub media_type: Option<String>,
    /// `pending`, `approved`, `publishing`, `published`, `failed`,
    /// `declined` or `cancelled`.
    pub status: String,
    /// When it goes out; `None`: as soon as it may.
    #[serde(with = "time::serde::rfc3339::option")]
    pub scheduled_at: Option<OffsetDateTime>,
    /// `person`, `ai` or `kotha`.
    pub source: String,
    pub created_by_name: Option<String>,
    /// Who wrote it (`None` once they're gone).
    pub created_by: Option<Uuid>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub published_at: Option<OffsetDateTime>,
    pub external_url: Option<String>,
    pub error_code: Option<String>,
    pub likes: i64,
    pub comments: i64,
    pub shares: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

const POST_SELECT: &str =
    "SELECT p.id, p.account_id, a.platform, a.name, p.body, p.media_id, p.status,
        p.scheduled_at, p.source, cu.display_name, du.display_name, p.published_at, p.external_url,
        p.error_code, p.likes, p.comments, p.shares, p.created_at, p.created_by, m.content_type
   FROM social_posts p
   JOIN social_accounts a ON a.id = p.account_id
   LEFT JOIN social_media m ON m.id = p.media_id
   LEFT JOIN users cu ON cu.id = p.created_by
   LEFT JOIN users du ON du.id = p.decided_by";

fn post_view(r: &sqlx::postgres::PgRow) -> Result<PostView, sqlx::Error> {
    Ok(PostView {
        id: r.try_get(0)?,
        account_id: r.try_get(1)?,
        media_type: r.try_get(19)?,
        platform: r.try_get(2)?,
        account_name: r.try_get(3)?,
        body: r.try_get(4)?,
        media_id: r.try_get(5)?,
        status: r.try_get(6)?,
        scheduled_at: r.try_get(7)?,
        source: r.try_get(8)?,
        created_by_name: r.try_get(9)?,
        created_by: r.try_get(18)?,
        decided_by_name: r.try_get(10)?,
        published_at: r.try_get(11)?,
        external_url: r.try_get(12)?,
        error_code: r.try_get(13)?,
        likes: r.try_get(14)?,
        comments: r.try_get(15)?,
        shares: r.try_get(16)?,
        created_at: r.try_get(17)?,
    })
}

/// Posts, latest first (the last 200): `pending`, `scheduled` (approved,
/// not out yet), `published`, `problems` (failed) or all.
///
/// # Errors
/// As [`overview`].
pub async fn posts(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    filter: Option<&str>,
) -> Result<Vec<PostView>, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id).await?;
    let statuses: &[&str] = match filter {
        Some("pending") => &["pending"],
        Some("scheduled") => &["approved", "publishing"],
        Some("published") => &["published"],
        Some("problems") => &["failed"],
        _ => &[
            "pending",
            "approved",
            "publishing",
            "published",
            "failed",
            "declined",
            "cancelled",
        ],
    };
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{POST_SELECT} WHERE p.status = ANY($1)
          ORDER BY coalesce(p.published_at, p.scheduled_at, p.created_at) DESC LIMIT 200"
    )))
    .bind(statuses)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows.iter().map(post_view).collect::<Result<_, _>>()?)
}

/// A new post, to one or more accounts.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct PostInput {
    pub account_ids: Vec<Uuid>,
    pub body: String,
    /// A picture from `…/social/media` (Instagram needs one).
    #[serde(default)]
    pub media_id: Option<Uuid>,
    /// When it should go out (RFC 3339); omit for as soon as approved.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub scheduled_at: Option<OffsetDateTime>,
    /// `person` (default), `ai` or `kotha`.
    #[serde(default)]
    pub source: Option<String>,
}

fn check_schedule(at: Option<OffsetDateTime>) -> Result<(), TenancyError> {
    let now = OffsetDateTime::now_utc();
    match at {
        Some(t) if t < now - time::Duration::minutes(5) || t > now + time::Duration::days(366) => {
            Err(TenancyError::field("scheduled_at", "invalid"))
        }
        _ => Ok(()),
    }
}

/// The kind of a picture or video (`image/png`, `video/mp4`, …), or
/// `field("media_id", "invalid")`.
async fn media_kind(
    tx: &mut Transaction<'static, Postgres>,
    media_id: Option<Uuid>,
) -> Result<Option<String>, TenancyError> {
    let Some(m) = media_id else {
        return Ok(None);
    };
    let kind: Option<String> =
        sqlx::query_scalar("SELECT content_type FROM social_media WHERE id = $1")
            .bind(m)
            .fetch_optional(&mut **tx)
            .await?;
    kind.map(Some)
        .ok_or_else(|| TenancyError::field("media_id", "invalid"))
}

fn check_body(platform: &str, body: &str, media: Option<&str>) -> Result<(), TenancyError> {
    let has_media = media.is_some();
    let video = media.is_some_and(|m| m.starts_with("video/"));
    // YouTube takes videos only; TikTok a picture or a video; others pictures.
    if video && !matches!(platform, "youtube" | "tiktok") {
        return Err(TenancyError::field("media_id", "video_not_here"));
    }
    if platform == "youtube" && !video {
        return Err(TenancyError::field("media_id", "video_required"));
    }
    if body.trim().is_empty() && !has_media {
        return Err(TenancyError::field("body", "required"));
    }
    if body.chars().count() > social_max_text(platform) {
        return Err(TenancyError::field("body", "too_long"));
    }
    if !has_media && !social_text_only(platform) {
        return Err(TenancyError::field("media_id", "required"));
    }
    Ok(())
}

/// Longest text a platform accepts (kept here so the crate stays storage-only).
fn social_max_text(platform: &str) -> usize {
    match platform {
        "facebook" => 63_206,
        "instagram" | "tiktok" => 2_200,
        "linkedin" => 3_000,
        "x" => 280,
        "youtube" => 5_000,
        _ => 2_000,
    }
}

fn social_text_only(platform: &str) -> bool {
    matches!(platform, "facebook" | "linkedin" | "x")
}

/// Writes a post to each account. It waits for approval unless the account
/// posts automatically. Needs `social.post`.
///
/// # Errors
/// As [`overview`]; validation (`account_ids`, `body`, `media_id`,
/// `scheduled_at`); database errors.
pub async fn create_posts(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    input: &PostInput,
    meta: &RequestMeta,
) -> Result<Vec<PostView>, TenancyError> {
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    if !r.post {
        return Err(TenancyError::Forbidden);
    }
    let mut ids = input.account_ids.clone();
    ids.sort();
    ids.dedup();
    if ids.is_empty() || ids.len() > 20 {
        return Err(TenancyError::field("account_ids", "invalid"));
    }
    check_schedule(input.scheduled_at)?;
    let source = match input.source.as_deref() {
        None | Some("person") => "person",
        Some("ai") => "ai",
        Some("kotha") => "kotha",
        Some(_) => return Err(TenancyError::field("source", "invalid")),
    };
    let kind = media_kind(&mut tx, input.media_id).await?;
    let accounts: Vec<(Uuid, String, bool, String)> = sqlx::query_as(
        "SELECT id, platform, auto_post, status FROM social_accounts WHERE id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    if accounts.len() != ids.len() {
        return Err(TenancyError::field("account_ids", "invalid"));
    }
    let mut created = Vec::new();
    if accounts.iter().any(|a| a.1 == "whatsapp") {
        // WhatsApp numbers take messages only.
        return Err(TenancyError::field("account_ids", "invalid"));
    }
    for (account_id, platform, auto_post, _) in &accounts {
        check_body(platform, &input.body, kind.as_deref())?;
        let id = Uuid::now_v7();
        let status = if *auto_post { "approved" } else { "pending" };
        sqlx::query(
            "INSERT INTO social_posts (id, tenant_id, account_id, body, media_id, status, scheduled_at,
                                       source, created_by, decided_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, CASE WHEN $6 = 'approved' THEN now() END)",
        )
        .bind(id)
        .bind(tenant_id)
        .bind(account_id)
        .bind(input.body.trim())
        .bind(input.media_id)
        .bind(status)
        .bind(input.scheduled_at)
        .bind(source)
        .bind(actor)
        .execute(&mut *tx)
        .await?;
        created.push(id);
    }
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "social.post.created",
            target_type: "social_post",
            target_id: None,
            metadata: json!({ "posts": created, "source": source, "scheduled_at": input.scheduled_at.map(|t| t.unix_timestamp()) }),
        },
        meta,
    )
    .await?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{POST_SELECT} WHERE p.id = ANY($1) ORDER BY a.platform"
    )))
    .bind(&created)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows.iter().map(post_view).collect::<Result<_, _>>()?)
}

/// Changes to a post that hasn't gone out.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct PostUpdate {
    pub body: String,
    #[serde(default)]
    pub media_id: Option<Uuid>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub scheduled_at: Option<OffsetDateTime>,
}

async fn one_post(
    tx: &mut Transaction<'static, Postgres>,
    id: Uuid,
) -> Result<PostView, TenancyError> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{POST_SELECT} WHERE p.id = $1"
    )))
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    Ok(post_view(&row)?)
}

/// Edits a post that hasn't gone out. An approved post edited by someone
/// who can't approve waits for approval again. Needs `social.post`.
///
/// # Errors
/// As [`create_posts`]; `NotFound`; `Conflict("post_gone_out")`.
pub async fn update_post(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    id: Uuid,
    input: &PostUpdate,
) -> Result<PostView, TenancyError> {
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    if !r.post {
        return Err(TenancyError::Forbidden);
    }
    let current = one_post(&mut tx, id).await?;
    if !matches!(current.status.as_str(), "pending" | "approved" | "failed") {
        return Err(TenancyError::Conflict("post_gone_out"));
    }
    check_schedule(input.scheduled_at)?;
    let kind = media_kind(&mut tx, input.media_id).await?;
    check_body(&current.platform, &input.body, kind.as_deref())?;
    let auto: bool = sqlx::query_scalar("SELECT auto_post FROM social_accounts WHERE id = $1")
        .bind(current.account_id)
        .fetch_one(&mut *tx)
        .await?;
    let status = if current.status == "pending" || (!r.publish && !auto) {
        "pending"
    } else {
        "approved"
    };
    sqlx::query(
        "UPDATE social_posts SET body = $2, media_id = $3, scheduled_at = $4, status = $5,
                attempts = 0, error_code = NULL, updated_at = now()
          WHERE id = $1",
    )
    .bind(id)
    .bind(input.body.trim())
    .bind(input.media_id)
    .bind(input.scheduled_at)
    .bind(status)
    .execute(&mut *tx)
    .await?;
    let view = one_post(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

/// Approve or decline a waiting post (`decision` `approve` or `decline`),
/// or cancel one that hasn't gone out (`cancel`). Approving and declining
/// need `social.publish`; whoever wrote it, or a publisher, may cancel.
///
/// # Errors
/// As [`overview`]; `NotFound`; `Conflict("post_not_waiting")`.
pub async fn decide(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    id: Uuid,
    decision: &str,
    meta: &RequestMeta,
) -> Result<PostView, TenancyError> {
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    let current = one_post(&mut tx, id).await?;
    let created_by: Option<Uuid> =
        sqlx::query_scalar("SELECT created_by FROM social_posts WHERE id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    let (from, to): (&[&str], &str) = match decision {
        "approve" if r.publish => (&["pending"], "approved"),
        "decline" if r.publish => (&["pending"], "declined"),
        "retry" if r.publish => (&["failed"], "approved"),
        "cancel" if r.publish || (r.post && created_by == Some(actor)) => {
            (&["pending", "approved", "failed"], "cancelled")
        }
        "approve" | "decline" | "retry" | "cancel" => return Err(TenancyError::Forbidden),
        _ => return Err(TenancyError::field("decision", "invalid")),
    };
    if !from.contains(&current.status.as_str()) {
        return Err(TenancyError::Conflict("post_not_waiting"));
    }
    sqlx::query(
        "UPDATE social_posts SET status = $2, decided_by = $3, decided_at = now(), updated_at = now(),
                attempts = CASE WHEN $2 = 'approved' THEN 0 ELSE attempts END,
                error_code = CASE WHEN $2 = 'approved' THEN NULL ELSE error_code END
          WHERE id = $1",
    )
    .bind(id)
    .bind(to)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "social.post.decided",
            target_type: "social_post",
            target_id: Some(id.to_string()),
            metadata: json!({ "decision": decision, "from": current.status, "to": to }),
        },
        meta,
    )
    .await?;
    let view = one_post(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

// ---------- comments ----------

/// A comment on one of the organization's posts.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct CommentView {
    pub id: Uuid,
    pub post_id: Uuid,
    pub platform: String,
    pub account_name: String,
    /// The start of the post it is on.
    pub post_excerpt: String,
    pub author: String,
    pub body: String,
    pub posted_at: Option<String>,
    /// `none`, `pending`, `sent`, `failed` or `declined`.
    pub reply_status: String,
    pub reply_body: Option<String>,
    pub reply_error: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub replied_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

const COMMENT_SELECT: &str =
    "SELECT c.id, c.post_id, a.platform, a.name, left(p.body, 80), c.author, c.body,
        c.posted_at, c.reply_status, c.reply_body, c.reply_error, c.replied_at, c.created_at
   FROM social_comments c
   JOIN social_posts p ON p.id = c.post_id
   JOIN social_accounts a ON a.id = p.account_id";

fn comment_view(r: &sqlx::postgres::PgRow) -> Result<CommentView, sqlx::Error> {
    Ok(CommentView {
        id: r.try_get(0)?,
        post_id: r.try_get(1)?,
        platform: r.try_get(2)?,
        account_name: r.try_get(3)?,
        post_excerpt: r.try_get(4)?,
        author: r.try_get(5)?,
        body: r.try_get(6)?,
        posted_at: r.try_get(7)?,
        reply_status: r.try_get(8)?,
        reply_body: r.try_get(9)?,
        reply_error: r.try_get(10)?,
        replied_at: r.try_get(11)?,
        created_at: r.try_get(12)?,
    })
}

/// Comments, newest first (the last 200); `waiting` lists only replies
/// waiting for approval; `post` only that post's.
///
/// # Errors
/// As [`overview`].
pub async fn comments(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    post: Option<Uuid>,
    waiting: bool,
) -> Result<Vec<CommentView>, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id).await?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{COMMENT_SELECT} WHERE ($1::uuid IS NULL OR c.post_id = $1)
            AND (NOT $2 OR c.reply_status = 'pending')
          ORDER BY c.created_at DESC LIMIT 200"
    )))
    .bind(post)
    .bind(waiting)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows.iter().map(comment_view).collect::<Result<_, _>>()?)
}

/// A comment, with what replying needs.
#[derive(Clone, Debug)]
pub struct ReplyJob {
    pub comment_id: Uuid,
    pub platform: String,
    pub external_comment_id: String,
    pub account_external_id: String,
    pub token_sealed: Vec<u8>,
    pub body: String,
}

type ReplyRow = (
    String,
    String,
    String,
    Vec<u8>,
    Option<String>,
    String,
    bool,
);

async fn reply_job(
    tx: &mut Transaction<'static, Postgres>,
    comment_id: Uuid,
) -> Result<(ReplyJob, String, bool), TenancyError> {
    let row: Option<ReplyRow> = sqlx::query_as(
        "SELECT a.platform, c.external_id, a.external_id, a.token_sealed, c.reply_body, c.reply_status,
                a.auto_post
           FROM social_comments c
           JOIN social_posts p ON p.id = c.post_id
           JOIN social_accounts a ON a.id = p.account_id
          WHERE c.id = $1",
    )
    .bind(comment_id)
    .fetch_optional(&mut **tx)
    .await?;
    let (platform, external_comment_id, account_external_id, token_sealed, body, status, auto) =
        row.ok_or(TenancyError::NotFound)?;
    Ok((
        ReplyJob {
            comment_id,
            platform,
            external_comment_id,
            account_external_id,
            token_sealed,
            body: body.unwrap_or_default(),
        },
        status,
        auto,
    ))
}

/// Writes a reply. It goes out now (the returned job) when the account
/// posts automatically or the caller may approve; otherwise it waits.
/// Needs `social.post`.
///
/// # Errors
/// As [`overview`]; `NotFound`; `body` validation; `Conflict("already_replied")`.
pub async fn reply(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    comment_id: Uuid,
    body: &str,
) -> Result<Option<ReplyJob>, TenancyError> {
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    if !r.post {
        return Err(TenancyError::Forbidden);
    }
    let body = body.trim();
    if body.is_empty() {
        return Err(TenancyError::field("body", "required"));
    }
    if body.chars().count() > 2_000 {
        return Err(TenancyError::field("body", "too_long"));
    }
    let (mut job, status, auto) = reply_job(&mut tx, comment_id).await?;
    if status == "sent" {
        return Err(TenancyError::Conflict("already_replied"));
    }
    let now = auto || r.publish;
    sqlx::query(
        "UPDATE social_comments SET reply_body = $2, reply_status = 'pending', reply_error = NULL,
                replied_by = $3 WHERE id = $1",
    )
    .bind(comment_id)
    .bind(body)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    job.body = body.to_owned();
    Ok(now.then_some(job))
}

/// Approves (the returned job sends it) or declines a waiting reply. Needs
/// `social.publish`.
///
/// # Errors
/// As [`overview`]; `NotFound`; `Conflict("reply_not_waiting")`.
pub async fn decide_reply(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    comment_id: Uuid,
    approve: bool,
) -> Result<Option<ReplyJob>, TenancyError> {
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    if !r.publish {
        return Err(TenancyError::Forbidden);
    }
    let (job, status, _) = reply_job(&mut tx, comment_id).await?;
    if status != "pending" {
        return Err(TenancyError::Conflict("reply_not_waiting"));
    }
    if !approve {
        sqlx::query("UPDATE social_comments SET reply_status = 'declined' WHERE id = $1")
            .bind(comment_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(approve.then_some(job))
}

/// Records how sending a reply went; `reconnect` marks the account.
///
/// # Errors
/// Database errors.
pub async fn reply_sent(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    comment_id: Uuid,
    outcome: Result<&str, &str>,
    meta: &RequestMeta,
) -> Result<CommentView, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    match outcome {
        Ok(external) => {
            sqlx::query(
                "UPDATE social_comments SET reply_status = 'sent', reply_external_id = $2,
                        reply_error = NULL, replied_at = now() WHERE id = $1",
            )
            .bind(comment_id)
            .bind(external)
            .execute(&mut *tx)
            .await?;
        }
        Err(code) => {
            sqlx::query("UPDATE social_comments SET reply_status = 'failed', reply_error = $2 WHERE id = $1")
                .bind(comment_id)
                .bind(code)
                .execute(&mut *tx)
                .await?;
            if code == "reconnect" {
                sqlx::query(
                    "UPDATE social_accounts SET status = 'reconnect', updated_at = now()
                      WHERE id = (SELECT p.account_id FROM social_comments c
                                    JOIN social_posts p ON p.id = c.post_id WHERE c.id = $1)",
                )
                .bind(comment_id)
                .execute(&mut *tx)
                .await?;
            }
        }
    }
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "social.reply.sent",
            target_type: "social_comment",
            target_id: Some(comment_id.to_string()),
            metadata: json!({ "ok": outcome.is_ok(), "error": outcome.err() }),
        },
        meta,
    )
    .await?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{COMMENT_SELECT} WHERE c.id = $1"
    )))
    .bind(comment_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(comment_view(&row)?)
}

// ---------- worker ----------

/// A post the worker is publishing.
#[derive(Clone, Debug)]
pub struct DuePost {
    pub post_id: Uuid,
    pub tenant_id: Uuid,
    pub account_id: Uuid,
    pub platform: String,
    pub external_account: String,
    pub token_sealed: Vec<u8>,
    pub body: String,
    pub media_id: Option<Uuid>,
    pub attempts: i32,
}

/// Claims the next due post (with a lease), if any.
///
/// # Errors
/// Database errors.
pub async fn claim(pool: &PgPool, lease_seconds: i32) -> Result<Option<DuePost>, TenancyError> {
    let row = sqlx::query(
        "SELECT post_id, tenant_id, account_id, platform, external_account, token_sealed, body, media_id, attempts
           FROM claim_social_post($1)",
    )
    .bind(lease_seconds)
    .fetch_optional(pool)
    .await?;
    let Some(r) = row else { return Ok(None) };
    Ok(Some(DuePost {
        post_id: r.try_get(0)?,
        tenant_id: r.try_get(1)?,
        account_id: r.try_get(2)?,
        platform: r.try_get(3)?,
        external_account: r.try_get(4)?,
        token_sealed: r.try_get(5)?,
        body: r.try_get(6)?,
        media_id: r.try_get(7)?,
        attempts: r.try_get(8)?,
    }))
}

/// How publishing went.
#[derive(Clone, Debug)]
pub enum Outcome<'a> {
    Published {
        external_id: &'a str,
        url: Option<&'a str>,
    },
    /// Try again in 5 minutes (up to 3 tries in all).
    Retry(&'a str),
    Failed {
        code: &'a str,
        reconnect: bool,
    },
}

/// Records how publishing a post went.
///
/// # Errors
/// Database errors.
pub async fn finish(
    pool: &PgPool,
    post_id: Uuid,
    outcome: &Outcome<'_>,
) -> Result<(), TenancyError> {
    let (kind, ext, url, err, reconnect) = match outcome {
        Outcome::Published { external_id, url } => {
            ("published", Some(*external_id), *url, None, false)
        }
        Outcome::Retry(code) => ("retry", None, None, Some(*code), false),
        Outcome::Failed { code, reconnect } => ("failed", None, None, Some(*code), *reconnect),
    };
    sqlx::query("SELECT finish_social_post($1, $2, $3, $4, $5, $6)")
        .bind(post_id)
        .bind(kind)
        .bind(ext)
        .bind(url)
        .bind(err)
        .bind(reconnect)
        .execute(pool)
        .await?;
    Ok(())
}

/// A published post whose results are due for a refresh.
#[derive(Clone, Debug)]
pub struct SyncPost {
    pub post_id: Uuid,
    pub tenant_id: Uuid,
    pub platform: String,
    pub external_id: String,
    pub token_sealed: Vec<u8>,
    pub account_id: Uuid,
    pub account_external: String,
}

/// An account's sealed token, locked for the rest of `tx` (so only one
/// refresh runs at a time).
///
/// # Errors
/// Database errors.
pub async fn lock_token(
    tx: &mut Transaction<'_, Postgres>,
    account_id: Uuid,
) -> Result<Option<Vec<u8>>, sqlx::Error> {
    sqlx::query_scalar("SELECT social_account_token_lock($1)")
        .bind(account_id)
        .fetch_one(&mut **tx)
        .await
}

/// Keeps an account's refreshed (sealed) token.
///
/// # Errors
/// Database errors.
pub async fn set_token(
    tx: &mut Transaction<'_, Postgres>,
    account_id: Uuid,
    sealed: &[u8],
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT social_account_set_token($1, $2)")
        .bind(account_id)
        .bind(sealed)
        .execute(&mut **tx)
        .await
        .map(|_| ())
}

/// Published posts to refresh.
///
/// # Errors
/// Database errors.
pub async fn to_sync(pool: &PgPool, limit: i32) -> Result<Vec<SyncPost>, TenancyError> {
    let rows = sqlx::query(
        "SELECT s.post_id, s.tenant_id, s.platform, s.external_id, s.token_sealed, s.account_id,
                s.account_external
           FROM social_posts_to_sync($1) s",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for r in rows {
        out.push(SyncPost {
            post_id: r.try_get(0)?,
            tenant_id: r.try_get(1)?,
            platform: r.try_get(2)?,
            external_id: r.try_get(3)?,
            token_sealed: r.try_get(4)?,
            account_id: r.try_get(5)?,
            account_external: r.try_get(6)?,
        });
    }
    Ok(out)
}

/// Stores a post's results and any new comments; returns how many comments
/// were new.
///
/// # Errors
/// Database errors.
pub async fn store_results(
    pool: &PgPool,
    post_id: Uuid,
    (likes, comments, shares): (i64, i64, i64),
    new_comments: &serde_json::Value,
) -> Result<i32, TenancyError> {
    Ok(
        sqlx::query_scalar("SELECT store_social_results($1, $2, $3, $4, $5)")
            .bind(post_id)
            .bind(likes)
            .bind(comments)
            .bind(shares)
            .bind(new_comments)
            .fetch_one(pool)
            .await?,
    )
}

/// Marks an account as needing to be connected again.
///
/// # Errors
/// Database errors.
pub async fn needs_reconnect(pool: &PgPool, account_id: Uuid) -> Result<(), TenancyError> {
    sqlx::query("SELECT social_account_reconnect($1)")
        .bind(account_id)
        .execute(pool)
        .await?;
    Ok(())
}
