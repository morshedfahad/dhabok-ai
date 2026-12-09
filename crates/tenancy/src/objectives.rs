//! Objectives: goals given to the Master AI CEO (workforce Phase 4).
//!
//! A person writes a goal. The worker asks the planner model for a plan
//! ([`workforce::plan::PlanV1`]) built only from what the organization has
//! (its capabilities and the workspace's agents), checks it and stores it.
//! The person reads the plan and confirms it: the Agent Factory reuses an
//! existing agent for each task where one offers the needed capabilities,
//! and sets up a new agent only where none does; the tasks are registered
//! and the objective runs ([`crate::tasks`]). Nothing about any business is known
//! here: capabilities, agents and plans are data.
//!
//! Needs the `workforce` module; `objective.read` in the workspace to look,
//! `objective.run` to start, confirm, plan again or cancel one's own,
//! `objective.manage` for anyone's; confirming a plan that sets up agents
//! also needs `agent.manage`. Every planner call is recorded and charged.
//! Starts, confirmations and cancellations are audited.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;
use workforce::plan::{self, AgentChoice, Issue, PlanV1, Registry};
use workforce::planner::{AgentInfo, CapabilityInfo};

use crate::access::{Access, Permission};
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::modules::{keys, require_module};
use crate::tenants::require_member;

/// Longest goal.
pub const GOAL_MAX: usize = 20_000;
/// Largest budget, in credits.
pub const BUDGET_MAX: f64 = 1_000_000_000.0;
/// Objectives being planned at once per organization.
pub const MAX_PLANNING_PER_ORG: i64 = 3;
/// Objectives started per organization in 24 hours.
pub const MAX_PER_DAY_PER_ORG: i64 = 50;

/// The workforce limits staff set (Admin Portal → AI Workforce); the
/// defaults when unset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct WorkforceLimits {
    #[serde(default = "default_per_day")]
    pub max_objectives_per_day_per_org: i64,
    #[serde(default = "default_planning")]
    pub max_planning_per_org: i64,
    #[serde(default = "default_parallel")]
    pub max_parallel_tasks_per_org: i64,
}

const fn default_per_day() -> i64 {
    MAX_PER_DAY_PER_ORG
}

const fn default_planning() -> i64 {
    MAX_PLANNING_PER_ORG
}

const fn default_parallel() -> i64 {
    crate::tasks::TENANT_CAP as i64
}

impl Default for WorkforceLimits {
    fn default() -> Self {
        Self {
            max_objectives_per_day_per_org: MAX_PER_DAY_PER_ORG,
            max_planning_per_org: MAX_PLANNING_PER_ORG,
            max_parallel_tasks_per_org: default_parallel(),
        }
    }
}

/// Reads the workforce limits.
///
/// # Errors
/// Database errors.
pub async fn limits(conn: &mut PgConnection) -> Result<WorkforceLimits, sqlx::Error> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM platform_settings WHERE key = 'workforce'")
            .fetch_optional(conn)
            .await?;
    Ok(value
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default())
}
/// Planner tries for a passing reason (busy, unreachable).
pub const MAX_ATTEMPTS: i32 = 3;

/// An objective, as listed.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ObjectiveView {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub goal: String,
    /// 1 suggest only · 2 plan, then a person confirms.
    pub autonomy: i16,
    /// `planning`, `awaiting_confirmation`, `confirmed`, `running`, `waiting`,
    /// `completed`, `failed` or `cancelled`.
    pub status: String,
    pub plan_version: i32,
    /// Credits; `None`: no budget.
    pub budget: Option<f64>,
    /// Credits used so far (planning included).
    pub spent: f64,
    pub error_code: Option<String>,
    pub started_by: Option<Uuid>,
    pub started_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub planned_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub confirmed_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
}

/// A workspace's objectives (the last 50) and what the caller may do.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ObjectiveList {
    pub objectives: Vec<ObjectiveView>,
    pub can_run: bool,
}

/// A registered task.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TaskView {
    pub id: Uuid,
    pub plan_key: String,
    pub position: i32,
    pub title: String,
    pub instruction: String,
    /// `None` when the agent was removed since.
    pub agent_id: Option<Uuid>,
    pub agent_name: Option<String>,
    pub agent_version: Option<i32>,
    /// The factory set the agent up for this task (otherwise it reused one).
    pub agent_created: bool,
    pub capability_keys: Vec<String>,
    pub estimated_credits: Option<f64>,
    /// One of the ten task states; `registered` until tasks run.
    pub state: String,
    /// Keys of the tasks it waits for.
    pub depends_on: Vec<String>,
    pub output: Option<String>,
    pub error_code: Option<String>,
}

/// A call an agent asked to make, waiting for (or given) a person's approval.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ApprovalView {
    pub id: Uuid,
    pub task_id: Uuid,
    pub tool_key: String,
    /// The tool's name by language.
    #[schema(value_type = Object)]
    pub tool_name: serde_json::Value,
    /// Exactly what the agent asked to send.
    #[schema(value_type = Object)]
    pub arguments: serde_json::Value,
    /// `pending`, `approved`, `rejected`, `expired` or `cancelled`.
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
}

/// A decision on an approval.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct DecisionInput {
    /// `true` approves the call; `false` declines it.
    pub approve: bool,
}

/// An agent a plan names, with what is known of it now.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PlanAgent {
    pub id: Uuid,
    pub name: String,
}

/// A call waiting for approval, with the goal it belongs to.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct InboxItem {
    pub objective_id: Uuid,
    pub goal: String,
    pub task_title: String,
    pub approval: ApprovalView,
    /// The caller may approve or decline it.
    pub can_decide: bool,
}

/// Calls waiting for approval in a workspace.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ApprovalInbox {
    pub items: Vec<InboxItem>,
}

