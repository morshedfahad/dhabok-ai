//! Team controls: a person pauses, resumes or stops a team member (agent),
//! moves its open steps to another member, and gives it a monthly credit
//! limit; steps get a comment thread the member reads before it works on
//! the step again.
//!
//! Pausing never interrupts a model call: a running step finishes its
//! current round, and steps not yet started wait (`suspended`). Stopping
//! cancels the member's open steps; its definition, versions, memory and
//! history are kept. Nothing here deletes anything.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, PgPool, Row as _};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::agents::{self, AgentView};
use crate::audit::{self, Event};
use crate::context::RequestMeta;
use crate::error::TenancyError;
use crate::modules::{keys, require_module};

/// The largest monthly limit, in credits.
pub const LIMIT_MAX: f64 = 1_000_000_000.0;
/// The longest step comment, in characters.
pub const COMMENT_MAX: usize = 4000;
/// How many recent comments a member reads before working on a step.
pub const COMMENTS_READ: i64 = 20;

/// What to do with a team member.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemberAction {
    /// Steps not yet started wait until it is resumed.
    Pause,
    /// Waiting steps go on (unless its monthly limit is used up).
    Resume,
    /// Its open steps are cancelled and it gets no new work.
    Stop,
}

/// A member's monthly credit limit; `None` removes it.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct LimitInput {
    pub monthly_limit: Option<f64>,
}

/// The member that takes over another's open steps (or one step's).
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct ReplaceInput {
    pub agent_id: Uuid,
}

/// A comment to add to a step.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct CommentInput {
    pub body: String,
}

/// One comment on a step.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TaskComment {
    pub id: Uuid,
    /// `person`, or `system` for a control action (step moved, member paused).
    pub author: String,
    pub author_name: Option<String>,
    pub body: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// A step's comments, and whether the caller may add one.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TaskComments {
    pub can_comment: bool,
    pub comments: Vec<TaskComment>,
}

/// Checks a monthly limit (positive, at most [`LIMIT_MAX`], 4 decimals).
///
/// # Errors
/// `field("monthly_limit", "invalid")`.
pub fn check_limit(limit: Option<f64>) -> Result<Option<f64>, TenancyError> {
    match limit {
        None => Ok(None),
        Some(l) if l.is_finite() && l > 0.0 && l <= LIMIT_MAX => {
            Ok(Some((l * 10_000.0).round() / 10_000.0))
        }
        Some(_) => Err(TenancyError::field("monthly_limit", "invalid")),
    }
}

/// Checks a comment: trimmed, 1 to [`COMMENT_MAX`] characters.
///
/// # Errors
/// `field("body", "required" | "too_long")`.
pub fn check_comment(body: &str) -> Result<String, TenancyError> {
    let b = body.trim();
    if b.is_empty() {
        return Err(TenancyError::field("body", "required"));
    }
    if b.chars().count() > COMMENT_MAX {
        return Err(TenancyError::field("body", "too_long"));
    }
    Ok(b.to_owned())
}

/// Whether a member at `spent` of `limit` should be warned (80 %) or
/// paused (100 %).
#[must_use]
pub fn limit_level(spent: f64, limit: Option<f64>) -> (bool, bool) {
    match limit {
        Some(l) if l > 0.0 => (spent >= l * 0.8, spent >= l),
        _ => (false, false),
    }
}

