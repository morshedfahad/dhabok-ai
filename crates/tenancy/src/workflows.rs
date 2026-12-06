//! Workflows (roadmap step 7, part A): a workspace's agents, chained.
//!
//! A workflow is a list of steps; each step gives one agent an instruction.
//! The instruction can use `{{input}}` (what the run was started with) and
//! `{{previous}}` (the previous step's answer); without either, the previous
//! answer (or, for the first step, the input) is added after it. Saving
//! different steps adds a version; a run always uses the version it started
//! with.
//!
//! Runs are done by the worker, one step at a time ([`claim`],
//! [`load_step`], [`finish_step`]): a lease stops two workers from running
//! the same step, and a step that fails for a passing reason is tried again
//! later. Every model call is recorded and charged to the organization.
//!
//! Needs the `workflows` module; `workflow.read` in the workspace to look,
//! `workflow.manage` to change, `workflow.run` to start or cancel runs.
//! Changes and starts are audited.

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
use crate::knowledge::{self, Passage};
use crate::modules::{keys, require_module};
use crate::tenants::{require_member, validate_name};

const DESCRIPTION_MAX: usize = 500;
const INSTRUCTION_MAX: usize = 4000;
/// Longest run input.
pub const INPUT_MAX: usize = 20_000;
/// The longest previous answer passed on to the next step.
const PREVIOUS_MAX: usize = 40_000;
/// Tries of one step that fails for a passing reason.
pub const MAX_ATTEMPTS: i32 = 3;

/// Limits from the `workflows` setting (Admin Portal).
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
pub struct WorkflowRules {
    pub max_steps: i64,
    /// Runs waiting or running at once, per organization.
    pub max_active_runs_per_org: i64,
    /// Runs started in the last 24 hours, per organization.
    pub max_runs_per_day_per_org: i64,
    /// Schedules per organization.
    #[serde(default = "default_max_schedules")]
    pub max_schedules_per_org: i64,
}

const fn default_max_schedules() -> i64 {
    10
}

/// A step as saved.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
pub struct StepInput {
    pub agent_id: Uuid,
    pub instruction: String,
}

/// A step as shown.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct StepView {
    pub agent_id: Uuid,
    /// `None` when the agent no longer exists.
    pub agent_name: Option<String>,
    pub instruction: String,
}

/// A workflow with its current steps.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct WorkflowView {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub description: String,
    pub version: i32,
    pub steps: Vec<StepView>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub can_manage: bool,
    pub can_run: bool,
}

/// A workspace's workflows.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct WorkflowList {
    pub workflows: Vec<WorkflowView>,
    pub can_manage: bool,
    pub rules: WorkflowRules,
}

/// A new workflow.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct WorkflowInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub steps: Vec<StepInput>,
    /// The published template it starts from, if any.
    #[serde(default)]
    pub template_id: Option<Uuid>,
}

/// Changes to a workflow.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct WorkflowUpdate {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub steps: Vec<StepInput>,
    /// The version the change was made from; a newer one is not
    /// overwritten unseen.
    #[serde(default)]
    pub base_version: Option<i32>,
}

/// A run.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct RunView {
    pub id: Uuid,
    pub workflow_id: Uuid,
    pub workflow_name: String,
    pub version: i32,
    pub input: String,
    /// `queued`, `running`, `succeeded`, `failed` or `cancelled`.
    pub status: String,
    pub step_count: i32,
    pub steps_done: i32,
    /// The last step's answer.
    pub output: Option<String>,
    pub error_code: Option<String>,
    pub started_by_name: Option<String>,
    /// The schedule that started it, if any.
    pub schedule_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
}

/// A finished step of a run.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct RunStepView {
    pub position: i32,
    pub agent_name: String,
    pub input: String,
    pub output: String,
    /// `succeeded` or `failed`.
    pub status: String,
    pub error_code: Option<String>,
    pub input_tokens: i32,
    pub output_tokens: i32,
    pub latency_ms: i32,
    /// Knowledge passages the step was given.
    #[schema(value_type = Option<Vec<Object>>)]
    pub sources: Option<serde_json::Value>,
    /// Tools the step used.
    pub tools_used: Vec<crate::tool_use::ToolUsed>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// A run with its finished steps.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct RunDetail {
    pub run: RunView,
    pub steps: Vec<RunStepView>,
    pub can_cancel: bool,
}

/// The `workflows` setting.
///
/// # Errors
/// Database errors.
pub async fn rules(conn: &mut PgConnection) -> Result<WorkflowRules, TenancyError> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM platform_settings WHERE key = 'workflows'")
            .fetch_optional(conn)
            .await?;
    Ok(value
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or(WorkflowRules {
            max_steps: 10,
            max_active_runs_per_org: 3,
            max_runs_per_day_per_org: 100,
            max_schedules_per_org: default_max_schedules(),
        }))
}