/// Calls waiting for approval across a workspace's goals, oldest first
/// (the first 100).
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn inbox(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<ApprovalInbox, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let rows = sqlx::query(
        "SELECT a.id, a.task_id, a.tool_key, a.tool_name, a.arguments, a.status, a.requested_at,
                a.expires_at, NULL::text AS decided_by_name, a.decided_at,
                o.id AS objective_id, o.goal, o.started_by, o.status AS objective_status,
                t.title AS task_title
           FROM approvals a
           JOIN objectives o ON o.tenant_id = a.tenant_id AND o.id = a.objective_id
           JOIN tasks t ON t.tenant_id = a.tenant_id AND t.id = a.task_id
          WHERE a.tenant_id = $1 AND o.workspace_id = $2 AND a.status = 'pending'
            AND a.expires_at > now()
          ORDER BY a.requested_at
          LIMIT 100",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let items = rows
        .iter()
        .map(|r| {
            let started_by: Option<Uuid> = r.try_get("started_by")?;
            let objective_status: String = r.try_get("objective_status")?;
            Ok(InboxItem {
                objective_id: r.try_get("objective_id")?,
                goal: r.try_get("goal")?,
                task_title: r.try_get("task_title")?,
                can_decide: own_or_manage(&access, workspace_id, started_by)
                    && matches!(objective_status.as_str(), "running" | "waiting"),
                approval: ApprovalView {
                    id: r.try_get("id")?,
                    task_id: r.try_get("task_id")?,
                    tool_key: r.try_get("tool_key")?,
                    tool_name: r.try_get("tool_name")?,
                    arguments: r.try_get("arguments")?,
                    status: r.try_get("status")?,
                    requested_at: r.try_get("requested_at")?,
                    expires_at: r.try_get("expires_at")?,
                    decided_by_name: r.try_get("decided_by_name")?,
                    decided_at: r.try_get("decided_at")?,
                },
            })
        })
        .collect::<Result<_, sqlx::Error>>()?;
    Ok(ApprovalInbox { items })
}

/// One objective with its plan and tasks.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ObjectiveDetail {
    pub objective: ObjectiveView,
    /// The checked plan, once there is one.
    pub plan: Option<PlanV1>,
    /// Why the planner's last answer was refused (when planning failed).
    pub issues: Vec<Issue>,
    /// Existing agents the plan uses, by id.
    pub agents: Vec<PlanAgent>,
    pub tasks: Vec<TaskView>,
    /// Calls waiting for approval, and earlier decisions, oldest first.
    pub approvals: Vec<ApprovalView>,
    /// The caller may approve or decline pending calls.
    pub can_decide: bool,
    /// The caller may give the same goal again (it has finished).
    pub can_run_again: bool,
    /// The caller may confirm the plan now.
    pub can_confirm: bool,
    /// Confirming sets up new agents, which the caller may not do.
    pub needs_agent_manage: bool,
    /// The plan proposes new team members: confirming it says yes to them.
    pub hires: bool,
    pub can_cancel: bool,
    pub can_replan: bool,
    /// The conversation with the Master AI CEO after the goal, oldest first.
    pub messages: Vec<ObjectiveMessage>,
}

/// One message in the conversation about a goal.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ObjectiveMessage {
    pub id: Uuid,
    /// `person` (changes asked for) or `ceo` (the plan's understanding).
    pub author: String,
    pub body: String,
    pub author_name: Option<String>,
    pub plan_version: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// Asking for a new plan, optionally saying what to change.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct ReplanInput {
    /// What the person wants changed, up to 4,000 characters.
    #[serde(default)]
    pub changes: Option<String>,
}

/// Longest message in the conversation.
pub const MESSAGE_MAX: usize = 4000;

async fn messages(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    objective_id: Uuid,
) -> Result<Vec<ObjectiveMessage>, sqlx::Error> {
    type Row = (
        Uuid,
        String,
        String,
        Option<String>,
        Option<i32>,
        OffsetDateTime,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT m.id, m.author, m.body, u.display_name, m.plan_version, m.created_at
           FROM objective_messages m LEFT JOIN users u ON u.id = m.user_id
          WHERE m.tenant_id = $1 AND m.objective_id = $2
          ORDER BY m.created_at, m.id
          LIMIT 200",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, author, body, author_name, plan_version, created_at)| ObjectiveMessage {
                id,
                author,
                body,
                author_name,
                plan_version,
                created_at,
            },
        )
        .collect())
}

/// A new objective.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct ObjectiveInput {
    pub goal: String,
    /// 1 suggest only · 2 plan, then confirm (default) · 3 plan and run
    /// without asking, within a budget (which is then required).
    #[serde(default)]
    pub autonomy: Option<i16>,
    /// Most credits the work may use; omit for none.
    #[serde(default)]
    pub budget: Option<f64>,
    /// Sending the same key again returns the objective already started.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

fn invalid(field: &'static str) -> TenancyError {
    TenancyError::field(field, "invalid")
}

pub(crate) struct Checked {
    pub(crate) goal: String,
    pub(crate) autonomy: i16,
    pub(crate) budget: Option<f64>,
    idempotency_key: Option<String>,
}

pub(crate) fn check(input: &ObjectiveInput) -> Result<Checked, TenancyError> {
    let goal = crate::workflows::plain(&input.goal, GOAL_MAX, "goal")?;
    if goal.is_empty() {
        return Err(TenancyError::field("goal", "required"));
    }
    let autonomy = input.autonomy.unwrap_or(2);
    if !matches!(autonomy, 1..=3) {
        return Err(invalid("autonomy"));
    }
    if autonomy == 3 && input.budget.is_none() {
        return Err(TenancyError::field("budget", "required"));
    }
    if let Some(b) = input.budget
        && !(b.is_finite() && b > 0.0 && b <= BUDGET_MAX)
    {
        return Err(invalid("budget"));
    }
    let idempotency_key = match input.idempotency_key.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(k) if k.chars().count() <= 100 && !k.chars().any(char::is_control) => {
            Some(k.to_owned())
        }
        Some(_) => return Err(invalid("idempotency_key")),
    };
    Ok(Checked {
        goal,
        autonomy,
        budget: input.budget,
        idempotency_key,
    })
}