/// Requires the workforce module too: controls change running steps.
async fn open(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
) -> Result<(sqlx::Transaction<'static, sqlx::Postgres>, String), TenancyError> {
    let (mut tx, access) = agents::open(pool, actor, tenant_id, workspace_id).await?;
    let state: Option<String> = sqlx::query_scalar(
        "SELECT run_state FROM agents WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3
            FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(agent_id)
    .fetch_optional(&mut *tx)
    .await?;
    let state = state.ok_or(TenancyError::NotFound)?;
    agents::forbid_unless(&access, workspace_id)?;
    require_module(&mut tx, tenant_id, keys::WORKFORCE).await?;
    Ok((tx, state))
}

/// Settles every objective with a step in `task_ids`, so goals whose
/// steps now all wait show as waiting (and the other way round).
async fn settle_for(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    objective_ids: &[Uuid],
) -> Result<(), sqlx::Error> {
    let mut ids = objective_ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        sqlx::query("SELECT settle_objective($1, $2)")
            .bind(tenant_id)
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Queues again a member's waiting steps (`suspended`), unless the member
/// is paused, stopped or at its monthly limit; the worker re-checks each
/// goal's budget when it starts a step.
async fn requeue(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    agent_id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "UPDATE tasks t SET state = 'queued', next_attempt_at = now(), updated_at = now()
           FROM agents a
          WHERE t.tenant_id = $1 AND t.agent_id = $2 AND t.state = 'suspended'
            AND a.tenant_id = t.tenant_id AND a.id = t.agent_id AND a.run_state = 'active'
            AND (a.monthly_limit IS NULL OR a.monthly_limit >
                 (SELECT coalesce(-sum(c.amount), 0)
                    FROM credit_entries c JOIN ai_usage u ON u.id = c.usage_id
                   WHERE c.tenant_id = a.tenant_id AND u.agent_id = a.id
                     AND c.created_at >= date_trunc('month', now(), 'UTC')))
         RETURNING t.objective_id",
    )
    .bind(tenant_id)
    .bind(agent_id)
    .fetch_all(conn)
    .await
}

async fn note(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    task_ids: &[(Uuid, Uuid)],
    body: &str,
) -> Result<(), sqlx::Error> {
    for (task_id, objective_id) in task_ids {
        sqlx::query(
            "INSERT INTO task_comments (id, tenant_id, objective_id, task_id, author, body)
             VALUES ($1, $2, $3, $4, 'system', $5)",
        )
        .bind(Uuid::now_v7())
        .bind(tenant_id)
        .bind(objective_id)
        .bind(task_id)
        .bind(body)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Sets or removes a member's monthly limit (needs `agent.manage`).
/// Raising it above what was used lets its waiting steps go on.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, `field("monthly_limit")`.
#[allow(clippy::too_many_arguments)]
pub async fn set_limit(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
    input: &LimitInput,
    meta: &RequestMeta,
) -> Result<AgentView, TenancyError> {
    let limit = check_limit(input.monthly_limit)?;
    let (mut tx, _) = open(pool, actor, tenant_id, workspace_id, agent_id).await?;
    let old: Option<f64> = sqlx::query_scalar(
        "SELECT monthly_limit::float8 FROM agents WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(agent_id)
    .fetch_one(&mut *tx)
    .await?;
    // A new limit may warn again this month.
    sqlx::query(
        "UPDATE agents SET monthly_limit = $3::numeric, limit_warned_month = NULL, updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(agent_id)
    .bind(limit)
    .execute(&mut *tx)
    .await?;
    let objectives = requeue(&mut tx, tenant_id, agent_id).await?;
    settle_for(&mut tx, tenant_id, &objectives).await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "agent.limit_changed",
            target_type: "agent",
            target_id: Some(agent_id.to_string()),
            metadata: json!({ "from": old, "to": limit }),
        },
        meta,
    )
    .await?;
    let view = agents::load(&mut tx, tenant_id, workspace_id, agent_id, true).await?;
    tx.commit().await?;
    Ok(view)
}

/// Pauses, resumes or stops a member (needs `agent.manage`).
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, `Conflict("member_stopped")`
/// (a stopped member can't be paused or resumed), `Conflict("no_change")`.
#[allow(clippy::too_many_arguments)]
pub async fn control(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
    action: MemberAction,
    meta: &RequestMeta,
) -> Result<AgentView, TenancyError> {
    let (mut tx, state) = open(pool, actor, tenant_id, workspace_id, agent_id).await?;
    let next = match action {
        MemberAction::Pause => "paused",
        MemberAction::Resume => "active",
        MemberAction::Stop => "stopped",
    };
    if state == next {
        return Err(TenancyError::Conflict("no_change"));
    }
    if state == "stopped" && action == MemberAction::Pause {
        return Err(TenancyError::Conflict("member_stopped"));
    }
    sqlx::query(
        "UPDATE agents SET run_state = $3, updated_at = now() WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(agent_id)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    let objectives: Vec<Uuid> = match action {
        MemberAction::Pause => {
            sqlx::query_scalar(
                "UPDATE tasks SET state = 'suspended', updated_at = now()
                  WHERE tenant_id = $1 AND agent_id = $2 AND state = 'queued'
                  RETURNING objective_id",
            )
            .bind(tenant_id)
            .bind(agent_id)
            .fetch_all(&mut *tx)
            .await?
        }
        MemberAction::Resume => requeue(&mut tx, tenant_id, agent_id).await?,
        MemberAction::Stop => {
            let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
                "UPDATE tasks SET state = 'cancelled',
                        finished_at = now(), updated_at = now(), lease_until = NULL, lease_token = NULL
                  WHERE tenant_id = $1 AND agent_id = $2
                    AND state NOT IN ('completed', 'failed', 'cancelled', 'terminated')
                  RETURNING id, objective_id",
            )
            .bind(tenant_id)
            .bind(agent_id)
            .fetch_all(&mut *tx)
            .await?;
            let ids: Vec<Uuid> = rows.iter().map(|r| r.0).collect();
            sqlx::query(
                "UPDATE approvals SET status = 'cancelled', decided_at = now(), decided_by = $3
                  WHERE tenant_id = $1 AND task_id = ANY($2) AND status = 'pending'",
            )
            .bind(tenant_id)
            .bind(&ids)
            .bind(actor)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE agent_sessions SET state = 'cancelled', end_reason = 'cancelled', ended_at = now()
                  WHERE tenant_id = $1 AND task_id = ANY($2) AND state = 'running'",
            )
            .bind(tenant_id)
            .bind(&ids)
            .execute(&mut *tx)
            .await?;
            rows.into_iter().map(|r| r.1).collect()
        }
    };
    settle_for(&mut tx, tenant_id, &objectives).await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: match action {
                MemberAction::Pause => "agent.paused",
                MemberAction::Resume => "agent.resumed",
                MemberAction::Stop => "agent.stopped",
            },
            target_type: "agent",
            target_id: Some(agent_id.to_string()),
            metadata: json!({ "from": state, "steps": objectives.len() }),
        },
        meta,
    )
    .await?;
    let view = agents::load(&mut tx, tenant_id, workspace_id, agent_id, true).await?;
    tx.commit().await?;
    Ok(view)
}