pub(crate) async fn open(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<(Transaction<'static, Postgres>, Access), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_in(Permission::WorkflowRead, workspace_id)
        || !crate::workspaces::exists(&mut tx, tenant_id, workspace_id).await?
    {
        return Err(TenancyError::NotFound);
    }
    require_module(&mut tx, tenant_id, keys::WORKFLOWS).await?;
    Ok((tx, access))
}

pub(crate) fn plain(text: &str, max: usize, field: &'static str) -> Result<String, TenancyError> {
    let text = text.trim();
    if text.chars().count() > max
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(TenancyError::field(field, "invalid"));
    }
    Ok(text.to_owned())
}

/// Checks the steps: how many, their instructions, and that each agent is
/// in this workspace.
async fn check_steps(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
    steps: &[StepInput],
) -> Result<Vec<StepInput>, TenancyError> {
    let rules = rules(&mut *conn).await?;
    if steps.is_empty() {
        return Err(TenancyError::field("steps", "required"));
    }
    if i64::try_from(steps.len()).unwrap_or(i64::MAX) > rules.max_steps {
        return Err(TenancyError::field("steps", "too_many"));
    }
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        let instruction = plain(&step.instruction, INSTRUCTION_MAX, "steps")?;
        if instruction.is_empty() {
            return Err(TenancyError::field("steps", "instruction_required"));
        }
        out.push(StepInput {
            agent_id: step.agent_id,
            instruction,
        });
    }
    let ids: Vec<Uuid> = out.iter().map(|s| s.agent_id).collect();
    let found: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT id) FROM agents
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = ANY($3)",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&ids)
    .fetch_one(&mut *conn)
    .await?;
    let mut distinct = ids.clone();
    distinct.sort_unstable();
    distinct.dedup();
    if found != i64::try_from(distinct.len()).unwrap_or(0) {
        return Err(TenancyError::field("steps", "agent_missing"));
    }
    Ok(out)
}

const WORKFLOW_SELECT: &str = "SELECT w.id, w.workspace_id, w.name, w.description, w.current_version,
        w.updated_at, v.steps,
        (SELECT coalesce(jsonb_object_agg(a.id, a.name), '{}'::jsonb) FROM agents a
          WHERE a.tenant_id = w.tenant_id
            AND a.id IN (SELECT (s->>'agent_id')::uuid FROM jsonb_array_elements(v.steps) s)) AS agent_names
   FROM workflows w
   JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version
  WHERE w.tenant_id = $1 AND w.workspace_id = $2 ";

fn workflow_view(r: &PgRow, can_manage: bool, can_run: bool) -> Result<WorkflowView, TenancyError> {
    let steps: sqlx::types::Json<Vec<StepInput>> = r.try_get("steps")?;
    let names: sqlx::types::Json<std::collections::HashMap<Uuid, String>> =
        r.try_get("agent_names")?;
    Ok(WorkflowView {
        id: r.try_get("id")?,
        workspace_id: r.try_get("workspace_id")?,
        name: r.try_get("name")?,
        description: r.try_get("description")?,
        version: r.try_get("current_version")?,
        steps: steps
            .0
            .into_iter()
            .map(|s| StepView {
                agent_name: names.0.get(&s.agent_id).cloned(),
                agent_id: s.agent_id,
                instruction: s.instruction,
            })
            .collect(),
        updated_at: r.try_get("updated_at")?,
        can_manage,
        can_run,
    })
}

async fn load(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
    workflow_id: Uuid,
    access: &Access,
) -> Result<WorkflowView, TenancyError> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{WORKFLOW_SELECT} AND w.id = $3"
    )))
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(workflow_id)
    .fetch_optional(conn)
    .await?
    .ok_or(TenancyError::NotFound)?;
    workflow_view(
        &row,
        access.can_in(Permission::WorkflowManage, workspace_id),
        access.can_in(Permission::WorkflowRun, workspace_id),
    )
}

/// A workspace's workflows, by name.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<WorkflowList, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let manage = access.can_in(Permission::WorkflowManage, workspace_id);
    let run = access.can_in(Permission::WorkflowRun, workspace_id);
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{WORKFLOW_SELECT} ORDER BY w.name"
    )))
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    let rules = rules(&mut tx).await?;
    tx.commit().await?;
    Ok(WorkflowList {
        workflows: rows
            .iter()
            .map(|r| workflow_view(r, manage, run))
            .collect::<Result<_, _>>()?,
        can_manage: manage,
        rules,
    })
}

/// One workflow.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn get(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    workflow_id: Uuid,
) -> Result<WorkflowView, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let view = load(&mut tx, tenant_id, workspace_id, workflow_id, &access).await?;
    tx.commit().await?;
    Ok(view)
}