pub(crate) async fn open(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<(Transaction<'static, Postgres>, Access), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_in(Permission::ObjectiveRead, workspace_id)
        || !crate::workspaces::exists(&mut tx, tenant_id, workspace_id).await?
    {
        return Err(TenancyError::NotFound);
    }
    require_module(&mut tx, tenant_id, keys::WORKFORCE).await?;
    Ok((tx, access))
}

const SELECT: &str = "SELECT o.id, o.workspace_id, o.goal, o.autonomy, o.status, o.plan_version,
        o.budget::float8 AS budget, o.spent::float8 AS spent, o.error_code, o.started_by,
        u.display_name AS started_by_name, o.created_at, o.planned_at, o.confirmed_at,
        o.finished_at, o.plan, o.issues
   FROM objectives o LEFT JOIN users u ON u.id = o.started_by
  WHERE o.tenant_id = $1 AND o.workspace_id = $2 ";

fn view(r: &PgRow) -> Result<ObjectiveView, sqlx::Error> {
    Ok(ObjectiveView {
        id: r.try_get("id")?,
        workspace_id: r.try_get("workspace_id")?,
        goal: r.try_get("goal")?,
        autonomy: r.try_get("autonomy")?,
        status: r.try_get("status")?,
        plan_version: r.try_get("plan_version")?,
        budget: r.try_get("budget")?,
        spent: r.try_get("spent")?,
        error_code: r.try_get("error_code")?,
        started_by: r.try_get("started_by")?,
        started_by_name: r.try_get("started_by_name")?,
        created_at: r.try_get("created_at")?,
        planned_at: r.try_get("planned_at")?,
        confirmed_at: r.try_get("confirmed_at")?,
        finished_at: r.try_get("finished_at")?,
    })
}

fn stored_plan(r: &PgRow) -> Result<Option<PlanV1>, sqlx::Error> {
    let raw: Option<sqlx::types::Json<PlanV1>> = r.try_get("plan")?;
    Ok(raw.map(|p| p.0))
}

/// The registry a plan is checked against: the organization's active
/// capabilities (platform and its own) and the workspace's agents, with
/// what the planner is told about them.
struct Known {
    registry: Registry,
    capabilities: Vec<CapabilityInfo>,
    agents: Vec<workforce::matching::Candidate>,
}

async fn known(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<Known, sqlx::Error> {
    // Platform rows and the organization's own (RLS shows only those); an
    // organization's capability with a platform key replaces it.
    let rows = sqlx::query(
        "SELECT DISTINCT ON (key) key,
                coalesce(name->>'en', (SELECT v FROM jsonb_each_text(name) AS e(k, v) LIMIT 1), key) AS name,
                coalesce(description->>'en', '') AS description
           FROM capabilities WHERE status = 'active'
          ORDER BY key, tenant_id NULLS LAST",
    )
    .fetch_all(&mut *conn)
    .await?;
    let capabilities = rows
        .iter()
        .map(|r| {
            Ok(CapabilityInfo {
                key: r.try_get("key")?,
                name: r.try_get("name")?,
                description: r.try_get("description")?,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let agents = crate::agents::candidates(&mut *conn, tenant_id, workspace_id).await?;
    Ok(Known {
        registry: Registry {
            capabilities: capabilities.iter().map(|c| c.key.clone()).collect(),
            agents: agents.iter().map(|a| a.id).collect(),
        },
        capabilities,
        agents,
    })
}

async fn tasks(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    objective_id: Uuid,
) -> Result<Vec<TaskView>, sqlx::Error> {
    sqlx::query(
        "SELECT t.id, t.plan_key, t.position, t.title, t.instruction, t.agent_id, a.name AS agent_name,
                t.agent_version, t.agent_created, t.capability_keys,
                t.estimated_credits::float8 AS estimated_credits, t.state, t.output, t.error_code,
                coalesce((SELECT array_agg(p.plan_key ORDER BY p.plan_key)
                            FROM task_dependencies d JOIN tasks p ON p.id = d.depends_on
                           WHERE d.task_id = t.id), '{}') AS depends_on
           FROM tasks t LEFT JOIN agents a ON a.id = t.agent_id
          WHERE t.tenant_id = $1 AND t.objective_id = $2
          ORDER BY t.position",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .fetch_all(conn)
    .await?
    .iter()
    .map(|r| {
        Ok(TaskView {
            id: r.try_get("id")?,
            plan_key: r.try_get("plan_key")?,
            position: r.try_get("position")?,
            title: r.try_get("title")?,
            instruction: r.try_get("instruction")?,
            agent_id: r.try_get("agent_id")?,
            agent_name: r.try_get("agent_name")?,
            agent_version: r.try_get("agent_version")?,
            agent_created: r.try_get("agent_created")?,
            capability_keys: r.try_get("capability_keys")?,
            estimated_credits: r.try_get("estimated_credits")?,
            state: r.try_get("state")?,
            depends_on: r.try_get("depends_on")?,
            output: r.try_get("output")?,
            error_code: r.try_get("error_code")?,
        })
    })
    .collect()
}

pub(crate) fn own_or_manage(access: &Access, workspace_id: Uuid, started_by: Option<Uuid>) -> bool {
    access.can_in(Permission::ObjectiveManage, workspace_id)
        || (access.can_in(Permission::ObjectiveRun, workspace_id)
            && started_by == Some(access.user_id))
}

fn creates_agents(plan: &PlanV1) -> bool {
    plan.tasks
        .iter()
        .any(|t| matches!(t.agent, AgentChoice::Create(_)))
}

async fn approvals(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    objective_id: Uuid,
) -> Result<Vec<ApprovalView>, TenancyError> {
    let rows = sqlx::query(
        "SELECT a.id, a.task_id, a.tool_key, a.tool_name, a.arguments, a.status, a.requested_at,
                a.expires_at, u.display_name AS decided_by_name, a.decided_at
           FROM approvals a LEFT JOIN users u ON u.id = a.decided_by
          WHERE a.tenant_id = $1 AND a.objective_id = $2
          ORDER BY a.requested_at
          LIMIT 100",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(ApprovalView {
                id: r.try_get("id")?,
                task_id: r.try_get("task_id")?,
                tool_key: r.try_get("tool_key")?,
                tool_name: r.try_get("tool_name")?,
                arguments: r.try_get("arguments")?,
                status: r.try_get("status")?,
                requested_at: r.try_get("requested_at")?,
                expires_at: r.try_get("expires_at")?,
                decided_by_name: r.try_get("decided_by_name")?,
                decided_at: r.try_get("decided_at")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(Into::into)
}

async fn detail(
    conn: &mut PgConnection,
    access: &Access,
    workspace_id: Uuid,
    objective_id: Uuid,
) -> Result<ObjectiveDetail, TenancyError> {
    let tenant_id = access.tenant_id;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} AND o.id = $3")))
        .bind(tenant_id)
        .bind(workspace_id)
        .bind(objective_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(TenancyError::NotFound)?;
    let objective = view(&row)?;
    let plan = stored_plan(&row)?;
    let issues: sqlx::types::Json<Vec<Issue>> = row.try_get("issues")?;
    let used: Vec<Uuid> = plan
        .iter()
        .flat_map(|p| p.tasks.iter())
        .filter_map(|t| match t.agent {
            AgentChoice::Use(id) => Some(id),
            AgentChoice::Create(_) => None,
        })
        .collect();
    let agents = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM agents WHERE tenant_id = $1 AND id = ANY($2) ORDER BY name",
    )
    .bind(tenant_id)
    .bind(&used)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|(id, name)| PlanAgent { id, name })
    .collect();
    let tasks = tasks(&mut *conn, tenant_id, objective_id).await?;
    let approvals = approvals(&mut *conn, tenant_id, objective_id).await?;
    let messages = messages(&mut *conn, tenant_id, objective_id).await?;
    let mine = own_or_manage(access, workspace_id, objective.started_by);
    let awaiting = objective.status == "awaiting_confirmation";
    let needs_agent_manage = awaiting
        && plan.as_ref().is_some_and(creates_agents)
        && !access.can_in(Permission::AgentManage, workspace_id);
    Ok(ObjectiveDetail {
        can_run_again: access.can_in(Permission::ObjectiveRun, workspace_id)
            && matches!(
                objective.status.as_str(),
                "completed" | "failed" | "cancelled"
            ),
        can_decide: mine
            && matches!(objective.status.as_str(), "running" | "waiting")
            && approvals.iter().any(|a| a.status == "pending"),
        approvals,
        can_confirm: awaiting && objective.autonomy >= 2 && mine && !needs_agent_manage,
        needs_agent_manage,
        hires: plan.as_ref().is_some_and(creates_agents),
        can_cancel: mine
            && matches!(
                objective.status.as_str(),
                "planning" | "awaiting_confirmation" | "confirmed" | "running" | "waiting"
            ),
        can_replan: mine
            && matches!(
                objective.status.as_str(),
                "awaiting_confirmation" | "failed"
            ),
        objective,
        plan,
        issues: issues.0,
        agents,
        tasks,
        messages,
    })
}

/// A workspace's objectives, newest first (the last 50).
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<ObjectiveList, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY o.created_at DESC, o.id DESC LIMIT 50"
    )))
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(ObjectiveList {
        objectives: rows.iter().map(view).collect::<Result<_, _>>()?,
        can_run: access.can_in(Permission::ObjectiveRun, workspace_id),
    })
}

/// One objective with its plan and tasks.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn get(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
) -> Result<ObjectiveDetail, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let d = detail(&mut tx, &access, workspace_id, objective_id).await?;
    tx.commit().await?;
    Ok(d)
}

