//! The platform's social media apps (Meta for Facebook and Instagram; later
//! LinkedIn, X and TikTok), entered by staff: the app ID, and the secret
//! sealed with the master key and never returned. Needs `admin.ai.read` to
//! see and `admin.ai.manage` to change; changes are audited (never the
//! secret).

use infrastructure::crypto::SecretBox;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

/// Apps staff can set up.
pub const PROVIDERS: &[&str] = &["meta", "linkedin", "x", "tiktok"];

fn context(provider: &str) -> String {
    format!("oauth_client_secret:{provider}")
}

/// A social app, as staff see it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct SocialAppView {
    /// `meta`, `linkedin`, `x` or `tiktok`.
    pub provider: String,
    /// Empty when none is saved.
    pub app_id: String,
    pub has_secret: bool,
    /// Organizations may connect accounts.
    pub enabled: bool,
}

/// Changes to a social app.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct SocialAppInput {
    pub app_id: String,
    /// Leave empty to keep the saved one.
    #[serde(default)]
    pub app_secret: Option<String>,
    #[serde(default)]
    pub enabled: bool,
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

type Row = (String, Vec<u8>, bool);

async fn read(conn: &mut PgConnection, provider: &str) -> Result<Option<Row>, sqlx::Error> {
    sqlx::query_as(
        "SELECT client_id, secret_sealed, enabled FROM oauth_clients WHERE provider = $1",
    )
    .bind(provider)
    .fetch_optional(conn)
    .await
}

/// Every social app, set up or not.
///
/// # Errors
/// `Forbidden` without `admin.ai.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<SocialAppView>, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let mut out = Vec::new();
    for p in PROVIDERS {
        let row = read(conn, p).await?;
        out.push(SocialAppView {
            provider: (*p).to_owned(),
            app_id: row.as_ref().map(|r| r.0.clone()).unwrap_or_default(),
            has_secret: row.is_some(),
            enabled: row.is_some_and(|r| r.2),
        });
    }
    Ok(out)
}

/// Saves a social app. The first save needs the secret.
///
/// # Errors
/// `Forbidden` without `admin.ai.manage`; `NotFound` for an unknown
/// provider; `Validation`; database errors.
pub async fn update(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    secrets: &SecretBox,
    provider: &str,
    input: &SocialAppInput,
    meta: &RequestMeta,
) -> Result<SocialAppView, AdminError> {
    access.require(AdminPermission::AiManage)?;
    if !PROVIDERS.contains(&provider) {
        return Err(AdminError::NotFound);
    }
    let app_id = input.app_id.trim();
    if app_id.is_empty()
        || app_id.len() > 300
        || !app_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(invalid("app_id"));
    }
    let secret = input
        .app_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if secret.is_some_and(|s| s.len() > 500 || s.chars().any(|c| c.is_control() || c == ' ')) {
        return Err(invalid("app_secret"));
    }
    let before = read(tx, provider).await?;
    let sealed = match (secret, &before) {
        (Some(s), _) => secrets
            .seal(s.as_bytes(), &context(provider))
            .map_err(|_| invalid("app_secret"))?,
        (None, Some((_, old, _))) => old.clone(),
        (None, None) => {
            return Err(AdminError::Validation {
                field: "app_secret",
                code: "required",
            });
        }
    };
    sqlx::query(
        "INSERT INTO oauth_clients (provider, client_id, secret_sealed, enabled, updated_at, updated_by)
         VALUES ($1, $2, $3, $4, now(), $5)
         ON CONFLICT (provider) DO UPDATE
            SET client_id = EXCLUDED.client_id, secret_sealed = EXCLUDED.secret_sealed,
                enabled = EXCLUDED.enabled, updated_at = now(), updated_by = EXCLUDED.updated_by",
    )
    .bind(provider)
    .bind(app_id)
    .bind(&sealed)
    .bind(input.enabled)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.social_app.updated",
        ("settings", provider),
        json!({
            "provider": provider, "app_id": app_id, "secret_changed": secret.is_some(),
            "enabled": { "from": before.as_ref().map(|b| b.2), "to": input.enabled },
        }),
        meta,
    )
    .await?;
    Ok(SocialAppView {
        provider: provider.to_owned(),
        app_id: app_id.to_owned(),
        has_secret: true,
        enabled: input.enabled,
    })
}

/// A switched-on app with its secret opened: (app id, secret). `None` when
/// it isn't set up or is off.
///
/// See also [`app_secret`], which ignores the switch.
///
/// # Errors
/// Database errors.
pub async fn runtime(
    conn: &mut PgConnection,
    secrets: &SecretBox,
    provider: &str,
) -> Result<Option<(String, String)>, AdminError> {
    let Some((app_id, sealed, enabled)) = read(conn, provider).await? else {
        return Ok(None);
    };
    if !enabled {
        return Ok(None);
    }
    Ok(secrets
        .open(&sealed, &context(provider))
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .map(|secret| (app_id, secret)))
}

/// The app's secret even while it is switched off (to check webhook
/// deliveries and show the verify token); `None` when none is saved.
///
/// # Errors
/// Database errors.
pub async fn app_secret(
    conn: &mut PgConnection,
    secrets: &SecretBox,
    provider: &str,
) -> Result<Option<String>, AdminError> {
    let Some((_, sealed, _)) = read(conn, provider).await? else {
        return Ok(None);
    };
    Ok(secrets
        .open(&sealed, &context(provider))
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .filter(|s| !s.is_empty()))
}
