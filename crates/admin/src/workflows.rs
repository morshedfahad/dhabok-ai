//! Workflow limits, as platform staff manage them (roadmap step 7, part A):
//! the most steps in a workflow, and how many runs each organization may
//! have going at once and start in a day. Changes are audited.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

const SETTING: &str = "workflows";

/// The workflow limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WorkflowSettings {
    /// Most steps in one workflow, 1 to 50.
    pub max_steps: i64,
    /// Runs waiting or running at once, per organization, 1 to 100.
    pub max_active_runs_per_org: i64,
    /// Runs started in 24 hours, per organization, 1 to 100,000.
    pub max_runs_per_day_per_org: i64,
    /// Schedules per organization, 0 (none) to 1,000.
    #[serde(default = "default_max_schedules")]
    pub max_schedules_per_org: i64,
}

const fn default_max_schedules() -> i64 {
    10
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

fn check(input: &WorkflowSettings) -> Result<(), AdminError> {
    if !(1..=50).contains(&input.max_steps) {
        return Err(invalid("max_steps"));
    }
    if !(1..=100).contains(&input.max_active_runs_per_org) {
        return Err(invalid("max_active_runs_per_org"));
    }
    if !(1..=100_000).contains(&input.max_runs_per_day_per_org) {
        return Err(invalid("max_runs_per_day_per_org"));
    }
    if !(0..=1000).contains(&input.max_schedules_per_org) {
        return Err(invalid("max_schedules_per_org"));
    }
    Ok(())
}

async fn read_settings(conn: &mut PgConnection) -> Result<WorkflowSettings, AdminError> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM platform_settings WHERE key = $1")
            .bind(SETTING)
            .fetch_optional(conn)
            .await?;
    Ok(value
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or(WorkflowSettings {
            max_steps: 10,
            max_active_runs_per_org: 3,
            max_runs_per_day_per_org: 100,
            max_schedules_per_org: default_max_schedules(),
        }))
}

/// The workflow limits. Needs `admin.settings.read`.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn settings(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<WorkflowSettings, AdminError> {
    access.require(AdminPermission::SettingsRead)?;
    read_settings(conn).await
}

/// Changes the workflow limits. Needs `admin.settings.manage`. Workflows
/// and runs that already exist are not changed.
///
/// # Errors
/// `Forbidden`; `Validation`; database errors.
pub async fn update_settings(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &WorkflowSettings,
    meta: &RequestMeta,
) -> Result<WorkflowSettings, AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    check(input)?;
    let before = read_settings(tx).await?;
    sqlx::query(
        "INSERT INTO platform_settings (key, value, updated_at, updated_by)
         VALUES ($1, $2, now(), $3)
         ON CONFLICT (key) DO UPDATE
            SET value = EXCLUDED.value, updated_at = now(), updated_by = EXCLUDED.updated_by",
    )
    .bind(SETTING)
    .bind(json!(input))
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.workflows.updated",
        ("settings", SETTING),
        json!({ "from": before, "to": input }),
        meta,
    )
    .await?;
    Ok(input.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_checked() {
        let s = |a, b, c| WorkflowSettings {
            max_steps: a,
            max_active_runs_per_org: b,
            max_runs_per_day_per_org: c,
            max_schedules_per_org: 10,
        };
        assert!(check(&s(10, 3, 100)).is_ok());
        let field = |r: Result<(), AdminError>| match r {
            Err(AdminError::Validation { field, .. }) => field,
            _ => "",
        };
        assert_eq!(field(check(&s(0, 3, 100))), "max_steps");
        assert_eq!(field(check(&s(51, 3, 100))), "max_steps");
        assert_eq!(field(check(&s(5, 0, 100))), "max_active_runs_per_org");
        assert_eq!(field(check(&s(5, 3, 0))), "max_runs_per_day_per_org");
        let mut many = s(5, 3, 100);
        many.max_schedules_per_org = 1001;
        assert_eq!(field(check(&many)), "max_schedules_per_org");
    }
}