/// Gives the Master AI CEO a goal: planning starts in the worker. Needs
/// `objective.run` and credits.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, `InsufficientCredits`,
/// validation errors; `Conflict("too_many_planning")` or
/// `Conflict("daily_objective_limit")` at the organization's limits.
pub async fn create(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    input: &ObjectiveInput,
    meta: &RequestMeta,
) -> Result<ObjectiveDetail, TenancyError> {
    let c = check(input)?;
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    if !access.can_in(Permission::ObjectiveRun, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    if let Some(key) = &c.idempotency_key {
        let existing: Option<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT id, workspace_id FROM objectives
              WHERE tenant_id = $1 AND started_by = $2 AND idempotency_key = $3",
        )
        .bind(tenant_id)
        .bind(actor)
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((id, ws)) = existing {
            if ws != workspace_id {
                return Err(TenancyError::Conflict("idempotency_key_used"));
            }
            let d = detail(&mut tx, &access, workspace_id, id).await?;
            tx.commit().await?;
            return Ok(d);
        }
    }
    crate::credits::require_credits(&mut tx, tenant_id).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('objectives:' || $1::text, 0))")
        .bind(tenant_id)
        .execute(&mut *tx)
        .await?;
    let (planning, today): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status = 'planning'),
                count(*) FILTER (WHERE created_at > now() - interval '24 hours')
           FROM objectives WHERE tenant_id = $1",
    )
    .bind(tenant_id)
    .fetch_one(&mut *tx)
    .await?;
    let limits = limits(&mut tx).await?;
    if planning >= limits.max_planning_per_org {
        return Err(TenancyError::Conflict("too_many_planning"));
    }
    if today >= limits.max_objectives_per_day_per_org {
        return Err(TenancyError::Conflict("daily_objective_limit"));
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO objectives (id, tenant_id, workspace_id, goal, autonomy, budget,
                                 idempotency_key, started_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&c.goal)
    .bind(c.autonomy)
    .bind(c.budget)
    .bind(&c.idempotency_key)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "objective.created",
            target_type: "objective",
            target_id: Some(id.to_string()),
            metadata: json!({
                "autonomy": c.autonomy, "budget": c.budget,
                "goal_length": c.goal.chars().count(),
            }),
        },
        meta,
    )
    .await?;
    let d = detail(&mut tx, &access, workspace_id, id).await?;
    tx.commit().await?;
    Ok(d)
}

/// Status, who started it, autonomy, plan.
type Locked = (String, Option<Uuid>, i16, Option<sqlx::types::Json<PlanV1>>);

