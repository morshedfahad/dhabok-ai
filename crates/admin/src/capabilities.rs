//! Platform capabilities, as staff set them up (workforce Phase 3).
//!
//! A capability names something an agent can do (`content.write`), with the
//! tools that provide it and whether each use needs a person's approval.
//! Agents list the capabilities they offer; the workforce matches work to
//! agents by them. Keys never change once created (agents refer to them);
//! a capability is archived instead of deleted. Staff see and manage platform
//! capabilities only, never an organization's own. Needs `admin.ai.read` to
//! see, `admin.ai.manage` to change; changes are audited.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;
use crate::modules::{Localized, check_localized, localized};

/// Most tools behind one capability.
pub const MAX_TOOLS: usize = 10;

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

/// A platform capability.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct CapabilityView {
    pub id: Uuid,
    /// e.g. `content.write`; never changes.
    pub key: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub description: Localized,
    /// Tools that provide it.
    pub tool_ids: Vec<Uuid>,
    /// Every use waits for a person's approval.
    pub requires_approval: bool,
    /// `active` or `archived`.
    pub status: String,
    pub sort_order: i32,
    /// Agent setups (current versions) that offer it, across organizations.
    pub agent_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A new capability, or changes to one (the key is ignored on changes).
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct CapabilityInput {
    /// One or two lower-case parts joined by `.`, e.g. `content.write`.
    #[serde(default)]
    pub key: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub description: Localized,
    #[serde(default)]
    pub tool_ids: Vec<Uuid>,
    #[serde(default)]
    pub requires_approval: bool,
    /// `active` (default) or `archived`.
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub sort_order: i32,
}

struct Checked {
    name: Localized,
    description: Localized,
    tool_ids: Vec<Uuid>,
    status: String,
}

async fn check(conn: &mut PgConnection, input: &CapabilityInput) -> Result<Checked, AdminError> {
    let name = check_localized(conn, "name", &input.name, 80, true).await?;
    let description = check_localized(conn, "description", &input.description, 400, false).await?;
    let status = input.status.as_deref().unwrap_or("active");
    if !matches!(status, "active" | "archived") {
        return Err(invalid("status"));
    }
    let mut tool_ids = input.tool_ids.clone();
    tool_ids.sort_unstable();
    tool_ids.dedup();
    if tool_ids.len() > MAX_TOOLS {
        return Err(invalid("tool_ids"));
    }
    if !tool_ids.is_empty() {
        let found: i64 = sqlx::query_scalar("SELECT count(*) FROM tools WHERE id = ANY($1)")
            .bind(&tool_ids)
            .fetch_one(&mut *conn)
            .await?;
        if found != i64::try_from(tool_ids.len()).unwrap_or(0) {
            return Err(invalid("tool_ids"));
        }
    }
    Ok(Checked {
        name,
        description,
        tool_ids,
        status: status.to_owned(),
    })
}

// Counting agents across organizations needs a definer function or an admin
// policy on agent versions; staff see only the count here, through
// `capability_agent_count` (no names, no organizations).
const SELECT: &str = "SELECT c.id, c.key, c.name, c.description, c.tool_ids, c.requires_approval,
        c.status, c.sort_order, c.updated_at, capability_agent_count(c.key) AS agent_count
   FROM capabilities c WHERE c.tenant_id IS NULL ";

fn view(r: &PgRow) -> Result<CapabilityView, sqlx::Error> {
    Ok(CapabilityView {
        id: r.try_get("id")?,
        key: r.try_get("key")?,
        name: localized(r.try_get("name")?),
        description: localized(r.try_get("description")?),
        tool_ids: r.try_get("tool_ids")?,
        requires_approval: r.try_get("requires_approval")?,
        status: r.try_get("status")?,
        sort_order: r.try_get("sort_order")?,
        agent_count: r.try_get("agent_count")?,
        updated_at: r.try_get("updated_at")?,
    })
}

/// Every platform capability, in order.
///
/// # Errors
/// `Forbidden` without `admin.ai.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<CapabilityView>, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY c.status, c.sort_order, c.key"
    )))
    .fetch_all(conn)
    .await?;
    Ok(rows.iter().map(view).collect::<Result<_, _>>()?)
}

/// One platform capability.
///
/// # Errors
/// `Forbidden`, `NotFound`; database errors.
pub async fn get(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    id: Uuid,
) -> Result<CapabilityView, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} AND c.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(AdminError::NotFound)?;
    Ok(view(&row)?)
}

/// Adds a platform capability.
///
/// # Errors
/// `Forbidden` without `admin.ai.manage`; `Validation`;
/// `Conflict("capability_exists")` for a key already used; database errors.
pub async fn create(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &CapabilityInput,
    meta: &RequestMeta,
) -> Result<Uuid, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let key = input.key.trim();
    if !workforce::valid_key(key) {
        return Err(AdminError::Validation {
            field: "key",
            code: "capability_format",
        });
    }
    let c = check(tx, input).await?;
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO capabilities (id, key, name, description, tool_ids, requires_approval, status,
                                   sort_order, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (key) WHERE tenant_id IS NULL DO NOTHING",
    )
    .bind(id)
    .bind(key)
    .bind(json!(c.name))
    .bind(json!(c.description))
    .bind(&c.tool_ids)
    .bind(input.requires_approval)
    .bind(&c.status)
    .bind(input.sort_order)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(AdminError::Conflict("capability_exists"));
    }
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "capability.created",
        ("capability", &id.to_string()),
        json!({
            "key": key, "tool_ids": c.tool_ids, "requires_approval": input.requires_approval,
            "status": c.status,
        }),
        meta,
    )
    .await?;
    Ok(id)
}

/// Changes a platform capability (not its key).
///
/// # Errors
/// As [`create`], plus `NotFound`.
pub async fn update(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    id: Uuid,
    input: &CapabilityInput,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::AiManage)?;
    let before: Option<(String, bool, String)> = sqlx::query_as(
        "SELECT key, requires_approval, status FROM capabilities
          WHERE id = $1 AND tenant_id IS NULL FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    let (key, was_approval, was_status) = before.ok_or(AdminError::NotFound)?;
    let c = check(tx, input).await?;
    sqlx::query(
        "UPDATE capabilities SET name = $2, description = $3, tool_ids = $4, requires_approval = $5,
                status = $6, sort_order = $7, updated_at = now(), updated_by = $8
          WHERE id = $1 AND tenant_id IS NULL",
    )
    .bind(id)
    .bind(json!(c.name))
    .bind(json!(c.description))
    .bind(&c.tool_ids)
    .bind(input.requires_approval)
    .bind(&c.status)
    .bind(input.sort_order)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "capability.updated",
        ("capability", &id.to_string()),
        json!({
            "key": key, "tool_ids": c.tool_ids,
            "requires_approval": { "from": was_approval, "to": input.requires_approval },
            "status": { "from": was_status, "to": c.status },
        }),
        meta,
    )
    .await?;
    Ok(())
}
