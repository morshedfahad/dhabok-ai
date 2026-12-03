//! Languages: which ones people can choose, and the default.
//!
//! Rules: the default language is always on; turning a language off never
//! changes accounts or organizations that already use it (their emails keep
//! that language; the apps show them the default instead).

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

/// One language.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct LanguageView {
    pub code: String,
    pub english_name: String,
    pub native_name: String,
    pub enabled: bool,
    pub is_default: bool,
    /// Accounts whose language this is.
    pub account_count: i64,
}

/// Every language in the catalogue, in menu order.
///
/// # Errors
/// `Forbidden` without `admin.settings.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<LanguageView>, AdminError> {
    access.require(AdminPermission::SettingsRead)?;
    let languages = settings::all_languages(&mut *conn)
        .await
        .map_err(|e| match e {
            settings::SettingsError::Database(e) => AdminError::Database(e),
            _ => AdminError::Conflict("stored_settings_unreadable"),
        })?;
    let counts: Vec<(String, i64)> =
        sqlx::query_as("SELECT locale, count(*) FROM users GROUP BY locale")
            .fetch_all(&mut *conn)
            .await?;
    Ok(languages
        .into_iter()
        .map(|l| LanguageView {
            account_count: counts
                .iter()
                .find(|(code, _)| *code == l.code)
                .map_or(0, |(_, n)| *n),
            code: l.code,
            english_name: l.english_name,
            native_name: l.native_name,
            enabled: l.enabled,
            is_default: l.is_default,
        })
        .collect())
}

/// Turns a language on or off, or makes it the default (which also turns
/// it on). Needs `admin.settings.manage`.
///
/// # Errors
/// `Forbidden`; `NotFound` for an unknown code; `Conflict("default_language")`
/// when turning off the default language; database errors.
pub async fn update(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    code: &str,
    enabled: bool,
    make_default: bool,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    // Lock the catalogue so two changes can't leave no default.
    let rows: Vec<(String, bool, bool)> =
        sqlx::query_as("SELECT code, enabled, is_default FROM locales ORDER BY code FOR UPDATE")
            .fetch_all(&mut **tx)
            .await?;
    let (_, was_enabled, was_default) = rows
        .iter()
        .find(|(c, _, _)| c == code)
        .cloned()
        .ok_or(AdminError::NotFound)?;
    let enabled = enabled || make_default;
    if was_default && !enabled {
        return Err(AdminError::Conflict("default_language"));
    }
    if make_default && !was_default {
        sqlx::query(
            "UPDATE locales SET is_default = false, updated_at = now(), updated_by = $1
              WHERE is_default",
        )
        .bind(access.user_id)
        .execute(&mut **tx)
        .await?;
    }
    sqlx::query(
        "UPDATE locales
            SET enabled = $2, is_default = is_default OR $3, updated_at = now(), updated_by = $4
          WHERE code = $1",
    )
    .bind(code)
    .bind(enabled)
    .bind(make_default)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    if was_enabled == enabled && (was_default || !make_default) {
        return Ok(());
    }
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.language.updated",
        ("language", code),
        json!({
            "enabled": { "from": was_enabled, "to": enabled },
            "default": { "from": was_default, "to": was_default || make_default },
        }),
        meta,
    )
    .await?;
    Ok(())
}