/// Locks an objective; returns its status, who started it and its plan.
pub(crate) async fn lock(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
) -> Result<(String, Option<Uuid>, i16, Option<PlanV1>), TenancyError> {
    let row: Option<Locked> = sqlx::query_as(
        "SELECT status, started_by, autonomy, plan FROM objectives
              WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(objective_id)
    .fetch_optional(&mut **tx)
    .await?;
    let (status, started_by, autonomy, plan) = row.ok_or(TenancyError::NotFound)?;
    Ok((status, started_by, autonomy, plan.map(|p| p.0)))
}

/// What the factory decided for one task.
struct Assigned {
    agent_id: Uuid,
    created: bool,
}

/// The Agent Factory, for one task: the agent the plan names, or the best
/// existing agent offering every needed capability, or a new one.
#[allow(clippy::too_many_arguments)]
async fn assign(
    tx: &mut Transaction<'static, Postgres>,
    access: &Access,
    workspace_id: Uuid,
    objective_id: Uuid,
    choice: &AgentChoice,
    known: &mut Vec<workforce::matching::Candidate>,
    made: &mut BTreeMap<String, Uuid>,
    meta: &RequestMeta,
) -> Result<Assigned, TenancyError> {
    match choice {
        AgentChoice::Use(id) => Ok(Assigned {
            agent_id: *id,
            created: false,
        }),
        AgentChoice::Create(new) => {
            if let Some(id) = made.get(&new.name) {
                return Ok(Assigned {
                    agent_id: *id,
                    created: false,
                });
            }
            let role = (!new.role.is_empty()).then_some(new.role.as_str());
            if !new.capabilities.is_empty() {
                let best = workforce::matching::rank(&new.capabilities, role, known, 1);
                if let Some(m) = best.first().filter(|m| m.complete) {
                    made.insert(new.name.clone(), m.agent_id);
                    return Ok(Assigned {
                        agent_id: m.agent_id,
                        created: false,
                    });
                }
            }
            if !access.can_in(Permission::AgentManage, workspace_id) {
                return Err(TenancyError::Forbidden);
            }
            require_module(tx, access.tenant_id, keys::AGENTS).await?;
            let id = crate::agents::create_for_objective(
                tx,
                access.user_id,
                access.tenant_id,
                workspace_id,
                objective_id,
                new,
                meta,
            )
            .await?;
            made.insert(new.name.clone(), id);
            known.push(workforce::matching::Candidate {
                departments: Vec::new(),
                id,
                name: new.name.clone(),
                role: new.role.clone(),
                capability_keys: new.capabilities.clone(),
                permanent: true,
            });
            Ok(Assigned {
                agent_id: id,
                created: true,
            })
        }
    }
}

/// Accepts the plan: the Agent Factory assigns an agent to every task
/// (reusing existing agents first) and the tasks are registered. Needs
/// `objective.run` (own objective) or `objective.manage`, and `agent.manage`
/// when agents must be set up.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`;
/// `Conflict("not_awaiting_confirmation")`, `Conflict("suggest_only")`,
/// `Conflict("plan_outdated")` when agents or capabilities the plan names
/// are gone (plan again).
pub async fn confirm(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    meta: &RequestMeta,
) -> Result<ObjectiveDetail, TenancyError> {
    confirm_as(
        pool,
        actor,
        tenant_id,
        workspace_id,
        objective_id,
        meta,
        false,
    )
    .await
}

/// Confirms an autonomy-3 objective's plan as the person who started it,
/// once the worker has stored it: with that person's permissions, so a plan
/// they couldn't confirm themselves stays waiting for confirmation.
///
/// # Errors
/// As [`confirm`].
pub async fn confirm_automatically(
    pool: &PgPool,
    claim: &Claim,
    workspace_id: Uuid,
) -> Result<ObjectiveDetail, TenancyError> {
    let actor = claim.started_by.ok_or(TenancyError::Forbidden)?;
    confirm_as(
        pool,
        actor,
        claim.tenant_id,
        workspace_id,
        claim.objective_id,
        &RequestMeta::default(),
        true,
    )
    .await
}

async fn confirm_as(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    meta: &RequestMeta,
    automatic: bool,
) -> Result<ObjectiveDetail, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let (status, started_by, autonomy, plan) =
        lock(&mut tx, tenant_id, workspace_id, objective_id).await?;
    if !own_or_manage(&access, workspace_id, started_by) {
        return Err(TenancyError::Forbidden);
    }
    if status != "awaiting_confirmation" {
        return Err(TenancyError::Conflict("not_awaiting_confirmation"));
    }
    if autonomy < 2 {
        return Err(TenancyError::Conflict("suggest_only"));
    }
    let plan = plan.ok_or(TenancyError::Conflict("not_awaiting_confirmation"))?;
    let k = known(&mut tx, tenant_id, workspace_id).await?;
    let plan = plan::validate(&plan, &k.registry, None)
        .map_err(|_| TenancyError::Conflict("plan_outdated"))?;
    let order = plan::order(&plan.tasks).ok_or(TenancyError::Conflict("plan_outdated"))?;
    let mut candidates = k.agents;
    let mut made = BTreeMap::new();
    let mut ids: BTreeMap<String, Uuid> = BTreeMap::new();
    let (mut created, mut reused) = (Vec::new(), Vec::new());
    for (position, &i) in order.iter().enumerate() {
        let t = &plan.tasks[i];
        let a = assign(
            &mut tx,
            &access,
            workspace_id,
            objective_id,
            &t.agent,
            &mut candidates,
            &mut made,
            meta,
        )
        .await?;
        if a.created {
            created.push(a.agent_id);
        } else {
            reused.push(a.agent_id);
        }
        let id = Uuid::now_v7();
        let inserted = sqlx::query(
            "INSERT INTO tasks (id, tenant_id, objective_id, plan_key, position, title, instruction,
                                agent_id, agent_version, agent_created, capability_keys,
                                estimated_credits)
             SELECT $1, $2, $3, $4, $5, $6, $7, a.id, a.current_version, $9, $10, $11
               FROM agents a WHERE a.tenant_id = $2 AND a.workspace_id = $12 AND a.id = $8",
        )
        .bind(id)
        .bind(tenant_id)
        .bind(objective_id)
        .bind(&t.key)
        .bind(i32::try_from(position + 1).unwrap_or(i32::MAX))
        .bind(&t.title)
        .bind(&t.instruction)
        .bind(a.agent_id)
        .bind(a.created)
        .bind(&t.capabilities)
        .bind(t.estimated_credits)
        .bind(workspace_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if inserted == 0 {
            return Err(TenancyError::Conflict("plan_outdated"));
        }
        for d in &t.depends_on {
            let dep = ids
                .get(d)
                .copied()
                .ok_or(TenancyError::Conflict("plan_outdated"))?;
            sqlx::query(
                "INSERT INTO task_dependencies (tenant_id, task_id, depends_on) VALUES ($1, $2, $3)",
            )
            .bind(tenant_id)
            .bind(id)
            .bind(dep)
            .execute(&mut *tx)
            .await?;
        }
        ids.insert(t.key.clone(), id);
    }
    // Adding a team member is always a person's decision: when the factory
    // would set one up, nothing is kept and the plan waits for confirmation,
    // even at autonomy 3.
    if automatic && !created.is_empty() {
        return Err(TenancyError::Conflict("hire_needs_approval"));
    }
    // Running from now: tasks that wait for nothing are queued for the worker.
    sqlx::query(
        "UPDATE objectives SET status = 'running', confirmed_at = now(), confirmed_by = $3,
                updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    sqlx::query("SELECT settle_objective($1, $2)")
        .bind(tenant_id)
        .bind(objective_id)
        .execute(&mut *tx)
        .await?;
    reused.sort_unstable();
    reused.dedup();
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "objective.confirmed",
            target_type: "objective",
            target_id: Some(objective_id.to_string()),
            metadata: json!({
                "tasks": plan.tasks.len(), "agents_created": created, "agents_reused": reused,
                "automatic": automatic,
            }),
        },
        meta,
    )
    .await?;
    let d = detail(&mut tx, &access, workspace_id, objective_id).await?;
    tx.commit().await?;
    Ok(d)
}