/// A step of a published workflow template, for one workspace.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TemplateStepChoice {
    pub instruction: String,
    /// The agent template the step was written for, if any.
    pub agent_template_id: Option<Uuid>,
    /// An agent in this workspace made from that agent template.
    pub suggested_agent_id: Option<Uuid>,
}

/// A published workflow template, to start a workflow from.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct WorkflowTemplateChoice {
    pub id: Uuid,
    #[schema(value_type = Object)]
    pub name: crate::modules::Localized,
    #[schema(value_type = Object)]
    pub description: crate::modules::Localized,
    pub steps: Vec<TemplateStepChoice>,
}

/// A template as stored: id, name, description, steps.
type TemplateRow = (
    Uuid,
    sqlx::types::Json<crate::modules::Localized>,
    sqlx::types::Json<crate::modules::Localized>,
    sqlx::types::Json<Vec<TemplateStep>>,
);

#[derive(Deserialize)]
struct TemplateStep {
    instruction: String,
    #[serde(default)]
    agent_template_id: Option<Uuid>,
}

/// Published workflow templates, with an agent of this workspace suggested
/// for each step where one was made from the step's agent template.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn templates(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<Vec<WorkflowTemplateChoice>, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id, workspace_id).await?;
    let rows: Vec<TemplateRow> = sqlx::query_as(
        "SELECT id, name, description, steps FROM workflow_templates
          WHERE published ORDER BY sort_order, created_at",
    )
    .fetch_all(&mut *tx)
    .await?;
    let made: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT DISTINCT ON (v.template_id) v.template_id, a.id
           FROM agent_versions v
           JOIN agents a ON a.tenant_id = v.tenant_id AND a.id = v.agent_id
          WHERE a.tenant_id = $1 AND a.workspace_id = $2 AND v.template_id IS NOT NULL
          ORDER BY v.template_id, a.created_at",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, description, steps)| WorkflowTemplateChoice {
            id,
            name: name.0,
            description: description.0,
            steps: steps
                .0
                .into_iter()
                .map(|s| TemplateStepChoice {
                    suggested_agent_id: s
                        .agent_template_id
                        .and_then(|t| made.iter().find(|(m, _)| *m == t).map(|(_, a)| *a)),
                    instruction: s.instruction,
                    agent_template_id: s.agent_template_id,
                })
                .collect(),
        })
        .collect())
}

async fn insert_version(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    workflow_id: Uuid,
    version: i32,
    steps: &[StepInput],
    actor: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO workflow_versions (id, tenant_id, workflow_id, version, steps, created_by)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(workflow_id)
    .bind(version)
    .bind(sqlx::types::Json(steps))
    .bind(actor)
    .execute(&mut **tx)
    .await
    .map(|_| ())
}

/// Creates a workflow (needs `workflow.manage`).
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, validation errors (`name`,
/// `description`, `steps`), `Conflict("workflow_exists")`.
pub async fn create(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    input: &WorkflowInput,
    meta: &RequestMeta,
) -> Result<WorkflowView, TenancyError> {
    let name = validate_name(&input.name)?;
    let description = plain(&input.description, DESCRIPTION_MAX, "description")?;
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    if !access.can_in(Permission::WorkflowManage, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    let steps = check_steps(&mut tx, tenant_id, workspace_id, &input.steps).await?;
    if let Some(template) = input.template_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM workflow_templates WHERE id = $1 AND published)",
        )
        .bind(template)
        .fetch_one(&mut *tx)
        .await?;
        if !ok {
            return Err(TenancyError::field("template_id", "invalid"));
        }
    }
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO workflows (id, tenant_id, workspace_id, name, description, created_by, template_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (tenant_id, workspace_id, name) DO NOTHING",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&name)
    .bind(&description)
    .bind(actor)
    .bind(input.template_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(TenancyError::Conflict("workflow_exists"));
    }
    insert_version(&mut tx, tenant_id, id, 1, &steps, actor).await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "workflow.created",
            target_type: "workflow",
            target_id: Some(id.to_string()),
            metadata: json!({ "name": name, "steps": steps.len(), "template_id": input.template_id }),
        },
        meta,
    )
    .await?;
    let view = load(&mut tx, tenant_id, workspace_id, id, &access).await?;
    tx.commit().await?;
    Ok(view)
}

