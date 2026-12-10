//! How new accounts get on (UX phase L): counts from sign-up to first result
//! and coming back, measured inside Dhabok. No names or content.

use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;

use crate::access::{AdminPermission, PlatformAccess};
use crate::error::AdminError;

/// Accounts created in the last `days` days, and how far each got.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct GrowthFunnel {
    pub days: i32,
    pub signed_up: i64,
    pub verified: i64,
    pub in_organization: i64,
    pub has_team: i64,
    pub first_goal: i64,
    pub first_result: i64,
    /// Used Dhabok again at least a day after signing up.
    pub came_back: i64,
    /// Typical time from sign-up to the first finished goal; `None` without any.
    pub median_minutes_to_first_result: Option<i64>,
}

/// The funnel for the last `days` (1 to 365) days. Needs `admin.monitoring.read`.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn funnel(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    days: i32,
) -> Result<GrowthFunnel, AdminError> {
    access.require(AdminPermission::MonitoringRead)?;
    let value: serde_json::Value = sqlx::query_scalar("SELECT growth_funnel($1)")
        .bind(days)
        .fetch_one(conn)
        .await?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}
