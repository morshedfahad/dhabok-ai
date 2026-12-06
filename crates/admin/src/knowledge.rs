//! Knowledge settings, as platform staff manage them (roadmap step 6,
//! part A): which kinds of file organizations may upload, the largest file,
//! and how much each organization may store. Changes are audited.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

const SETTING: &str = "knowledge";
/// Every kind the platform can read, in display order.
pub const FILE_TYPES: [&str; 5] = ["txt", "md", "csv", "pdf", "docx"];
/// The upload route never accepts more than this.
pub const MAX_FILE_MB: i64 = 50;
const MAX_STORAGE_MB: i64 = 1_000_000;

/// The knowledge settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct KnowledgeSettings {
    /// Allowed kinds, from `txt`, `md`, `csv`, `pdf`, `docx`.
    pub file_types: Vec<String>,
    /// The largest file, 1 to 50 MB.
    pub max_file_mb: i64,
    /// What one organization may store in all, 1 to 1,000,000 MB.
    pub storage_mb_per_org: i64,
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

/// Checks and normalizes: known kinds only, each once, in display order.
fn check(input: &KnowledgeSettings) -> Result<KnowledgeSettings, AdminError> {
    if input.file_types.is_empty()
        || input
            .file_types
            .iter()
            .any(|t| !FILE_TYPES.contains(&t.as_str()))
    {
        return Err(invalid("file_types"));
    }
    if !(1..=MAX_FILE_MB).contains(&input.max_file_mb) {
        return Err(invalid("max_file_mb"));
    }
    if !(1..=MAX_STORAGE_MB).contains(&input.storage_mb_per_org) {
        return Err(invalid("storage_mb_per_org"));
    }
    Ok(KnowledgeSettings {
        file_types: FILE_TYPES
            .iter()
            .filter(|t| input.file_types.iter().any(|f| f == *t))
            .map(|t| (*t).to_owned())
            .collect(),
        max_file_mb: input.max_file_mb,
        storage_mb_per_org: input.storage_mb_per_org,
    })
}

async fn read_settings(conn: &mut PgConnection) -> Result<KnowledgeSettings, AdminError> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM platform_settings WHERE key = $1")
            .bind(SETTING)
            .fetch_optional(conn)
            .await?;
    Ok(value
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or(KnowledgeSettings {
            file_types: vec![],
            max_file_mb: 0,
            storage_mb_per_org: 0,
        }))
}

/// The knowledge settings. Needs `admin.settings.read`.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn settings(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<KnowledgeSettings, AdminError> {
    access.require(AdminPermission::SettingsRead)?;
    read_settings(conn).await
}

/// Changes the knowledge settings. Needs `admin.settings.manage`. Documents
/// already stored stay, even when they no longer fit the new rules.
///
/// # Errors
/// `Forbidden`; `Validation`; database errors.
pub async fn update_settings(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &KnowledgeSettings,
    meta: &RequestMeta,
) -> Result<KnowledgeSettings, AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    let new = check(input)?;
    let before = read_settings(tx).await?;
    sqlx::query(
        "INSERT INTO platform_settings (key, value, updated_at, updated_by)
         VALUES ($1, $2, now(), $3)
         ON CONFLICT (key) DO UPDATE
            SET value = EXCLUDED.value, updated_at = now(), updated_by = EXCLUDED.updated_by",
    )
    .bind(SETTING)
    .bind(json!(new))
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.knowledge.updated",
        ("settings", SETTING),
        json!({ "from": before, "to": new }),
        meta,
    )
    .await?;
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(types: &[&str], max: i64, storage: i64) -> KnowledgeSettings {
        KnowledgeSettings {
            file_types: types.iter().map(|t| (*t).to_owned()).collect(),
            max_file_mb: max,
            storage_mb_per_org: storage,
        }
    }

    #[test]
    fn settings_are_checked_and_normalized() {
        assert_eq!(
            check(&s(&["pdf", "txt", "pdf"], 10, 200)).ok(),
            Some(s(&["txt", "pdf"], 10, 200))
        );
        let field = |r: Result<KnowledgeSettings, AdminError>| match r {
            Err(AdminError::Validation { field, .. }) => field,
            _ => "",
        };
        assert_eq!(field(check(&s(&[], 10, 200))), "file_types");
        assert_eq!(field(check(&s(&["exe"], 10, 200))), "file_types");
        assert_eq!(field(check(&s(&["md"], 0, 200))), "max_file_mb");
        assert_eq!(field(check(&s(&["md"], 51, 200))), "max_file_mb");
        assert_eq!(field(check(&s(&["md"], 5, 0))), "storage_mb_per_org");
    }
}