/// Saves changes (needs `workflow.manage`). Different steps add a version.
///
/// # Errors
/// As [`create`], plus `Conflict("version_changed")` for a stale
/// `base_version`.
pub async fn update(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    workflow_id: Uuid,
    input: &WorkflowUpdate,
    meta: &RequestMeta,
) -> Result<WorkflowView, TenancyError> {
    let name = validate_name(&input.name)?;
    let description = plain(&input.description, DESCRIPTION_MAX, "description")?;
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    if !access.can_in(Permission::WorkflowManage, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    let current: Option<(i32, sqlx::types::Json<Vec<StepInput>>)> = sqlx::query_as(
        "SELECT w.current_version, v.steps
           FROM workflows w
           JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version
          WHERE w.tenant_id = $1 AND w.workspace_id = $2 AND w.id = $3
          FOR UPDATE OF w",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(workflow_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (version, old_steps) = current.ok_or(TenancyError::NotFound)?;
    if input.base_version.is_some_and(|b| b != version) {
        return Err(TenancyError::Conflict("version_changed"));
    }
    let steps = check_steps(&mut tx, tenant_id, workspace_id, &input.steps).await?;
    let new_version = if steps == old_steps.0 {
        version
    } else {
        insert_version(&mut tx, tenant_id, workflow_id, version + 1, &steps, actor).await?;
        version + 1
    };
    let renamed = sqlx::query(
        "UPDATE workflows SET name = $4, description = $5, current_version = $6, updated_at = now()
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3
            AND NOT EXISTS (SELECT 1 FROM workflows o
                             WHERE o.tenant_id = $1 AND o.workspace_id = $2 AND o.name = $4
                               AND o.id <> $3)",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(workflow_id)
    .bind(&name)
    .bind(&description)
    .bind(new_version)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if renamed == 0 {
        return Err(TenancyError::Conflict("workflow_exists"));
    }
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "workflow.updated",
            target_type: "workflow",
            target_id: Some(workflow_id.to_string()),
            metadata: json!({ "name": name, "version": new_version, "steps": steps.len() }),
        },
        meta,
    )
    .await?;
    let view = load(&mut tx, tenant_id, workspace_id, workflow_id, &access).await?;
    tx.commit().await?;
    Ok(view)
}

const RUN_SELECT: &str = "SELECT r.id, r.workflow_id, w.name AS workflow_name, r.version, r.input,
        r.status, r.step_count, r.steps_done, r.output, r.error_code,
        u.display_name AS started_by_name, r.schedule_id, r.created_at, r.finished_at, r.started_by
   FROM workflow_runs r
   JOIN workflows w ON w.tenant_id = r.tenant_id AND w.id = r.workflow_id
   LEFT JOIN users u ON u.id = r.started_by
  WHERE r.tenant_id = $1 AND r.workspace_id = $2 ";

fn run_view(r: &PgRow) -> Result<RunView, sqlx::Error> {
    Ok(RunView {
        id: r.try_get("id")?,
        workflow_id: r.try_get("workflow_id")?,
        workflow_name: r.try_get("workflow_name")?,
        version: r.try_get("version")?,
        input: r.try_get("input")?,
        status: r.try_get("status")?,
        step_count: r.try_get("step_count")?,
        steps_done: r.try_get("steps_done")?,
        output: r.try_get("output")?,
        error_code: r.try_get("error_code")?,
        started_by_name: r.try_get("started_by_name")?,
        schedule_id: r.try_get("schedule_id")?,
        created_at: r.try_get("created_at")?,
        finished_at: r.try_get("finished_at")?,
    })
}

/// Starts a run inside the caller's transaction, after the run permission,
/// credits and the organization's limits.
pub(crate) async fn insert_run(
    tx: &mut Transaction<'static, Postgres>,
    access: &Access,
    workspace_id: Uuid,
    workflow_id: Uuid,
    input: &str,
    schedule_id: Option<Uuid>,
    meta: &RequestMeta,
) -> Result<Uuid, TenancyError> {
    let tenant_id = access.tenant_id;
    let actor = access.user_id;
    if !access.can_in(Permission::WorkflowRun, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    crate::credits::require_credits(&mut *tx, tenant_id).await?;
    // One start at a time per organization, so the limits hold.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('workflow-runs:' || $1::text, 0))")
        .bind(tenant_id)
        .execute(&mut **tx)
        .await?;
    let rules = rules(&mut *tx).await?;
    let (active, today): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status IN ('queued', 'running')),
                count(*) FILTER (WHERE created_at > now() - interval '24 hours')
           FROM workflow_runs WHERE tenant_id = $1",
    )
    .bind(tenant_id)
    .fetch_one(&mut **tx)
    .await?;
    if active >= rules.max_active_runs_per_org {
        return Err(TenancyError::Conflict("too_many_active_runs"));
    }
    if today >= rules.max_runs_per_day_per_org {
        return Err(TenancyError::Conflict("daily_run_limit"));
    }
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO workflow_runs (id, tenant_id, workspace_id, workflow_id, version, input,
                                    step_count, started_by, schedule_id)
         SELECT $1, w.tenant_id, w.workspace_id, w.id, w.current_version, $5,
                jsonb_array_length(v.steps), $6, $7
           FROM workflows w
           JOIN workflow_versions v ON v.workflow_id = w.id AND v.version = w.current_version
          WHERE w.tenant_id = $2 AND w.workspace_id = $3 AND w.id = $4",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(workflow_id)
    .bind(input)
    .bind(actor)
    .bind(schedule_id)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(TenancyError::NotFound);
    }
    audit::record(
        tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "workflow.run_started",
            target_type: "workflow_run",
            target_id: Some(id.to_string()),
            metadata: json!({ "workflow_id": workflow_id, "schedule_id": schedule_id }),
        },
        meta,
    )
    .await?;
    Ok(id)
}

