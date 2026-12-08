//! Departments (workforce Phase 7): a workspace's teams of agents.
//!
//! A department is the organization's own: a name, what it is for and its
//! responsibilities, in its own words. It may start from a template staff
//! publish (Education, Marketing, … — all data); building the team from a
//! template sets up one agent per suggested role, reusing an agent of the
//! same name, with the first role leading and the others reporting to it.
//! Members carry a title and whom they report to: the org chart. An agent
//! may be in several departments; the Master AI CEO sees them when planning.
//!
//! Needs `department.read` to look and `department.manage` to change
//! (building a team also needs `agent.manage`). Departments are archived,
//! never deleted. Changes are audited.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::{Access, Permission};
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::modules::{Localized, keys, require_module};
use crate::tenants::require_member;

/// Departments a workspace may have.
pub const MAX_PER_WORKSPACE: i64 = 50;
/// Members one department may have.
pub const MAX_MEMBERS: usize = 50;
const NAME_MAX: usize = 80;
const DESCRIPTION_MAX: usize = 1000;
const RESPONSIBILITIES_MAX: usize = 4000;
const TITLE_MAX: usize = 100;

/// A role a department template suggests. The first role leads.
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct RoleSpec {
    /// The agent's name, e.g. "Content Writer".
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

/// A department template, as organizations see it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct DepartmentTemplateChoice {
    pub id: Uuid,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub description: Localized,
    pub roles: Vec<RoleSpec>,
}

/// A department member.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct MemberView {
    pub agent_id: Uuid,
    pub agent_name: String,
    /// The agent's own role (from its current setup).
    pub agent_role: String,
    /// Its title in this department.
    pub title: String,
    /// Another member it reports to; `None` leads (or reports to no one).
    pub reports_to: Option<Uuid>,
}

/// A department.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct DepartmentView {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub responsibilities: String,
    /// The template it started from, while that exists.
    pub template_id: Option<Uuid>,
    /// `active` or `archived`.
    pub status: String,
    pub members: Vec<MemberView>,
    /// Tasks its members finished in the last 30 days.
    pub tasks_done_30d: i64,
    /// Tasks its members have open now.
    pub tasks_open: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// A workspace's departments.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct DepartmentList {
    pub departments: Vec<DepartmentView>,
    /// The caller may add and change departments.
    pub can_manage: bool,
    /// The caller may also set up agents (to build a team from a template).
    pub can_build_team: bool,
    pub max_per_workspace: i64,
}

/// A new department.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct NewDepartment {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub responsibilities: String,
    /// Start from this template (its description and responsibilities are
    /// used when left empty).
    #[serde(default)]
    pub template_id: Option<Uuid>,
    /// Set up the template's roles as agents and members (needs
    /// `agent.manage`).
    #[serde(default)]
    pub build_team: bool,
}

/// Changes to a department.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct DepartmentInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub responsibilities: String,
    /// `active` (default) or `archived`.
    #[serde(default)]
    pub status: Option<String>,
}

/// One member, as saved.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct MemberInput {
    pub agent_id: Uuid,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub reports_to: Option<Uuid>,
}

/// A department's whole member list, in order.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct MembersInput {
    pub members: Vec<MemberInput>,
}

fn text(
    field: &'static str,
    raw: &str,
    max: usize,
    multiline: bool,
) -> Result<String, TenancyError> {
    let t = raw.trim();
    if t.chars().count() > max
        || t.chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')))
    {
        return Err(TenancyError::field(field, "invalid"));
    }
    Ok(t.to_owned())
}

fn name(raw: &str) -> Result<String, TenancyError> {
    let n = text("name", raw, NAME_MAX, false)?;
    if n.is_empty() {
        return Err(TenancyError::field("name", "required"));
    }
    Ok(n)
}

