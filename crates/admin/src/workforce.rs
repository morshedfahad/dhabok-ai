//! The AI workforce, as platform staff run it (workforce Phase 9): limits
//! per organization, and numbers across organizations (counts, durations,
//! credits). Staff never see goals, results or memories here. Changes are
//! audited.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

const SETTING: &str = "workforce";

/// Workforce limits per organization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct WorkforceSettings {
    /// Goals started in 24 hours, 1 to 10,000.
    pub max_objectives_per_day_per_org: i64,
    /// Goals being planned at once, 1 to 50.
    pub max_planning_per_org: i64,
    /// Tasks running at once, 1 to 20.
    pub max_parallel_tasks_per_org: i64,
}

impl Default for WorkforceSettings {
    fn default() -> Self {
        Self {
            max_objectives_per_day_per_org: 50,
            max_planning_per_org: 3,
            max_parallel_tasks_per_org: 2,
        }
    }
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

fn check(input: &WorkforceSettings) -> Result<(), AdminError> {
    if !(1..=10_000).contains(&input.max_objectives_per_day_per_org) {
        return Err(invalid("max_objectives_per_day_per_org"));
    }
    if !(1..=50).contains(&input.max_planning_per_org) {
        return Err(invalid("max_planning_per_org"));
    }
    if !(1..=20).contains(&input.max_parallel_tasks_per_org) {
        return Err(invalid("max_parallel_tasks_per_org"));
    }
    Ok(())
}

async fn read_settings(conn: &mut PgConnection) -> Result<WorkforceSettings, AdminError> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM platform_settings WHERE key = $1")
            .bind(SETTING)
            .fetch_optional(conn)
            .await?;
    Ok(value
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default())
}

/// The workforce limits. Needs `admin.settings.read`.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn settings(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<WorkforceSettings, AdminError> {
    access.require(AdminPermission::SettingsRead)?;
    read_settings(conn).await
}

/// Changes the workforce limits. Needs `admin.settings.manage`.
///
/// # Errors
/// `Forbidden`; `Validation`; database errors.
pub async fn update_settings(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &WorkforceSettings,
    meta: &RequestMeta,
) -> Result<WorkforceSettings, AdminError> {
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
        "settings.workforce.updated",
        ("settings", SETTING),
        json!({ "from": before, "to": input }),
        meta,
    )
    .await?;
    Ok(input.clone())
}

/// One organization's workforce use in the last 30 days.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OrgUse {
    pub tenant_id: uuid::Uuid,
    pub name: String,
    pub objectives: i64,
    pub tasks: i64,
    pub credits: f64,
}

/// Workforce numbers across organizations (last 30 days unless noted).
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct WorkforceRuntime {
    #[schema(value_type = Object)]
    pub objectives_by_status: std::collections::BTreeMap<String, i64>,
    #[schema(value_type = Object)]
    pub tasks_by_state: std::collections::BTreeMap<String, i64>,
    #[schema(value_type = Object)]
    pub failures_by_error: std::collections::BTreeMap<String, i64>,
    /// Now.
    pub sessions_running: i64,
    /// Now.
    pub approvals_pending: i64,
    /// Average length of a finished agent session.
    pub avg_task_seconds: f64,
    /// Credits charged for planning and tasks.
    pub credits_30d: f64,
    /// The organizations using it most.
    pub top_orgs: Vec<OrgUse>,
}

/// Workforce numbers across organizations. Needs `admin.monitoring.read`.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn runtime(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<WorkforceRuntime, AdminError> {
    access.require(AdminPermission::MonitoringRead)?;
    let value: serde_json::Value = sqlx::query_scalar("SELECT workforce_runtime()")
        .fetch_one(conn)
        .await?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_checked() {
        assert!(check(&WorkforceSettings::default()).is_ok());
        let field = |s: WorkforceSettings| match check(&s) {
            Err(AdminError::Validation { field, .. }) => field,
            _ => "",
        };
        assert_eq!(
            field(WorkforceSettings {
                max_parallel_tasks_per_org: 0,
                ..WorkforceSettings::default()
            }),
            "max_parallel_tasks_per_org"
        );
        assert_eq!(
            field(WorkforceSettings {
                max_planning_per_org: 51,
                ..WorkforceSettings::default()
            }),
            "max_planning_per_org"
        );
    }
}
