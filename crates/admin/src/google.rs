//! The platform's Google OAuth client (roadmap step 8, part B), entered by
//! staff: the client ID, and the secret sealed with the master key and
//! never returned. Needs `admin.ai.read` to see, `admin.ai.manage` to
//! change; changes are audited (never the secret).

use infrastructure::crypto::SecretBox;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

const SECRET_CONTEXT: &str = "oauth_client_secret:google";

/// The Google client, as staff see it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct GoogleClientView {
    /// Empty when none is saved.
    pub client_id: String,
    pub has_secret: bool,
    /// Organizations may connect.
    pub enabled: bool,
    /// People may sign in with Google.
    pub sign_in_enabled: bool,
}

/// Changes to the Google client.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct GoogleClientInput {
    pub client_id: String,
    /// Leave empty to keep the saved one.
    #[serde(default)]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub sign_in_enabled: bool,
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

type Row = (String, Vec<u8>, bool, bool);

async fn read(conn: &mut PgConnection) -> Result<Option<Row>, sqlx::Error> {
    sqlx::query_as(
        "SELECT client_id, secret_sealed, enabled, sign_in_enabled
           FROM oauth_clients WHERE provider = 'google'",
    )
    .fetch_optional(conn)
    .await
}

/// The Google client.
///
/// # Errors
/// `Forbidden` without `admin.ai.read`; database errors.
pub async fn get(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<GoogleClientView, AdminError> {
    access.require(AdminPermission::AiRead)?;
    Ok(read(conn)
        .await?
        .map(
            |(client_id, _, enabled, sign_in_enabled)| GoogleClientView {
                client_id,
                has_secret: true,
                enabled,
                sign_in_enabled,
            },
        )
        .unwrap_or_default())
}

fn check_client_id(id: &str) -> Result<String, AdminError> {
    let id = id.trim();
    if id.is_empty()
        || id.len() > 300
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(invalid("client_id"));
    }
    Ok(id.to_owned())
}

/// Saves the Google client. The first save needs the secret.
///
/// # Errors
/// `Forbidden` without `admin.ai.manage`; `Validation`; database errors.
pub async fn update(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    secrets: &SecretBox,
    input: &GoogleClientInput,
    meta: &RequestMeta,
) -> Result<GoogleClientView, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let client_id = check_client_id(&input.client_id)?;
    let secret = input
        .client_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if secret.is_some_and(|s| s.len() > 500 || s.chars().any(|c| c.is_control() || c == ' ')) {
        return Err(invalid("client_secret"));
    }
    let before = read(tx).await?;
    let sealed = match (secret, &before) {
        (Some(s), _) => secrets
            .seal(s.as_bytes(), SECRET_CONTEXT)
            .map_err(|_| invalid("client_secret"))?,
        (None, Some((_, old, _, _))) => old.clone(),
        (None, None) => {
            return Err(AdminError::Validation {
                field: "client_secret",
                code: "required",
            });
        }
    };
    sqlx::query(
        "INSERT INTO oauth_clients (provider, client_id, secret_sealed, enabled, sign_in_enabled,
                                    updated_at, updated_by)
         VALUES ('google', $1, $2, $3, $4, now(), $5)
         ON CONFLICT (provider) DO UPDATE
            SET client_id = EXCLUDED.client_id, secret_sealed = EXCLUDED.secret_sealed,
                enabled = EXCLUDED.enabled, sign_in_enabled = EXCLUDED.sign_in_enabled,
                updated_at = now(), updated_by = EXCLUDED.updated_by",
    )
    .bind(&client_id)
    .bind(&sealed)
    .bind(input.enabled)
    .bind(input.sign_in_enabled)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.google.updated",
        ("settings", "google"),
        json!({
            "client_id": client_id, "secret_changed": secret.is_some(),
            "enabled": { "from": before.as_ref().map(|b| b.2), "to": input.enabled },
            "sign_in_enabled": { "from": before.as_ref().map(|b| b.3), "to": input.sign_in_enabled },
        }),
        meta,
    )
    .await?;
    Ok(GoogleClientView {
        client_id,
        has_secret: true,
        enabled: input.enabled,
        sign_in_enabled: input.sign_in_enabled,
    })
}

/// The switched-on Google client with its secret opened, for connecting
/// and refreshing (`None` when there is none, or it is off).
///
/// # Errors
/// Database errors.
pub async fn runtime_client(
    conn: &mut PgConnection,
    secrets: &SecretBox,
) -> Result<Option<(String, String)>, AdminError> {
    let row = read(conn).await?.filter(|r| r.2);
    Ok(row.and_then(|r| open(secrets, r)))
}

/// The Google client with its secret opened, when signing in with Google
/// is switched on (`None` otherwise).
///
/// # Errors
/// Database errors.
pub async fn sign_in_client(
    conn: &mut PgConnection,
    secrets: &SecretBox,
) -> Result<Option<(String, String)>, AdminError> {
    let row = read(conn).await?.filter(|r| r.3);
    Ok(row.and_then(|r| open(secrets, r)))
}

fn open(secrets: &SecretBox, (client_id, sealed, _, _): Row) -> Option<(String, String)> {
    let secret = secrets
        .open(&sealed, SECRET_CONTEXT)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())?;
    Some((client_id, secret))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_ids_are_checked() {
        assert!(check_client_id(" 123-abc.apps.googleusercontent.com ").is_ok());
        assert!(check_client_id("").is_err());
        assert!(check_client_id("a b").is_err());
    }
}