/// Checks that `agent_id` can take over work in the workspace: it exists
/// and isn't stopped. Returns its name and current version.
async fn successor(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
) -> Result<(String, i32), TenancyError> {
    let row: Option<(String, i32, String)> = sqlx::query_as(
        "SELECT name, current_version, run_state FROM agents
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(agent_id)
    .fetch_optional(conn)
    .await?;
    match row {
        None => Err(TenancyError::field("agent_id", "invalid")),
        Some((_, _, s)) if s == "stopped" => Err(TenancyError::field("agent_id", "stopped")),
        Some((name, version, _)) => Ok((name, version)),
    }
}

/// Moves steps to another member: not yet started (`registered`,
/// `queued`) or waiting (`suspended`); waiting ones are queued again.
async fn move_steps(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    to: Uuid,
    version: i32,
    from_agent: Option<Uuid>,
    task: Option<Uuid>,
) -> Result<Vec<(Uuid, Uuid)>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE tasks SET agent_id = $2, agent_version = $3, updated_at = now(),
                state = CASE WHEN state = 'suspended' THEN 'queued' ELSE state END,
                next_attempt_at = CASE WHEN state = 'suspended' THEN now() ELSE next_attempt_at END
          WHERE tenant_id = $1 AND state IN ('registered', 'queued', 'suspended')
            AND ($4::uuid IS NULL OR agent_id = $4) AND ($5::uuid IS NULL OR id = $5)
            AND ($4::uuid IS NOT NULL OR $5::uuid IS NOT NULL)
          RETURNING id, objective_id",
    )
    .bind(tenant_id)
    .bind(to)
    .bind(version)
    .bind(from_agent)
    .bind(task)
    .fetch_all(conn)
    .await
}

/// Gives a member's open steps to another member, and pauses it if it was
/// active (needs `agent.manage`). Steps already running finish where they are.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, `field("agent_id")`.
#[allow(clippy::too_many_arguments)]
pub async fn replace(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
    input: &ReplaceInput,
    meta: &RequestMeta,
) -> Result<AgentView, TenancyError> {
    if input.agent_id == agent_id {
        return Err(TenancyError::field("agent_id", "invalid"));
    }
    let (mut tx, state) = open(pool, actor, tenant_id, workspace_id, agent_id).await?;
    let (to_name, version) = successor(&mut tx, tenant_id, workspace_id, input.agent_id).await?;
    let from_name: String =
        sqlx::query_scalar("SELECT name FROM agents WHERE tenant_id = $1 AND id = $2")
            .bind(tenant_id)
            .bind(agent_id)
            .fetch_one(&mut *tx)
            .await?;
    let moved = move_steps(
        &mut tx,
        tenant_id,
        input.agent_id,
        version,
        Some(agent_id),
        None,
    )
    .await?;
    note(
        &mut tx,
        tenant_id,
        &moved,
        &format!("{from_name} → {to_name}"),
    )
    .await?;
    if state == "active" {
        sqlx::query(
            "UPDATE agents SET run_state = 'paused', updated_at = now() WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(agent_id)
        .execute(&mut *tx)
        .await?;
    }
    let objectives: Vec<Uuid> = moved.iter().map(|m| m.1).collect();
    settle_for(&mut tx, tenant_id, &objectives).await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "agent.replaced",
            target_type: "agent",
            target_id: Some(agent_id.to_string()),
            metadata: json!({ "by": input.agent_id, "steps": moved.len() }),
        },
        meta,
    )
    .await?;
    let view = agents::load(&mut tx, tenant_id, workspace_id, agent_id, true).await?;
    tx.commit().await?;
    Ok(view)
}

