//! Department templates, as staff set them up (workforce Phase 7).
//!
//! A template is a starting point organizations may use for a department:
//! a name and description in each language and suggested roles (agent name,
//! role, goal, background, capability keys; the first role leads). All of it
//! is data: staff add, change or archive templates here, and nothing in code
//! depends on them. Each change makes a new version. Needs `admin.ai.read` to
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

/// Most roles one template suggests.
pub const MAX_ROLES: usize = 12;

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

/// A role a template suggests: an agent to set up.
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct RoleSpec {
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub background: String,
    #[serde(default)]
    pub capability_keys: Vec<String>,
}

/// A department template.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct DepartmentTemplateView {
    pub id: Uuid,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub description: Localized,
    /// The first role leads.
    pub roles: Vec<RoleSpec>,
    /// `active` or `archived`.
    pub status: String,
    pub sort_order: i32,
    pub version: i32,
    /// Departments started from it, across organizations (a number only).
    pub department_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A new template, or changes to one.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct DepartmentTemplateInput {
    #[schema(value_type = Object)]
    pub name: Localized,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub description: Localized,
    #[serde(default)]
    pub roles: Vec<RoleSpec>,
    /// `active` (default) or `archived`.
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub sort_order: i32,
}

fn line(text: &str, max: usize, multiline: bool) -> Option<String> {
    let t = text.trim();
    (t.chars().count() <= max
        && !t
            .chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t'))))
    .then(|| t.to_owned())
}

struct Checked {
    name: Localized,
    description: Localized,
    roles: Vec<RoleSpec>,
    status: String,
}

async fn check(
    conn: &mut PgConnection,
    input: &DepartmentTemplateInput,
) -> Result<Checked, AdminError> {
    let name = check_localized(conn, "name", &input.name, 80, true).await?;
    let description = check_localized(conn, "description", &input.description, 400, false).await?;
    let status = input.status.as_deref().unwrap_or("active");
    if !matches!(status, "active" | "archived") {
        return Err(invalid("status"));
    }
    if input.roles.len() > MAX_ROLES {
        return Err(invalid("roles"));
    }
    let mut roles = Vec::with_capacity(input.roles.len());
    let mut names = std::collections::HashSet::new();
    for r in &input.roles {
        let role = RoleSpec {
            name: line(&r.name, 100, false)
                .filter(|n| !n.is_empty())
                .ok_or_else(|| invalid("roles"))?,
            role: line(&r.role, 100, false).ok_or_else(|| invalid("roles"))?,
            goal: line(&r.goal, 1000, true).ok_or_else(|| invalid("roles"))?,
            background: line(&r.background, 2000, true).ok_or_else(|| invalid("roles"))?,
            capability_keys: workforce::normalize_keys(
                &r.capability_keys,
                workforce::MAX_AGENT_CAPABILITIES,
            )
            .ok_or_else(|| invalid("roles"))?,
        };
        if !names.insert(role.name.to_lowercase()) {
            return Err(invalid("roles"));
        }
        if !role.capability_keys.is_empty() {
            let found: i64 = sqlx::query_scalar(
                "SELECT count(DISTINCT key) FROM capabilities
                  WHERE tenant_id IS NULL AND status = 'active' AND key = ANY($1)",
            )
            .bind(&role.capability_keys)
            .fetch_one(&mut *conn)
            .await?;
            if found != i64::try_from(role.capability_keys.len()).unwrap_or(-1) {
                return Err(AdminError::Validation {
                    field: "roles",
                    code: "unknown_capability",
                });
            }
        }
        roles.push(role);
    }
    Ok(Checked {
        name,
        description,
        roles,
        status: status.to_owned(),
    })
}

const SELECT: &str = "SELECT t.id, t.name, t.description, t.roles, t.status, t.sort_order,
        t.version, t.updated_at, department_template_count(t.id) AS department_count
   FROM department_templates t ";

fn view(r: &PgRow) -> Result<DepartmentTemplateView, sqlx::Error> {
    Ok(DepartmentTemplateView {
        id: r.try_get("id")?,
        name: localized(r.try_get("name")?),
        description: localized(r.try_get("description")?),
        roles: serde_json::from_value(r.try_get("roles")?).unwrap_or_default(),
        status: r.try_get("status")?,
        sort_order: r.try_get("sort_order")?,
        version: r.try_get("version")?,
        department_count: r.try_get("department_count")?,
        updated_at: r.try_get("updated_at")?,
    })
}

/// Every department template, in order.
///
/// # Errors
/// `Forbidden` without `admin.ai.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<DepartmentTemplateView>, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY t.status, t.sort_order, t.created_at"
    )))
    .fetch_all(conn)
    .await?;
    Ok(rows.iter().map(view).collect::<Result<_, _>>()?)
}

/// One department template.
///
/// # Errors
/// `Forbidden`, `NotFound`; database errors.
pub async fn get(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    id: Uuid,
) -> Result<DepartmentTemplateView, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} WHERE t.id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(AdminError::NotFound)?;
    Ok(view(&row)?)
}

/// Adds a department template.
///
/// # Errors
/// `Forbidden` without `admin.ai.manage`; `Validation`; database errors.
pub async fn create(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &DepartmentTemplateInput,
    meta: &RequestMeta,
) -> Result<Uuid, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let c = check(tx, input).await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO department_templates (id, name, description, roles, status, sort_order,
                                           updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(json!(c.name))
    .bind(json!(c.description))
    .bind(json!(c.roles))
    .bind(&c.status)
    .bind(input.sort_order)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "department_template.created",
        ("department_template", &id.to_string()),
        json!({ "roles": c.roles.len(), "status": c.status }),
        meta,
    )
    .await?;
    Ok(id)
}

/// Changes a department template; its version goes up by one.
///
/// # Errors
/// As [`create`], plus `NotFound`.
pub async fn update(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    id: Uuid,
    input: &DepartmentTemplateInput,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::AiManage)?;
    let before: Option<(i32, String)> =
        sqlx::query_as("SELECT version, status FROM department_templates WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?;
    let (version, was_status) = before.ok_or(AdminError::NotFound)?;
    let c = check(tx, input).await?;
    sqlx::query(
        "UPDATE department_templates
            SET name = $2, description = $3, roles = $4, status = $5, sort_order = $6,
                version = version + 1, updated_at = now(), updated_by = $7
          WHERE id = $1",
    )
    .bind(id)
    .bind(json!(c.name))
    .bind(json!(c.description))
    .bind(json!(c.roles))
    .bind(&c.status)
    .bind(input.sort_order)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "department_template.updated",
        ("department_template", &id.to_string()),
        json!({
            "version": version + 1, "roles": c.roles.len(),
            "status": { "from": was_status, "to": c.status },
        }),
        meta,
    )
    .await?;
    Ok(())
}