async fn open(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<(Transaction<'static, Postgres>, Access), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_in(Permission::DepartmentRead, workspace_id)
        || !crate::workspaces::exists(&mut tx, tenant_id, workspace_id).await?
    {
        return Err(TenancyError::NotFound);
    }
    require_module(&mut tx, tenant_id, keys::WORKFORCE).await?;
    Ok((tx, access))
}

fn roles_of(value: serde_json::Value) -> Vec<RoleSpec> {
    serde_json::from_value(value).unwrap_or_default()
}

/// Active department templates, in order (any member of an organization
/// with the workforce module).
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn templates(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<Vec<DepartmentTemplateChoice>, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    require_member(&mut tx, tenant_id, actor).await?;
    require_module(&mut tx, tenant_id, keys::WORKFORCE).await?;
    let rows: Vec<(
        Uuid,
        sqlx::types::Json<Localized>,
        sqlx::types::Json<Localized>,
        serde_json::Value,
    )> = sqlx::query_as(
        "SELECT id, name, description, roles FROM department_templates
              WHERE status = 'active' ORDER BY sort_order, created_at",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, description, roles)| DepartmentTemplateChoice {
            id,
            name: name.0,
            description: description.0,
            roles: roles_of(roles),
        })
        .collect())
}

const SELECT: &str = "SELECT d.id, d.name, d.description, d.responsibilities, d.template_id,
        d.status, d.created_at,
        (SELECT count(*) FROM tasks t
          WHERE t.tenant_id = d.tenant_id AND t.state = 'completed'
            AND t.finished_at > now() - interval '30 days'
            AND t.agent_id IN (SELECT m.agent_id FROM department_members m
                                WHERE m.department_id = d.id)) AS tasks_done_30d,
        (SELECT count(*) FROM tasks t
          WHERE t.tenant_id = d.tenant_id AND t.finished_at IS NULL
            AND t.state <> 'registered'
            AND t.agent_id IN (SELECT m.agent_id FROM department_members m
                                WHERE m.department_id = d.id)) AS tasks_open
   FROM departments d
  WHERE d.tenant_id = $1 AND d.workspace_id = $2 ";

async fn members(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, Vec<MemberView>>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT m.department_id, m.agent_id, a.name, v.role, m.title, m.reports_to
           FROM department_members m
           JOIN agents a ON a.tenant_id = m.tenant_id AND a.id = m.agent_id
           JOIN agent_versions v ON v.agent_id = a.id AND v.version = a.current_version
          WHERE m.tenant_id = $1 AND m.department_id = ANY($2)
          ORDER BY m.sort_order, a.name",
    )
    .bind(tenant_id)
    .bind(ids)
    .fetch_all(conn)
    .await?;
    let mut out: HashMap<Uuid, Vec<MemberView>> = HashMap::new();
    for r in rows {
        out.entry(r.try_get("department_id")?)
            .or_default()
            .push(MemberView {
                agent_id: r.try_get("agent_id")?,
                agent_name: r.try_get("name")?,
                agent_role: r.try_get("role")?,
                title: r.try_get("title")?,
                reports_to: r.try_get("reports_to")?,
            });
    }
    Ok(out)
}

fn view(
    r: &PgRow,
    members: &mut HashMap<Uuid, Vec<MemberView>>,
) -> Result<DepartmentView, sqlx::Error> {
    let id: Uuid = r.try_get("id")?;
    Ok(DepartmentView {
        id,
        name: r.try_get("name")?,
        description: r.try_get("description")?,
        responsibilities: r.try_get("responsibilities")?,
        template_id: r.try_get("template_id")?,
        status: r.try_get("status")?,
        members: members.remove(&id).unwrap_or_default(),
        tasks_done_30d: r.try_get("tasks_done_30d")?,
        tasks_open: r.try_get("tasks_open")?,
        created_at: r.try_get("created_at")?,
    })
}

async fn one(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
    id: Uuid,
) -> Result<DepartmentView, TenancyError> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} AND d.id = $3")))
        .bind(tenant_id)
        .bind(workspace_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(TenancyError::NotFound)?;
    let mut m = members(conn, tenant_id, &[id]).await?;
    Ok(view(&row, &mut m)?)
}

/// A workspace's departments: active first, then by name.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<DepartmentList, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY d.status, lower(d.name)"
    )))
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    let ids: Vec<Uuid> = rows
        .iter()
        .map(|r| r.try_get("id"))
        .collect::<Result<_, _>>()?;
    let mut m = members(&mut tx, tenant_id, &ids).await?;
    let departments = rows
        .iter()
        .map(|r| view(r, &mut m))
        .collect::<Result<_, _>>()?;
    let can_manage = access.can_in(Permission::DepartmentManage, workspace_id);
    let can_build_team = can_manage
        && access.can_in(Permission::AgentManage, workspace_id)
        && require_module(&mut tx, tenant_id, keys::AGENTS)
            .await
            .is_ok();
    tx.commit().await?;
    Ok(DepartmentList {
        departments,
        can_manage,
        can_build_team,
        max_per_workspace: MAX_PER_WORKSPACE,
    })
}