/// Opens an objective's step for the caller: the objective must be in the
/// workspace and the step in the objective. Returns whether the caller may
/// change the goal (start it themselves or manage goals).
async fn open_step(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    task_id: Uuid,
) -> Result<(sqlx::Transaction<'static, sqlx::Postgres>, bool), TenancyError> {
    let (mut tx, access) = crate::objectives::open(pool, actor, tenant_id, workspace_id).await?;
    let row: Option<(Option<Uuid>,)> = sqlx::query_as(
        "SELECT o.started_by FROM tasks t
           JOIN objectives o ON o.tenant_id = t.tenant_id AND o.id = t.objective_id
          WHERE t.tenant_id = $1 AND o.workspace_id = $2 AND o.id = $3 AND t.id = $4",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(objective_id)
    .bind(task_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (started_by,) = row.ok_or(TenancyError::NotFound)?;
    let may = crate::objectives::own_or_manage(&access, workspace_id, started_by);
    Ok((tx, may))
}

async fn load_comments(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    task_id: Uuid,
) -> Result<Vec<TaskComment>, sqlx::Error> {
    sqlx::query(
        "SELECT c.id, c.author, u.display_name AS author_name, c.body, c.created_at
           FROM task_comments c LEFT JOIN users u ON u.id = c.author_user
          WHERE c.tenant_id = $1 AND c.task_id = $2
          ORDER BY c.created_at, c.id",
    )
    .bind(tenant_id)
    .bind(task_id)
    .fetch_all(conn)
    .await?
    .iter()
    .map(|r| {
        Ok(TaskComment {
            id: r.try_get("id")?,
            author: r.try_get("author")?,
            author_name: r.try_get("author_name")?,
            body: r.try_get("body")?,
            created_at: r.try_get("created_at")?,
        })
    })
    .collect()
}

/// A step's comments, oldest first (needs `objective.read`).
///
/// # Errors
/// `NotFound`, `ModuleNotEnabled`.
pub async fn comments(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    task_id: Uuid,
) -> Result<TaskComments, TenancyError> {
    let (mut tx, may) =
        open_step(pool, actor, tenant_id, workspace_id, objective_id, task_id).await?;
    let comments = load_comments(&mut tx, tenant_id, task_id).await?;
    tx.commit().await?;
    Ok(TaskComments {
        can_comment: may,
        comments,
    })
}

/// Adds a comment to a step (the person who started the goal, or someone
/// who manages goals). The member reads it before it next works on the step.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, `field("body")`.
#[allow(clippy::too_many_arguments)]
pub async fn add_comment(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    task_id: Uuid,
    input: &CommentInput,
    meta: &RequestMeta,
) -> Result<TaskComments, TenancyError> {
    let body = check_comment(&input.body)?;
    let (mut tx, may) =
        open_step(pool, actor, tenant_id, workspace_id, objective_id, task_id).await?;
    if !may {
        return Err(TenancyError::Forbidden);
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO task_comments (id, tenant_id, objective_id, task_id, author, author_user, body)
         VALUES ($1, $2, $3, $4, 'person', $5, $6)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(objective_id)
    .bind(task_id)
    .bind(actor)
    .bind(&body)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "task.commented",
            target_type: "task",
            target_id: Some(task_id.to_string()),
            metadata: json!({ "objective": objective_id, "comment": id }),
        },
        meta,
    )
    .await?;
    let comments = load_comments(&mut tx, tenant_id, task_id).await?;
    tx.commit().await?;
    Ok(TaskComments {
        can_comment: true,
        comments,
    })
}

/// Gives one step not yet started (or waiting) to another member.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, `field("agent_id")`,
/// `Conflict("step_started")` once the step runs or has finished.
#[allow(clippy::too_many_arguments)]
pub async fn reassign(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    task_id: Uuid,
    input: &ReplaceInput,
    meta: &RequestMeta,
) -> Result<TaskComments, TenancyError> {
    let (mut tx, may) =
        open_step(pool, actor, tenant_id, workspace_id, objective_id, task_id).await?;
    if !may {
        return Err(TenancyError::Forbidden);
    }
    let (to_name, version) = successor(&mut tx, tenant_id, workspace_id, input.agent_id).await?;
    let from: Option<String> = sqlx::query_scalar(
        "SELECT a.name FROM tasks t LEFT JOIN agents a ON a.id = t.agent_id
          WHERE t.tenant_id = $1 AND t.id = $2",
    )
    .bind(tenant_id)
    .bind(task_id)
    .fetch_one(&mut *tx)
    .await?;
    let moved = move_steps(
        &mut tx,
        tenant_id,
        input.agent_id,
        version,
        None,
        Some(task_id),
    )
    .await?;
    if moved.is_empty() {
        return Err(TenancyError::Conflict("step_started"));
    }
    note(
        &mut tx,
        tenant_id,
        &moved,
        &format!("{} → {to_name}", from.unwrap_or_default()),
    )
    .await?;
    settle_for(&mut tx, tenant_id, &[objective_id]).await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "task.reassigned",
            target_type: "task",
            target_id: Some(task_id.to_string()),
            metadata: json!({ "objective": objective_id, "to": input.agent_id }),
        },
        meta,
    )
    .await?;
    let comments = load_comments(&mut tx, tenant_id, task_id).await?;
    tx.commit().await?;
    Ok(TaskComments {
        can_comment: true,
        comments,
    })
}