/// Cancels an objective that hasn't finished, its open tasks and their
/// sessions (a task being run is dropped when its call returns).
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, `Conflict("objective_finished")`.
pub async fn cancel(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    meta: &RequestMeta,
) -> Result<ObjectiveDetail, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let (status, started_by, _, _) = lock(&mut tx, tenant_id, workspace_id, objective_id).await?;
    if !own_or_manage(&access, workspace_id, started_by) {
        return Err(TenancyError::Forbidden);
    }
    if matches!(status.as_str(), "completed" | "failed" | "cancelled") {
        return Err(TenancyError::Conflict("objective_finished"));
    }
    sqlx::query(
        "UPDATE tasks SET state = 'cancelled', finished_at = now(), updated_at = now(),
                lease_until = NULL, lease_token = NULL
          WHERE tenant_id = $1 AND objective_id = $2
            AND state NOT IN ('completed', 'failed', 'cancelled', 'terminated')",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE approvals SET status = 'cancelled', decided_at = now(), decided_by = $3
          WHERE tenant_id = $1 AND objective_id = $2 AND status = 'pending'",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE agent_sessions SET state = 'cancelled', end_reason = 'cancelled', ended_at = now()
          WHERE tenant_id = $1 AND objective_id = $2 AND state = 'running'",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE objectives SET status = 'cancelled', finished_at = now(), updated_at = now(),
                lease_until = NULL, lease_token = NULL
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "objective.cancelled",
            target_type: "objective",
            target_id: Some(objective_id.to_string()),
            metadata: json!({ "from": status }),
        },
        meta,
    )
    .await?;
    let d = detail(&mut tx, &access, workspace_id, objective_id).await?;
    tx.commit().await?;
    Ok(d)
}

/// Approves or declines a call an agent is waiting on. Either way its task
/// is queued again and goes on from where it stopped: approved, the call is
/// made; declined, the agent is told and goes on without it.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`,
/// `Conflict("objective_finished")`, `Conflict("approval_decided")`.
#[allow(clippy::too_many_arguments)]
pub async fn decide(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    approval_id: Uuid,
    input: &DecisionInput,
    meta: &RequestMeta,
) -> Result<ObjectiveDetail, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let (status, started_by, _, _) = lock(&mut tx, tenant_id, workspace_id, objective_id).await?;
    if !own_or_manage(&access, workspace_id, started_by) {
        return Err(TenancyError::Forbidden);
    }
    if !matches!(status.as_str(), "running" | "waiting") {
        return Err(TenancyError::Conflict("objective_finished"));
    }
    let row: Option<(Uuid, String, String)> = sqlx::query_as(
        "SELECT task_id, tool_key, status FROM approvals
          WHERE tenant_id = $1 AND objective_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .bind(approval_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (task_id, tool_key, current) = row.ok_or(TenancyError::NotFound)?;
    if current != "pending" {
        return Err(TenancyError::Conflict("approval_decided"));
    }
    let decision = if input.approve {
        "approved"
    } else {
        "rejected"
    };
    sqlx::query(
        "UPDATE approvals SET status = $3, decided_by = $4, decided_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(approval_id)
    .bind(decision)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE tasks SET state = 'queued', next_attempt_at = now(), updated_at = now()
          WHERE tenant_id = $1 AND id = $2 AND state = 'waiting'",
    )
    .bind(tenant_id)
    .bind(task_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("SELECT settle_objective($1, $2)")
        .bind(tenant_id)
        .bind(objective_id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: if input.approve {
                "approval.approved"
            } else {
                "approval.rejected"
            },
            target_type: "approval",
            target_id: Some(approval_id.to_string()),
            metadata: json!({ "objective_id": objective_id, "task_id": task_id, "tool": tool_key }),
        },
        meta,
    )
    .await?;
    let d = detail(&mut tx, &access, workspace_id, objective_id).await?;
    tx.commit().await?;
    Ok(d)
}

/// Gives the same goal again, with the same autonomy and budget: a new
/// objective, planned afresh. The old one and its history stay.
///
/// # Errors
/// As [`create`].
pub async fn again(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    meta: &RequestMeta,
) -> Result<ObjectiveDetail, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id, workspace_id).await?;
    let row: Option<(String, i16, Option<f64>)> = sqlx::query_as(
        "SELECT goal, autonomy, budget::float8 FROM objectives
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(objective_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let (goal, autonomy, budget) = row.ok_or(TenancyError::NotFound)?;
    create(
        pool,
        actor,
        tenant_id,
        workspace_id,
        &ObjectiveInput {
            goal,
            autonomy: Some(autonomy),
            budget,
            idempotency_key: None,
        },
        meta,
    )
    .await
}

/// A new budget for an objective.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct BudgetInput {
    /// Most credits the work may use; more than already spent.
    pub budget: f64,
}