/// Adds a department, from a template or blank; with `build_team`, sets up
/// the template's roles as agents (reusing agents of the same name).
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`; validation errors (`name`,
/// `description`, `responsibilities`, `template_id`, `build_team`);
/// `Conflict("department_exists" | "department_limit")`.
pub async fn create(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    input: &NewDepartment,
    meta: &RequestMeta,
) -> Result<DepartmentView, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    if !access.can_in(Permission::DepartmentManage, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    let name = name(&input.name)?;
    let mut description = text("description", &input.description, DESCRIPTION_MAX, true)?;
    let responsibilities = text(
        "responsibilities",
        &input.responsibilities,
        RESPONSIBILITIES_MAX,
        true,
    )?;
    let template = match input.template_id {
        None => None,
        Some(id) => {
            let row: Option<(sqlx::types::Json<Localized>, serde_json::Value)> = sqlx::query_as(
                "SELECT description, roles FROM department_templates
                  WHERE id = $1 AND status = 'active'",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
            let (d, roles) = row.ok_or_else(|| TenancyError::field("template_id", "invalid"))?;
            if description.is_empty() {
                let locale: Option<String> =
                    sqlx::query_scalar("SELECT default_locale FROM tenants WHERE id = $1")
                        .bind(tenant_id)
                        .fetch_optional(&mut *tx)
                        .await?;
                let locale = locale.unwrap_or_default();
                description =
                    d.0.get(&locale)
                        .or_else(|| d.0.get("en"))
                        .cloned()
                        .unwrap_or_default()
                        .chars()
                        .take(DESCRIPTION_MAX)
                        .collect();
            }
            Some((id, roles_of(roles)))
        }
    };
    if input.build_team {
        if template.is_none() {
            return Err(TenancyError::field("build_team", "invalid"));
        }
        if !access.can_in(Permission::AgentManage, workspace_id) {
            return Err(TenancyError::Forbidden);
        }
        require_module(&mut tx, tenant_id, keys::AGENTS).await?;
    }
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('departments:' || $1::text, 0))")
        .bind(workspace_id)
        .execute(&mut *tx)
        .await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM departments WHERE tenant_id = $1 AND workspace_id = $2",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_one(&mut *tx)
    .await?;
    if count >= MAX_PER_WORKSPACE {
        return Err(TenancyError::Conflict("department_limit"));
    }
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO departments (id, tenant_id, workspace_id, name, description, responsibilities,
                                  template_id, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (tenant_id, workspace_id, lower(name)) DO NOTHING",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&name)
    .bind(&description)
    .bind(&responsibilities)
    .bind(template.as_ref().map(|t| t.0))
    .bind(actor)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(TenancyError::Conflict("department_exists"));
    }
    let mut created = 0usize;
    if input.build_team {
        let roles = template.as_ref().map(|t| t.1.clone()).unwrap_or_default();
        created = build_team(&mut tx, actor, tenant_id, workspace_id, id, &roles, meta).await?;
    }
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "department.created",
            target_type: "department",
            target_id: Some(id.to_string()),
            metadata: json!({
                "name": name, "template_id": template.as_ref().map(|t| t.0),
                "build_team": input.build_team, "agents_created": created,
            }),
        },
        meta,
    )
    .await?;
    let v = one(&mut tx, tenant_id, workspace_id, id).await?;
    tx.commit().await?;
    Ok(v)
}

/// Sets up a template's roles as the department's members. Returns how
/// many agents were created (the rest were reused by name).
async fn build_team(
    tx: &mut Transaction<'static, Postgres>,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    department_id: Uuid,
    roles: &[RoleSpec],
    meta: &RequestMeta,
) -> Result<usize, TenancyError> {
    let mut created = 0usize;
    let mut lead: Option<Uuid> = None;
    let mut seen = HashSet::new();
    for (i, spec) in roles.iter().take(MAX_MEMBERS).enumerate() {
        let existing: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM agents WHERE tenant_id = $1 AND workspace_id = $2
               AND lower(name) = lower($3)",
        )
        .bind(tenant_id)
        .bind(workspace_id)
        .bind(spec.name.trim())
        .fetch_optional(&mut **tx)
        .await?;
        let agent_id = if let Some(a) = existing {
            a
        } else {
            // Only capabilities still active (staff may have archived some).
            let keys: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT key FROM capabilities WHERE status = 'active' AND key = ANY($1)",
            )
            .bind(&spec.capability_keys)
            .fetch_all(&mut **tx)
            .await?;
            created += 1;
            crate::agents::create_configured(
                tx,
                actor,
                tenant_id,
                workspace_id,
                None,
                "department",
                &workforce::plan::NewAgent {
                    name: spec.name.clone(),
                    role: spec.role.clone(),
                    goal: spec.goal.clone(),
                    background: spec.background.clone(),
                    capabilities: keys,
                },
                meta,
            )
            .await?
        };
        if !seen.insert(agent_id) {
            continue;
        }
        let reports_to = lead.filter(|l| *l != agent_id);
        sqlx::query(
            "INSERT INTO department_members (tenant_id, department_id, agent_id, title, reports_to,
                                             sort_order)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(tenant_id)
        .bind(department_id)
        .bind(agent_id)
        .bind(spec.role.trim().chars().take(TITLE_MAX).collect::<String>())
        .bind(reports_to)
        .bind(i32::try_from(i).unwrap_or(i32::MAX))
        .execute(&mut **tx)
        .await?;
        if lead.is_none() {
            lead = Some(agent_id);
        }
    }
    Ok(created)
}

async fn lock(
    tx: &mut Transaction<'static, Postgres>,
    access: &Access,
    workspace_id: Uuid,
    id: Uuid,
) -> Result<String, TenancyError> {
    if !access.can_in(Permission::DepartmentManage, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    let name: Option<String> = sqlx::query_scalar(
        "SELECT name FROM departments
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(access.tenant_id)
    .bind(workspace_id)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    name.ok_or(TenancyError::NotFound)
}

/// Saves a department's name, description, responsibilities and status.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`; validation errors;
/// `Conflict("department_exists")`.
pub async fn update(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    department_id: Uuid,
    input: &DepartmentInput,
    meta: &RequestMeta,
) -> Result<DepartmentView, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let before = lock(&mut tx, &access, workspace_id, department_id).await?;
    let name = name(&input.name)?;
    let description = text("description", &input.description, DESCRIPTION_MAX, true)?;
    let responsibilities = text(
        "responsibilities",
        &input.responsibilities,
        RESPONSIBILITIES_MAX,
        true,
    )?;
    let status = input.status.as_deref().unwrap_or("active");
    if !matches!(status, "active" | "archived") {
        return Err(TenancyError::field("status", "invalid"));
    }
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM departments WHERE tenant_id = $1 AND workspace_id = $2
                          AND lower(name) = lower($3) AND id <> $4)",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&name)
    .bind(department_id)
    .fetch_one(&mut *tx)
    .await?;
    if taken {
        return Err(TenancyError::Conflict("department_exists"));
    }
    sqlx::query(
        "UPDATE departments SET name = $3, description = $4, responsibilities = $5, status = $6,
                updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(department_id)
    .bind(&name)
    .bind(&description)
    .bind(&responsibilities)
    .bind(status)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "department.updated",
            target_type: "department",
            target_id: Some(department_id.to_string()),
            metadata: json!({ "name": { "from": before, "to": name }, "status": status }),
        },
        meta,
    )
    .await?;
    let v = one(&mut tx, tenant_id, workspace_id, department_id).await?;
    tx.commit().await?;
    Ok(v)
}