/// The recent comments on a step, for the member's next try: `None` when
/// there are none.
pub(crate) async fn for_agent(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    task_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    let rows: Vec<(String, Option<String>, String)> = sqlx::query_as(
        "SELECT r.author, r.display_name, r.body FROM (
            SELECT c.author, u.display_name, c.body, c.created_at, c.id
              FROM task_comments c LEFT JOIN users u ON u.id = c.author_user
             WHERE c.tenant_id = $1 AND c.task_id = $2 AND c.author = 'person'
             ORDER BY c.created_at DESC, c.id DESC LIMIT $3) r
          ORDER BY r.created_at, r.id",
    )
    .bind(tenant_id)
    .bind(task_id)
    .bind(COMMENTS_READ)
    .fetch_all(conn)
    .await?;
    Ok(section(&rows))
}

/// The comments as a section of the member's message.
#[must_use]
pub fn section(rows: &[(String, Option<String>, String)]) -> Option<String> {
    if rows.is_empty() {
        return None;
    }
    let mut s = String::from(
        "\n\nComments from the team on this step (oldest first; follow them where they change the work):\n",
    );
    for (_, name, body) in rows {
        s.push_str("- ");
        s.push_str(name.as_deref().unwrap_or("Someone"));
        s.push_str(": ");
        s.push_str(&body.replace('\n', " "));
        s.push('\n');
    }
    Some(s)
}

/// Emails organization owners about members past 80 % of their monthly
/// limit, once a month each. Returns how many members were warned.
///
/// # Errors
/// Database errors.
pub async fn warn_limits(pool: &PgPool, base_url: &str) -> Result<i32, TenancyError> {
    Ok(sqlx::query_scalar("SELECT warn_member_limits($1)")
        .bind(base_url)
        .fetch_one(pool)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_checked() {
        assert_eq!(check_limit(None).ok(), Some(None));
        assert_eq!(check_limit(Some(12.34567)).ok(), Some(Some(12.3457)));
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, 2e9] {
            assert!(check_limit(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn warning_and_pause_levels() {
        assert_eq!(limit_level(79.9, Some(100.0)), (false, false));
        assert_eq!(limit_level(80.0, Some(100.0)), (true, false));
        assert_eq!(limit_level(100.0, Some(100.0)), (true, true));
        assert_eq!(limit_level(1e9, None), (false, false));
    }

    #[test]
    fn comments_are_checked_and_listed() {
        assert!(check_comment("  ").is_err());
        assert!(check_comment(&"x".repeat(COMMENT_MAX + 1)).is_err());
        assert_eq!(check_comment(" ok ").ok().as_deref(), Some("ok"));
        assert_eq!(section(&[]), None);
        let s = section(&[
            (
                "person".into(),
                Some("Karim".into()),
                "only 12\nseats".into(),
            ),
            ("person".into(), None, "thanks".into()),
        ])
        .unwrap_or_default();
        assert!(s.contains("- Karim: only 12 seats\n- Someone: thanks\n"));
    }
}