/// Sets a larger budget. Tasks paused because the budget was used up are
/// queued again and the objective runs on.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, `Validation` (`budget`:
/// `invalid`, or `too_low` when not above what is spent and the current
/// budget), `Conflict("objective_finished")`.
pub async fn raise_budget(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    input: &BudgetInput,
    meta: &RequestMeta,
) -> Result<ObjectiveDetail, TenancyError> {
    let b = input.budget;
    if !(b.is_finite() && b > 0.0 && b <= BUDGET_MAX) {
        return Err(invalid("budget"));
    }
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let (status, started_by, _, _) = lock(&mut tx, tenant_id, workspace_id, objective_id).await?;
    if !own_or_manage(&access, workspace_id, started_by) {
        return Err(TenancyError::Forbidden);
    }
    if matches!(status.as_str(), "completed" | "failed" | "cancelled") {
        return Err(TenancyError::Conflict("objective_finished"));
    }
    let (old, spent): (Option<f64>, f64) = sqlx::query_as(
        "SELECT budget::float8, spent::float8 FROM objectives WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .fetch_one(&mut *tx)
    .await?;
    if b <= spent || old.is_some_and(|o| b <= o) {
        return Err(TenancyError::field("budget", "too_low"));
    }
    sqlx::query(
        "UPDATE objectives SET budget = $3::numeric, updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .bind(b)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE tasks SET state = 'queued', next_attempt_at = now(), updated_at = now()
          WHERE tenant_id = $1 AND objective_id = $2 AND state = 'suspended'",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("SELECT settle_objective($1, $2)")
        .bind(tenant_id)
        .bind(objective_id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "objective.budget_raised",
            target_type: "objective",
            target_id: Some(objective_id.to_string()),
            metadata: json!({ "from": old, "to": b }),
        },
        meta,
    )
    .await?;
    let d = detail(&mut tx, &access, workspace_id, objective_id).await?;
    tx.commit().await?;
    Ok(d)
}

/// Asks the planner again: for a plan not yet confirmed, or after planning
/// failed. The current plan stays in the history.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, `InsufficientCredits`,
/// `Conflict("cannot_replan")`.
pub async fn replan(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    input: &ReplanInput,
    meta: &RequestMeta,
) -> Result<ObjectiveDetail, TenancyError> {
    let message = input
        .changes
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty());
    if message.is_some_and(|m| m.chars().count() > MESSAGE_MAX || m.contains('\0')) {
        return Err(TenancyError::field("changes", "invalid"));
    }
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let (status, started_by, _, _) = lock(&mut tx, tenant_id, workspace_id, objective_id).await?;
    if !own_or_manage(&access, workspace_id, started_by) {
        return Err(TenancyError::Forbidden);
    }
    if !matches!(status.as_str(), "awaiting_confirmation" | "failed") {
        return Err(TenancyError::Conflict("cannot_replan"));
    }
    crate::credits::require_credits(&mut tx, tenant_id).await?;
    if let Some(m) = message {
        sqlx::query(
            "INSERT INTO objective_messages (id, tenant_id, objective_id, author, body, user_id)
             VALUES ($1, $2, $3, 'person', $4, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(tenant_id)
        .bind(objective_id)
        .bind(m)
        .bind(actor)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE objectives SET status = 'planning', plan = NULL, issues = '[]', error_code = NULL,
                finished_at = NULL, attempts = 0, next_attempt_at = now(), lease_until = NULL,
                lease_token = NULL, updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(objective_id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "objective.replanned",
            target_type: "objective",
            target_id: Some(objective_id.to_string()),
            metadata: json!({ "from": status, "with_message": message.is_some() }),
        },
        meta,
    )
    .await?;
    let d = detail(&mut tx, &access, workspace_id, objective_id).await?;
    tx.commit().await?;
    Ok(d)
}

// ---------- the worker's side ----------

/// An objective claimed by a worker for planning.
#[derive(Clone, Debug)]
pub struct Claim {
    pub objective_id: Uuid,
    pub tenant_id: Uuid,
    pub started_by: Option<Uuid>,
    pub lease_token: Uuid,
}

impl Claim {
    fn actor(&self) -> Uuid {
        self.started_by.unwrap_or_else(Uuid::nil)
    }
}

/// Claims the next objective to plan (across organizations).
///
/// # Errors
/// Database errors.
pub async fn claim(pool: &PgPool, lease_seconds: i32) -> Result<Option<Claim>, TenancyError> {
    let row: Option<(Uuid, Uuid, Option<Uuid>, Uuid)> =
        sqlx::query_as("SELECT * FROM claim_objective_plan($1)")
            .bind(lease_seconds)
            .fetch_optional(pool)
            .await?;
    Ok(
        row.map(|(objective_id, tenant_id, started_by, lease_token)| Claim {
            objective_id,
            tenant_id,
            started_by,
            lease_token,
        }),
    )
}

/// What the planner is given.
#[derive(Clone, Debug)]
pub struct PlanJob {
    pub workspace_id: Uuid,
    /// 3: the plan is confirmed without asking once it is ready.
    pub autonomy: i16,
    pub goal: String,
    /// Changes the person asked for since the goal, oldest first.
    pub changes: Vec<String>,
    pub budget: Option<f64>,
    pub capabilities: Vec<CapabilityInfo>,
    pub agents: Vec<AgentInfo>,
    pub registry: Registry,
}

async fn fail(
    tx: &mut Transaction<'static, Postgres>,
    claim: &Claim,
    code: &str,
    issues: &[Issue],
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE objectives SET status = 'failed', error_code = $3, issues = $4, finished_at = now(),
                updated_at = now(), lease_until = NULL, lease_token = NULL
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(claim.tenant_id)
    .bind(claim.objective_id)
    .bind(code)
    .bind(sqlx::types::Json(issues))
    .execute(&mut **tx)
    .await
    .map(|_| ())
}

/// Workspace, autonomy, goal, budget, status, lease.
type JobRow = (Uuid, i16, String, Option<f64>, String, Option<Uuid>);

/// Loads what the planner needs. `None` when there is nothing to plan: the
/// objective was cancelled or taken meanwhile, or it can't be planned (no
/// credits, module switched off), in which case it is marked failed.
///
/// # Errors
/// Database errors.
pub async fn load_job(pool: &PgPool, claim: &Claim) -> Result<Option<PlanJob>, TenancyError> {
    let mut tx = context::scoped(pool, claim.actor(), Some(claim.tenant_id)).await?;
    let row: Option<JobRow> = sqlx::query_as(
        "SELECT workspace_id, autonomy, goal, budget::float8, status, lease_token FROM objectives
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(claim.tenant_id)
    .bind(claim.objective_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((workspace_id, autonomy, goal, budget, status, token)) = row else {
        return Ok(None);
    };
    if status != "planning" || token != Some(claim.lease_token) {
        return Ok(None);
    }
    let stop = match require_module(&mut tx, claim.tenant_id, keys::WORKFORCE).await {
        Err(TenancyError::ModuleNotEnabled(_)) => Some("module_not_enabled"),
        Err(e) => return Err(e),
        Ok(()) => match crate::credits::require_credits(&mut tx, claim.tenant_id).await {
            Err(TenancyError::InsufficientCredits) => Some("insufficient_credits"),
            Err(e) => return Err(e),
            Ok(()) => None,
        },
    };
    if let Some(code) = stop {
        fail(&mut tx, claim, code, &[]).await?;
        tx.commit().await?;
        return Ok(None);
    }
    let k = known(&mut tx, claim.tenant_id, workspace_id).await?;
    let changes: Vec<String> = sqlx::query_scalar(
        "SELECT body FROM objective_messages
          WHERE tenant_id = $1 AND objective_id = $2 AND author = 'person'
          ORDER BY created_at, id LIMIT 20",
    )
    .bind(claim.tenant_id)
    .bind(claim.objective_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(PlanJob {
        workspace_id,
        autonomy,
        goal,
        changes,
        budget,
        agents: k
            .agents
            .into_iter()
            .map(|a| AgentInfo {
                departments: a.departments,
                id: a.id,
                name: a.name,
                role: a.role,
                capability_keys: a.capability_keys,
            })
            .collect(),
        capabilities: k.capabilities,
        registry: k.registry,
    }))
}

/// How planning went.
#[derive(Clone, Debug)]
pub struct PlanOutcome {
    /// The checked plan, or why there is none (an error code).
    pub result: Result<PlanV1, String>,
    /// Problems with the planner's last answer, when it was refused.
    pub issues: Vec<Issue>,
    /// Passing failure: plan again later.
    pub retryable: bool,
    /// The model that was called (none: no model, nothing to charge).
    pub model_id: Option<Uuid>,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub latency_ms: u32,
}

/// Records the planner's usage (charged to the organization) and stores the
/// plan, or schedules another try, or marks the objective failed. Returns
/// whether a plan was stored.
///
/// # Errors
/// Database errors.
pub async fn finish(
    pool: &PgPool,
    claim: &Claim,
    job: &PlanJob,
    outcome: &PlanOutcome,
) -> Result<bool, TenancyError> {
    let mut tx = context::scoped(pool, claim.actor(), Some(claim.tenant_id)).await?;
    let mut usage_id = None;
    if let Some(model_id) = outcome.model_id {
        let id = Uuid::now_v7();
        let error = outcome.result.as_ref().err();
        sqlx::query(
            "INSERT INTO ai_usage (id, model_id, tenant_id, workspace_id, user_id, purpose,
                                   input_tokens, output_tokens, cost_usd, latency_ms, status, error_code,
                                   source_id)
             SELECT $1, m.id, $3, $4, $5, 'planner', $6, $7,
                    round(($6::numeric * m.input_price + $7::numeric * m.output_price) / 1000000, 8),
                    $8, CASE WHEN $9::text IS NULL THEN 'ok' ELSE 'error' END, $9, $10
               FROM ai_models m WHERE m.id = $2",
        )
        .bind(id)
        .bind(model_id)
        .bind(claim.tenant_id)
        .bind(job.workspace_id)
        .bind(claim.started_by)
        .bind(i32::try_from(outcome.input_tokens).unwrap_or(i32::MAX))
        .bind(i32::try_from(outcome.output_tokens).unwrap_or(i32::MAX))
        .bind(i32::try_from(outcome.latency_ms).unwrap_or(i32::MAX))
        .bind(error)
        .bind(claim.objective_id)
        .execute(&mut *tx)
        .await?;
        crate::credits::charge_usage(
            &mut tx,
            claim.tenant_id,
            job.workspace_id,
            claim.started_by,
            id,
        )
        .await?;
        sqlx::query(
            "UPDATE objectives
                SET spent = spent + coalesce((SELECT -amount FROM credit_entries
                                               WHERE tenant_id = $1 AND usage_id = $3), 0)
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(claim.tenant_id)
        .bind(claim.objective_id)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        usage_id = Some(id);
    }
    let state: Option<(String, Option<Uuid>, i32, i32)> = sqlx::query_as(
        "SELECT status, lease_token, attempts, plan_version FROM objectives
          WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(claim.tenant_id)
    .bind(claim.objective_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((status, token, attempts, version)) = state else {
        tx.commit().await?;
        return Ok(false);
    };
    // Cancelled or taken over meanwhile: keep the usage, change nothing else.
    if status != "planning" || token != Some(claim.lease_token) {
        tx.commit().await?;
        return Ok(false);
    }
    let planned = outcome.result.is_ok();
    match &outcome.result {
        Ok(plan) => {
            let next = version + 1;
            sqlx::query(
                "INSERT INTO objective_plans (id, tenant_id, objective_id, version, plan, reason, usage_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
            )
            .bind(Uuid::now_v7())
            .bind(claim.tenant_id)
            .bind(claim.objective_id)
            .bind(next)
            .bind(sqlx::types::Json(plan))
            .bind(if next == 1 { "initial" } else { "replan" })
            .bind(usage_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE objectives SET status = 'awaiting_confirmation', plan = $3, plan_version = $4,
                        issues = '[]', planned_at = now(), updated_at = now(),
                        lease_until = NULL, lease_token = NULL
                  WHERE tenant_id = $1 AND id = $2",
            )
            .bind(claim.tenant_id)
            .bind(claim.objective_id)
            .bind(sqlx::types::Json(plan))
            .bind(next)
            .execute(&mut *tx)
            .await?;
            let reply: String = plan.understanding.chars().take(MESSAGE_MAX).collect();
            if !reply.trim().is_empty() {
                sqlx::query(
                    "INSERT INTO objective_messages (id, tenant_id, objective_id, author, body,
                                                     plan_version)
                     VALUES ($1, $2, $3, 'ceo', $4, $5)",
                )
                .bind(Uuid::now_v7())
                .bind(claim.tenant_id)
                .bind(claim.objective_id)
                .bind(reply.trim())
                .bind(next)
                .execute(&mut *tx)
                .await?;
            }
        }
        Err(_) if outcome.retryable && attempts + 1 < MAX_ATTEMPTS => {
            sqlx::query(
                "UPDATE objectives SET attempts = attempts + 1,
                        next_attempt_at = now() + make_interval(secs => $3), updated_at = now(),
                        lease_until = NULL, lease_token = NULL
                  WHERE tenant_id = $1 AND id = $2",
            )
            .bind(claim.tenant_id)
            .bind(claim.objective_id)
            .bind(if attempts == 0 { 30.0_f64 } else { 120.0 })
            .execute(&mut *tx)
            .await?;
        }
        Err(code) => fail(&mut tx, claim, code, &outcome.issues).await?,
    }
    tx.commit().await?;
    Ok(planned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(r: Result<Checked, TenancyError>) -> (&'static str, &'static str) {
        match r {
            Err(TenancyError::Validation(f)) => (f[0].field, f[0].code),
            Err(other) => panic!("unexpected {other:?}"),
            Ok(_) => panic!("accepted"),
        }
    }

    #[test]
    fn input_is_checked() {
        let ok = check(&ObjectiveInput {
            goal: "  Launch an IELTS course  ".into(),
            budget: Some(50.0),
            idempotency_key: Some(" k1 ".into()),
            ..Default::default()
        })
        .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(ok.goal, "Launch an IELTS course");
        assert_eq!(ok.autonomy, 2);
        assert_eq!(ok.idempotency_key.as_deref(), Some("k1"));
        assert_eq!(
            code(check(&ObjectiveInput::default())),
            ("goal", "required")
        );
        for bad in [
            ObjectiveInput {
                goal: "x".into(),
                autonomy: Some(4),
                ..Default::default()
            },
            ObjectiveInput {
                goal: "x".into(),
                budget: Some(0.0),
                ..Default::default()
            },
            ObjectiveInput {
                goal: "x".into(),
                budget: Some(f64::NAN),
                ..Default::default()
            },
        ] {
            assert_eq!(code(check(&bad)).1, "invalid");
        }
        // Running without asking needs a budget.
        assert_eq!(
            code(check(&ObjectiveInput {
                goal: "x".into(),
                autonomy: Some(3),
                ..Default::default()
            })),
            ("budget", "required")
        );
        assert!(
            check(&ObjectiveInput {
                goal: "x".into(),
                autonomy: Some(3),
                budget: Some(10.0),
                ..Default::default()
            })
            .is_ok()
        );
        assert_eq!(
            code(check(&ObjectiveInput {
                goal: "a\u{0}b".into(),
                ..Default::default()
            })),
            ("goal", "invalid")
        );
    }
}