/// Starts a run of a workflow's current version (needs `workflow.run`).
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, `InsufficientCredits`;
/// validation errors on `input`; `Conflict("too_many_active_runs")` or
/// `Conflict("daily_run_limit")` at the organization's limits.
pub async fn start_run(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    workflow_id: Uuid,
    input: &str,
    meta: &RequestMeta,
) -> Result<RunView, TenancyError> {
    let input = plain(input, INPUT_MAX, "input")?;
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let id = insert_run(
        &mut tx,
        &access,
        workspace_id,
        workflow_id,
        &input,
        None,
        meta,
    )
    .await?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{RUN_SELECT} AND r.id = $3")))
        .bind(tenant_id)
        .bind(workspace_id)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(run_view(&row)?)
}

/// A workflow's runs, newest first (the last 50).
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn runs(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    workflow_id: Uuid,
) -> Result<Vec<RunView>, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id, workspace_id).await?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{RUN_SELECT} AND r.workflow_id = $3 ORDER BY r.created_at DESC, r.id DESC LIMIT 50"
    )))
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(workflow_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows.iter().map(run_view).collect::<Result<_, _>>()?)
}

/// One run with its finished steps.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn run(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    run_id: Uuid,
) -> Result<RunDetail, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{RUN_SELECT} AND r.id = $3")))
        .bind(tenant_id)
        .bind(workspace_id)
        .bind(run_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(TenancyError::NotFound)?;
    let view = run_view(&row)?;
    let started_by: Option<Uuid> = row.try_get("started_by")?;
    let steps = sqlx::query(
        "SELECT position, agent_name, input, output, status, error_code, input_tokens,
                output_tokens, latency_ms, sources, tools_used, created_at
           FROM workflow_run_steps WHERE tenant_id = $1 AND run_id = $2 ORDER BY position",
    )
    .bind(tenant_id)
    .bind(run_id)
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(RunStepView {
            position: r.try_get("position")?,
            agent_name: r.try_get("agent_name")?,
            input: r.try_get("input")?,
            output: r.try_get("output")?,
            status: r.try_get("status")?,
            error_code: r.try_get("error_code")?,
            input_tokens: r.try_get("input_tokens")?,
            output_tokens: r.try_get("output_tokens")?,
            latency_ms: r.try_get("latency_ms")?,
            sources: r.try_get("sources")?,
            tools_used: crate::tool_use::read(r.try_get("tools_used")?),
            created_at: r.try_get("created_at")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    tx.commit().await?;
    let active = matches!(view.status.as_str(), "queued" | "running");
    Ok(RunDetail {
        can_cancel: active && can_cancel(&access, workspace_id, actor, started_by),
        run: view,
        steps,
    })
}

/// Whoever started a run may cancel it; so may those who manage workflows.
fn can_cancel(access: &Access, workspace_id: Uuid, actor: Uuid, started_by: Option<Uuid>) -> bool {
    access.can_in(Permission::WorkflowManage, workspace_id)
        || (access.can_in(Permission::WorkflowRun, workspace_id) && started_by == Some(actor))
}

/// Cancels a run that hasn't finished. A step already running finishes,
/// but nothing after it runs.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, `Conflict("run_finished")`.
pub async fn cancel_run(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    run_id: Uuid,
    meta: &RequestMeta,
) -> Result<(), TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let row: Option<(String, Option<Uuid>)> = sqlx::query_as(
        "SELECT status, started_by FROM workflow_runs
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(run_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (status, started_by) = row.ok_or(TenancyError::NotFound)?;
    if !can_cancel(&access, workspace_id, actor, started_by) {
        return Err(TenancyError::Forbidden);
    }
    if !matches!(status.as_str(), "queued" | "running") {
        return Err(TenancyError::Conflict("run_finished"));
    }
    sqlx::query(
        "UPDATE workflow_runs SET status = 'cancelled', finished_at = now(), updated_at = now(),
                lease_until = NULL, lease_token = NULL
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(run_id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "workflow.run_cancelled",
            target_type: "workflow_run",
            target_id: Some(run_id.to_string()),
            metadata: json!({}),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---------- the worker's side ----------

/// What a step is given: its instruction with `{{input}}` and `{{previous}}`
/// filled in. Without either, the previous answer (or the input, for the
/// first step) follows the instruction.
#[must_use]
pub fn render(instruction: &str, input: &str, previous: Option<&str>) -> String {
    let previous: String = previous
        .unwrap_or(input)
        .chars()
        .take(PREVIOUS_MAX)
        .collect();
    if instruction.contains("{{input}}") || instruction.contains("{{previous}}") {
        // `{{previous}}` first, so an answer that happens to contain
        // `{{input}}` isn't expanded again.
        let mut out = String::new();
        for (i, part) in instruction.split("{{previous}}").enumerate() {
            if i > 0 {
                out.push('\u{0}');
            }
            out.push_str(&part.replace("{{input}}", input));
        }
        out.replace('\u{0}', &previous)
    } else if previous.trim().is_empty() {
        instruction.to_owned()
    } else {
        format!("{instruction}\n\n{previous}")
    }
}

/// A run claimed by a worker.
#[derive(Clone, Debug)]
pub struct Claim {
    pub run_id: Uuid,
    pub tenant_id: Uuid,
    pub started_by: Option<Uuid>,
    pub lease_token: Uuid,
}

impl Claim {
    fn actor(&self) -> Uuid {
        self.started_by.unwrap_or_else(Uuid::nil)
    }
}

/// Claims the next due run (across organizations) for `lease_seconds`.
///
/// # Errors
/// Database errors.
pub async fn claim(pool: &PgPool, lease_seconds: i32) -> Result<Option<Claim>, TenancyError> {
    let row: Option<(Uuid, Uuid, Option<Uuid>, Uuid)> =
        sqlx::query_as("SELECT * FROM claim_workflow_run($1)")
            .bind(lease_seconds)
            .fetch_optional(pool)
            .await?;
    Ok(
        row.map(|(run_id, tenant_id, started_by, lease_token)| Claim {
            run_id,
            tenant_id,
            started_by,
            lease_token,
        }),
    )
}

/// The next step of a claimed run, ready to call its agent's model.
#[derive(Clone, Debug)]
pub struct StepJob {
    pub workspace_id: Uuid,
    pub position: i32,
    pub agent_id: Uuid,
    pub agent_name: String,
    pub agent_version: i32,
    pub instructions: String,
    /// `None`: the default model.
    pub model_id: Option<Uuid>,
    /// What the step is given.
    pub message: String,
    /// The agent uses knowledge: passages matching the message's words.
    pub passages: Option<Vec<Passage>>,
    /// Tools the agent may call (empty without the tools module).
    pub tool_ids: Vec<Uuid>,
}

async fn fail_run(
    tx: &mut Transaction<'static, Postgres>,
    claim: &Claim,
    code: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE workflow_runs SET status = 'failed', error_code = $3, finished_at = now(),
                updated_at = now(), lease_until = NULL, lease_token = NULL
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(claim.tenant_id)
    .bind(claim.run_id)
    .bind(code)
    .execute(&mut **tx)
    .await
    .map(|_| ())
}

/// A run as the worker reads it: workspace, input, steps done, the
/// version's steps, status, lease.
type RunState = (
    Uuid,
    String,
    i32,
    sqlx::types::Json<Vec<StepInput>>,
    String,
    Option<Uuid>,
);

/// A step's agent: name, version, instructions, model, knowledge, tools.
type AgentSetup = (String, i32, String, Option<Uuid>, bool, Vec<Uuid>);

/// Loads the next step of a claimed run. `None` when there is nothing to
/// call: the run was cancelled or finished meanwhile, or it can't go on (its
/// agent was removed, no credits), in which case it is marked failed.
///
/// # Errors
/// Database errors.
pub async fn load_step(pool: &PgPool, claim: &Claim) -> Result<Option<StepJob>, TenancyError> {
    let mut tx = context::scoped(pool, claim.actor(), Some(claim.tenant_id)).await?;
    let row: Option<RunState> = sqlx::query_as(
        "SELECT r.workspace_id, r.input, r.steps_done, v.steps, r.status, r.lease_token
               FROM workflow_runs r
               JOIN workflow_versions v ON v.workflow_id = r.workflow_id AND v.version = r.version
              WHERE r.tenant_id = $1 AND r.id = $2",
    )
    .bind(claim.tenant_id)
    .bind(claim.run_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((workspace_id, input, done, steps, status, token)) = row else {
        return Ok(None);
    };
    if status != "running" || token != Some(claim.lease_token) {
        return Ok(None);
    }
    let position = done + 1;
    let Some(step) = usize::try_from(done).ok().and_then(|i| steps.0.get(i)) else {
        return Ok(None);
    };
    match crate::credits::require_credits(&mut tx, claim.tenant_id).await {
        Err(TenancyError::InsufficientCredits) => {
            fail_run(&mut tx, claim, "insufficient_credits").await?;
            tx.commit().await?;
            return Ok(None);
        }
        other => other?,
    }
    let agent: Option<AgentSetup> = sqlx::query_as(
        "SELECT a.name, a.current_version, v.instructions, v.model_id, v.use_knowledge, v.tool_ids
           FROM agents a JOIN agent_versions v ON v.agent_id = a.id AND v.version = a.current_version
          WHERE a.tenant_id = $1 AND a.workspace_id = $2 AND a.id = $3",
    )
    .bind(claim.tenant_id)
    .bind(workspace_id)
    .bind(step.agent_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((agent_name, agent_version, instructions, model_id, use_knowledge, tool_ids)) = agent
    else {
        fail_run(&mut tx, claim, "agent_missing").await?;
        tx.commit().await?;
        return Ok(None);
    };
    let previous: Option<String> = if done == 0 {
        None
    } else {
        sqlx::query_scalar(
            "SELECT output FROM workflow_run_steps
              WHERE tenant_id = $1 AND run_id = $2 AND position = $3",
        )
        .bind(claim.tenant_id)
        .bind(claim.run_id)
        .bind(done)
        .fetch_optional(&mut *tx)
        .await?
    };
    let message = render(&step.instruction, &input, previous.as_deref());
    let enabled = crate::modules::enabled(&mut tx, claim.tenant_id).await?;
    let tool_ids = if enabled.iter().any(|k| k == keys::TOOLS) {
        tool_ids
    } else {
        Vec::new()
    };
    let passages = if use_knowledge && enabled.iter().any(|k| k == keys::KNOWLEDGE) {
        Some(
            knowledge::search(
                &mut tx,
                claim.tenant_id,
                workspace_id,
                &message,
                knowledge::SEARCH_LIMIT * 2,
            )
            .await?,
        )
    } else {
        None
    };
    tx.commit().await?;
    Ok(Some(StepJob {
        workspace_id,
        position,
        agent_id: step.agent_id,
        agent_name,
        agent_version,
        instructions,
        model_id,
        message,
        passages,
        tool_ids,
    }))
}

/// How a step's model call went.
#[derive(Clone, Debug)]
pub struct StepOutcome<'a> {
    pub output: &'a str,
    /// The model that was called (`None` when none could be).
    pub model_id: Option<Uuid>,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub latency_ms: u32,
    /// `None` when it worked.
    pub error: Option<&'a str>,
    /// The error may pass (provider busy or down): try again later.
    pub retryable: bool,
    pub sources: &'a [crate::chat::SourceView],
    pub tools_used: &'a [crate::tool_use::ToolUsed],
    pub tool_calls: &'a [crate::tool_use::ToolCallRecord],
}

/// What happened to the run after a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepResult {
    /// More steps to go.
    Next,
    Succeeded,
    /// The step will be tried again later.
    Retrying,
    Failed,
    /// The run was cancelled or taken over meanwhile; nothing was saved
    /// but the usage.
    Dropped,
}

/// Records a step's model call (usage and credits, always) and moves the
/// run on: to the next step, to done, to a later try, or to failed.
///
/// # Errors
/// Database errors.
pub async fn finish_step(
    pool: &PgPool,
    claim: &Claim,
    job: &StepJob,
    outcome: &StepOutcome<'_>,
) -> Result<StepResult, TenancyError> {
    let mut tx = context::scoped(pool, claim.actor(), Some(claim.tenant_id)).await?;
    if let Some(model_id) = outcome.model_id {
        let usage_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO ai_usage (id, model_id, tenant_id, workspace_id, user_id, purpose,
                                   input_tokens, output_tokens, cost_usd, latency_ms, status, error_code,
                                   agent_id, source_id)
             SELECT $1, m.id, $3, $4, $5, 'workflow', $6, $7,
                    round(($6::numeric * m.input_price + $7::numeric * m.output_price) / 1000000, 8),
                    $8, CASE WHEN $9::text IS NULL THEN 'ok' ELSE 'error' END, $9, $10, $11
               FROM ai_models m WHERE m.id = $2",
        )
        .bind(usage_id)
        .bind(model_id)
        .bind(claim.tenant_id)
        .bind(job.workspace_id)
        .bind(claim.started_by)
        .bind(i32::try_from(outcome.input_tokens).unwrap_or(i32::MAX))
        .bind(i32::try_from(outcome.output_tokens).unwrap_or(i32::MAX))
        .bind(i32::try_from(outcome.latency_ms).unwrap_or(i32::MAX))
        .bind(outcome.error)
        .bind(job.agent_id)
        .bind(claim.run_id)
        .execute(&mut *tx)
        .await?;
        crate::credits::charge_usage(
            &mut tx,
            claim.tenant_id,
            job.workspace_id,
            claim.started_by,
            usage_id,
        )
        .await?;
    }
    // Calls happened whatever becomes of the run: keep them.
    crate::tool_use::record(
        &mut tx,
        &crate::tool_use::CallSource {
            tenant_id: claim.tenant_id,
            workspace_id: job.workspace_id,
            agent_id: Some(job.agent_id),
            source: "workflow",
            source_id: Some(claim.run_id),
            user_id: claim.started_by,
        },
        outcome.tool_calls,
    )
    .await?;
    let state: Option<(String, Option<Uuid>, i32, i32, i32)> = sqlx::query_as(
        "SELECT status, lease_token, steps_done, step_count, attempts FROM workflow_runs
          WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(claim.tenant_id)
    .bind(claim.run_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((status, token, done, count, attempts)) = state else {
        tx.commit().await?;
        return Ok(StepResult::Dropped);
    };
    if status != "running" || token != Some(claim.lease_token) || done + 1 != job.position {
        tx.commit().await?;
        return Ok(StepResult::Dropped);
    }
    if outcome.error.is_some() && outcome.retryable && attempts + 1 < MAX_ATTEMPTS {
        // Wait 30 s, then 60 s.
        sqlx::query(
            "UPDATE workflow_runs SET attempts = attempts + 1,
                    next_attempt_at = now() + make_interval(secs => 30 * (attempts + 1)),
                    lease_until = NULL, lease_token = NULL, updated_at = now()
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(claim.tenant_id)
        .bind(claim.run_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(StepResult::Retrying);
    }
    sqlx::query(
        "INSERT INTO workflow_run_steps (id, tenant_id, run_id, position, agent_id, agent_name,
                                         agent_version, input, output, status, error_code, model_id,
                                         input_tokens, output_tokens, latency_ms, sources, tools_used)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
    )
    .bind(Uuid::now_v7())
    .bind(claim.tenant_id)
    .bind(claim.run_id)
    .bind(job.position)
    .bind(job.agent_id)
    .bind(&job.agent_name)
    .bind(job.agent_version)
    .bind(&job.message)
    .bind(outcome.output)
    .bind(if outcome.error.is_none() {
        "succeeded"
    } else {
        "failed"
    })
    .bind(outcome.error)
    .bind(outcome.model_id)
    .bind(i32::try_from(outcome.input_tokens).unwrap_or(i32::MAX))
    .bind(i32::try_from(outcome.output_tokens).unwrap_or(i32::MAX))
    .bind(i32::try_from(outcome.latency_ms).unwrap_or(i32::MAX))
    .bind((!outcome.sources.is_empty()).then_some(sqlx::types::Json(outcome.sources)))
    .bind(crate::tool_use::stored(outcome.tools_used))
    .execute(&mut *tx)
    .await?;
    let result = if let Some(code) = outcome.error {
        fail_run(&mut tx, claim, code).await?;
        StepResult::Failed
    } else if job.position >= count {
        sqlx::query(
            "UPDATE workflow_runs SET status = 'succeeded', steps_done = $3, output = $4,
                    finished_at = now(), updated_at = now(), attempts = 0,
                    lease_until = NULL, lease_token = NULL
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(claim.tenant_id)
        .bind(claim.run_id)
        .bind(job.position)
        .bind(outcome.output)
        .execute(&mut *tx)
        .await?;
        StepResult::Succeeded
    } else {
        sqlx::query(
            "UPDATE workflow_runs SET steps_done = $3, attempts = 0, next_attempt_at = now(),
                    updated_at = now(), lease_until = NULL, lease_token = NULL
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(claim.tenant_id)
        .bind(claim.run_id)
        .bind(job.position)
        .execute(&mut *tx)
        .await?;
        StepResult::Next
    };
    tx.commit().await?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_get_the_input_and_the_previous_answer() {
        assert_eq!(
            render("Summarize.", "long text", None),
            "Summarize.\n\nlong text"
        );
        assert_eq!(
            render("Translate to Bangla.", "x", Some("Hello")),
            "Translate to Bangla.\n\nHello"
        );
        assert_eq!(
            render("Q: {{input}}\nDraft: {{previous}}", "why?", Some("because")),
            "Q: why?\nDraft: because"
        );
        // The first step's {{previous}} is the input.
        assert_eq!(render("Fix: {{previous}}", "teh", None), "Fix: teh");
        // An answer containing a placeholder isn't expanded again.
        assert_eq!(
            render("{{previous}} / {{input}}", "in", Some("{{input}}")),
            "{{input}} / in"
        );
        assert_eq!(render("Just this.", "", None), "Just this.");
    }
}