/// Checks a member list: no agent twice, every agent in the workspace, every
/// `reports_to` another member, and no one reporting to themselves through
/// others.
fn check_chart(members: &[MemberInput]) -> Result<(), TenancyError> {
    if members.len() > MAX_MEMBERS {
        return Err(TenancyError::field("members", "too_many"));
    }
    let ids: HashSet<Uuid> = members.iter().map(|m| m.agent_id).collect();
    if ids.len() != members.len() {
        return Err(TenancyError::field("members", "invalid"));
    }
    let boss: HashMap<Uuid, Uuid> = members
        .iter()
        .filter_map(|m| m.reports_to.map(|r| (m.agent_id, r)))
        .collect();
    for (agent, to) in &boss {
        if agent == to || !ids.contains(to) {
            return Err(TenancyError::field("reports_to", "invalid"));
        }
    }
    for start in boss.keys() {
        let mut at = *start;
        for _ in 0..=members.len() {
            match boss.get(&at) {
                Some(next) if next == start => {
                    return Err(TenancyError::field("reports_to", "cycle"));
                }
                Some(next) => at = *next,
                None => break,
            }
        }
    }
    Ok(())
}

/// Replaces a department's members (the org chart).
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`; validation errors
/// (`members`, `title`, `reports_to`).
pub async fn set_members(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    department_id: Uuid,
    input: &MembersInput,
    meta: &RequestMeta,
) -> Result<DepartmentView, TenancyError> {
    check_chart(&input.members)?;
    let titles = input
        .members
        .iter()
        .map(|m| text("title", &m.title, TITLE_MAX, false))
        .collect::<Result<Vec<_>, _>>()?;
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    lock(&mut tx, &access, workspace_id, department_id).await?;
    let ids: Vec<Uuid> = input.members.iter().map(|m| m.agent_id).collect();
    let found: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM agents WHERE tenant_id = $1 AND workspace_id = $2 AND id = ANY($3)",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&ids)
    .fetch_one(&mut *tx)
    .await?;
    if found != i64::try_from(ids.len()).unwrap_or(-1) {
        return Err(TenancyError::field("members", "invalid"));
    }
    sqlx::query("DELETE FROM department_members WHERE tenant_id = $1 AND department_id = $2")
        .bind(tenant_id)
        .bind(department_id)
        .execute(&mut *tx)
        .await?;
    for (i, (m, title)) in input.members.iter().zip(&titles).enumerate() {
        sqlx::query(
            "INSERT INTO department_members (tenant_id, department_id, agent_id, title, reports_to,
                                             sort_order)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(tenant_id)
        .bind(department_id)
        .bind(m.agent_id)
        .bind(title)
        .bind(m.reports_to)
        .bind(i32::try_from(i).unwrap_or(i32::MAX))
        .execute(&mut *tx)
        .await?;
    }
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "department.members_set",
            target_type: "department",
            target_id: Some(department_id.to_string()),
            metadata: json!({ "agent_ids": ids }),
        },
        meta,
    )
    .await?;
    let v = one(&mut tx, tenant_id, workspace_id, department_id).await?;
    tx.commit().await?;
    Ok(v)
}

/// Each agent's active departments in a workspace ("Marketing — Content
/// Writer"), for the planner. Inside the caller's transaction.
pub(crate) async fn of_agents(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<HashMap<Uuid, Vec<String>>, sqlx::Error> {
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT m.agent_id, d.name, m.title FROM department_members m
           JOIN departments d ON d.tenant_id = m.tenant_id AND d.id = m.department_id
          WHERE m.tenant_id = $1 AND d.workspace_id = $2 AND d.status = 'active'
          ORDER BY d.name",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_all(conn)
    .await?;
    let mut out: HashMap<Uuid, Vec<String>> = HashMap::new();
    for (agent, dept, title) in rows {
        out.entry(agent).or_default().push(if title.is_empty() {
            dept
        } else {
            format!("{dept} — {title}")
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(agent: u128, to: Option<u128>) -> MemberInput {
        MemberInput {
            agent_id: Uuid::from_u128(agent),
            title: String::new(),
            reports_to: to.map(Uuid::from_u128),
        }
    }

    fn code(r: Result<(), TenancyError>) -> Option<(&'static str, &'static str)> {
        match r {
            Ok(()) => None,
            Err(TenancyError::Validation(f)) => Some((f[0].field, f[0].code)),
            Err(other) => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn org_chart_is_checked() {
        assert_eq!(
            code(check_chart(&[m(1, None), m(2, Some(1)), m(3, Some(2))])),
            None
        );
        assert_eq!(code(check_chart(&[])), None);
        assert_eq!(
            code(check_chart(&[m(1, None), m(1, None)])),
            Some(("members", "invalid"))
        );
        assert_eq!(
            code(check_chart(&[m(1, Some(9))])),
            Some(("reports_to", "invalid"))
        );
        assert_eq!(
            code(check_chart(&[m(1, Some(2)), m(2, Some(3)), m(3, Some(1))])),
            Some(("reports_to", "cycle"))
        );
    }
}
