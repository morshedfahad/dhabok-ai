//! Scheduled goals (workforce Phase 6c): a saved goal given to the Master AI
//! CEO by itself every hour, day or week, at a time in the schedule's own
//! time zone.
//!
//! A schedule starts its goal as the member who last saved it: each time the
//! worker starts it exactly like a goal started by hand (`objective.run`, the
//! module, credits and daily limits are checked). With autonomy 3 the plan
//! then runs within the budget without asking. When a time can't start a
//! goal, the reason is kept on the schedule (`last_error`).
//!
//! Needs `objective.read` to look; `objective.run` to add; the member who
//! saved it, or `objective.manage`, to change or remove. Changes are audited.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row as _};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::{Access, Permission};
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::objectives::{self, ObjectiveInput, open, own_or_manage};
use crate::workflow_schedules::{reason, timing};

/// Scheduled goals an organization may have.
pub const MAX_PER_ORG: i64 = 10;

/// A scheduled goal, as saved.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct GoalScheduleInput {
    pub goal: String,
    /// 1 suggest only · 2 plan, then confirm (default) · 3 plan and run
    /// within the budget (which is then required).
    #[serde(default)]
    pub autonomy: Option<i16>,
    #[serde(default)]
    pub budget: Option<f64>,
    /// `hourly`, `daily` or `weekly`.
    pub frequency: String,
    /// 0–59.
    pub minute: i32,
    /// 0–23 (daily and weekly).
    #[serde(default)]
    pub hour: i32,
    /// 1 Monday … 7 Sunday (weekly).
    #[serde(default = "monday")]
    pub weekday: i32,
    /// An IANA time zone, such as `Asia/Dhaka`.
    pub timezone: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

const fn monday() -> i32 {
    1
}

const fn yes() -> bool {
    true
}

/// A scheduled goal, as shown.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct GoalScheduleView {
    pub id: Uuid,
    pub goal: String,
    pub autonomy: i16,
    pub budget: Option<f64>,
    pub frequency: String,
    pub minute: i32,
    pub hour: i32,
    pub weekday: i32,
    pub timezone: String,
    pub enabled: bool,
    /// When it starts next (`None` while switched off).
    #[serde(with = "time::serde::rfc3339::option")]
    pub next_run_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_run_at: Option<OffsetDateTime>,
    /// The goal it last started, while it exists.
    pub last_objective_id: Option<Uuid>,
    pub last_objective_status: Option<String>,
    /// Why the last time didn't start a goal, such as `daily_objective_limit`,
    /// `insufficient_credits` or `not_allowed`.
    pub last_error: Option<String>,
    /// Whose access the goals use.
    pub run_as_name: Option<String>,
    /// The caller may change or remove it.
    pub can_change: bool,
}

/// A workspace's scheduled goals.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct GoalScheduleList {
    pub schedules: Vec<GoalScheduleView>,
    /// The caller may add one.
    pub can_add: bool,
    pub max_per_org: i64,
}

const SELECT: &str = "SELECT s.id, s.goal, s.autonomy, s.budget::float8 AS budget, s.frequency,
        s.minute, s.hour, s.weekday, s.timezone, s.enabled, s.next_run_at, s.last_run_at,
        o.id AS last_objective_id, o.status AS last_objective_status, s.last_error, s.run_as,
        u.display_name AS run_as_name
   FROM objective_schedules s
   LEFT JOIN objectives o ON o.tenant_id = s.tenant_id AND o.id = s.last_objective_id
   LEFT JOIN users u ON u.id = s.run_as
  WHERE s.tenant_id = $1 AND s.workspace_id = $2 ";

fn view(r: &PgRow, access: &Access, workspace_id: Uuid) -> Result<GoalScheduleView, sqlx::Error> {
    let enabled: bool = r.try_get("enabled")?;
    let run_as: Option<Uuid> = r.try_get("run_as")?;
    Ok(GoalScheduleView {
        id: r.try_get("id")?,
        goal: r.try_get("goal")?,
        autonomy: r.try_get("autonomy")?,
        budget: r.try_get("budget")?,
        frequency: r.try_get("frequency")?,
        minute: r.try_get("minute")?,
        hour: r.try_get("hour")?,
        weekday: r.try_get("weekday")?,
        timezone: r.try_get("timezone")?,
        next_run_at: if enabled {
            r.try_get("next_run_at")?
        } else {
            None
        },
        enabled,
        last_run_at: r.try_get("last_run_at")?,
        last_objective_id: r.try_get("last_objective_id")?,
        last_objective_status: r.try_get("last_objective_status")?,
        last_error: r.try_get("last_error")?,
        run_as_name: r.try_get("run_as_name")?,
        can_change: own_or_manage(access, workspace_id, run_as),
    })
}

struct Checked {
    goal: String,
    autonomy: i16,
    budget: Option<f64>,
    t: crate::workflow_schedules::Timing,
}

async fn check(
    conn: &mut sqlx::PgConnection,
    input: &GoalScheduleInput,
) -> Result<Checked, TenancyError> {
    let goal = objectives::check(&ObjectiveInput {
        goal: input.goal.clone(),
        autonomy: input.autonomy,
        budget: input.budget,
        idempotency_key: None,
    })?;
    let t = timing(
        conn,
        &input.frequency,
        input.minute,
        input.hour,
        input.weekday,
        &input.timezone,
    )
    .await?;
    Ok(Checked {
        goal: goal.goal,
        autonomy: goal.autonomy,
        budget: goal.budget,
        t,
    })
}

async fn one(
    conn: &mut sqlx::PgConnection,
    access: &Access,
    workspace_id: Uuid,
    id: Uuid,
) -> Result<GoalScheduleView, TenancyError> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} AND s.id = $3")))
        .bind(access.tenant_id)
        .bind(workspace_id)
        .bind(id)
        .fetch_one(&mut *conn)
        .await?;
    Ok(view(&row, access, workspace_id)?)
}

/// A workspace's scheduled goals.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<GoalScheduleList, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY s.created_at"
    )))
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(GoalScheduleList {
        schedules: rows
            .iter()
            .map(|r| view(r, &access, workspace_id))
            .collect::<Result<_, _>>()?,
        can_add: access.can_in(Permission::ObjectiveRun, workspace_id),
        max_per_org: MAX_PER_ORG,
    })
}

/// Adds a scheduled goal; it starts as the caller.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`; validation errors (`goal`,
/// `autonomy`, `budget`, `frequency`, `minute`, `hour`, `weekday`,
/// `timezone`); `Conflict("schedule_limit")`.
pub async fn create(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    input: &GoalScheduleInput,
    meta: &RequestMeta,
) -> Result<GoalScheduleView, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    if !access.can_in(Permission::ObjectiveRun, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    let c = check(&mut tx, input).await?;
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('objective-schedules:' || $1::text, 0))",
    )
    .bind(tenant_id)
    .execute(&mut *tx)
    .await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM objective_schedules WHERE tenant_id = $1")
            .bind(tenant_id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= MAX_PER_ORG {
        return Err(TenancyError::Conflict("schedule_limit"));
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO objective_schedules (id, tenant_id, workspace_id, goal, autonomy, budget,
                                          frequency, minute, hour, weekday, timezone, enabled,
                                          next_run_at, run_as)
         VALUES ($1, $2, $3, $4, $5, $6::numeric, $7, $8, $9, $10, $11, $12,
                 workflow_schedule_next($7, $8, $9, $10, $11, now()), $13)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&c.goal)
    .bind(c.autonomy)
    .bind(c.budget)
    .bind(c.t.frequency)
    .bind(c.t.minute)
    .bind(c.t.hour)
    .bind(c.t.weekday)
    .bind(&c.t.timezone)
    .bind(input.enabled)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "objective.schedule_created",
            target_type: "objective_schedule",
            target_id: Some(id.to_string()),
            metadata: json!({
                "frequency": c.t.frequency, "timezone": c.t.timezone, "autonomy": c.autonomy,
                "budget": c.budget, "enabled": input.enabled,
            }),
        },
        meta,
    )
    .await?;
    let v = one(&mut tx, &access, workspace_id, id).await?;
    tx.commit().await?;
    Ok(v)
}

async fn lock_own(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    access: &Access,
    workspace_id: Uuid,
    id: Uuid,
) -> Result<(), TenancyError> {
    let run_as: Option<Option<Uuid>> = sqlx::query_scalar(
        "SELECT run_as FROM objective_schedules
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(access.tenant_id)
    .bind(workspace_id)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    let run_as = run_as.ok_or(TenancyError::NotFound)?;
    if !own_or_manage(access, workspace_id, run_as) {
        return Err(TenancyError::Forbidden);
    }
    Ok(())
}

/// Saves changes; from now on it starts as the caller.
///
/// # Errors
/// As [`create`], without the limit.
pub async fn update(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    schedule_id: Uuid,
    input: &GoalScheduleInput,
    meta: &RequestMeta,
) -> Result<GoalScheduleView, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    lock_own(&mut tx, &access, workspace_id, schedule_id).await?;
    if !access.can_in(Permission::ObjectiveRun, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    let c = check(&mut tx, input).await?;
    sqlx::query(
        "UPDATE objective_schedules
            SET goal = $3, autonomy = $4, budget = $5::numeric, frequency = $6, minute = $7,
                hour = $8, weekday = $9, timezone = $10, enabled = $11, run_as = $12,
                last_error = NULL, updated_at = now(),
                next_run_at = workflow_schedule_next($6, $7, $8, $9, $10, now())
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(schedule_id)
    .bind(&c.goal)
    .bind(c.autonomy)
    .bind(c.budget)
    .bind(c.t.frequency)
    .bind(c.t.minute)
    .bind(c.t.hour)
    .bind(c.t.weekday)
    .bind(&c.t.timezone)
    .bind(input.enabled)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "objective.schedule_updated",
            target_type: "objective_schedule",
            target_id: Some(schedule_id.to_string()),
            metadata: json!({
                "frequency": c.t.frequency, "timezone": c.t.timezone, "autonomy": c.autonomy,
                "budget": c.budget, "enabled": input.enabled,
            }),
        },
        meta,
    )
    .await?;
    let v = one(&mut tx, &access, workspace_id, schedule_id).await?;
    tx.commit().await?;
    Ok(v)
}

/// Removes a scheduled goal. Goals it started stay.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`.
pub async fn remove(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    schedule_id: Uuid,
    meta: &RequestMeta,
) -> Result<(), TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    lock_own(&mut tx, &access, workspace_id, schedule_id).await?;
    sqlx::query("DELETE FROM objective_schedules WHERE tenant_id = $1 AND id = $2")
        .bind(tenant_id)
        .bind(schedule_id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "objective.schedule_removed",
            target_type: "objective_schedule",
            target_id: Some(schedule_id.to_string()),
            metadata: json!({}),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---------- the worker's side ----------

/// A due schedule taken by a worker (already moved on to its next time).
#[derive(Clone, Copy, Debug)]
pub struct GoalScheduleClaim {
    pub schedule_id: Uuid,
    pub tenant_id: Uuid,
    pub run_as: Option<Uuid>,
    /// The time it was taken for (one goal per time).
    pub run_at: OffsetDateTime,
}

/// Takes up to `limit` due schedules, across organizations.
///
/// # Errors
/// Database errors.
pub async fn claim(pool: &PgPool, limit: i32) -> Result<Vec<GoalScheduleClaim>, TenancyError> {
    let rows: Vec<(Uuid, Uuid, Option<Uuid>, OffsetDateTime)> =
        sqlx::query_as("SELECT * FROM claim_objective_schedules($1)")
            .bind(limit)
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(
            |(schedule_id, tenant_id, run_as, run_at)| GoalScheduleClaim {
                schedule_id,
                tenant_id,
                run_as,
                run_at,
            },
        )
        .collect())
}

/// Starts the goal of a taken schedule, as its `run_as` member. Returns the
/// new objective, or the reason kept on the schedule.
///
/// # Errors
/// Database errors (only when even the reason can't be saved).
pub async fn fire(
    pool: &PgPool,
    claim: &GoalScheduleClaim,
) -> Result<Result<Uuid, &'static str>, TenancyError> {
    let started = async {
        let actor = claim.run_as.ok_or(TenancyError::Forbidden)?;
        let mut tx = context::scoped(pool, actor, Some(claim.tenant_id)).await?;
        type Row = (Uuid, String, i16, Option<f64>);
        let found: Option<Row> = sqlx::query_as(
            "SELECT workspace_id, goal, autonomy, budget::float8 FROM objective_schedules
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(claim.tenant_id)
        .bind(claim.schedule_id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.rollback().await?;
        let (workspace_id, goal, autonomy, budget) = found.ok_or(TenancyError::NotFound)?;
        let d = objectives::create(
            pool,
            actor,
            claim.tenant_id,
            workspace_id,
            &ObjectiveInput {
                goal,
                autonomy: Some(autonomy),
                budget,
                idempotency_key: Some(format!(
                    "schedule:{}:{}",
                    claim.schedule_id,
                    claim.run_at.unix_timestamp()
                )),
            },
            &RequestMeta::default(),
        )
        .await?;
        let objective_id = d.objective.id;
        let mut tx = context::scoped(pool, actor, Some(claim.tenant_id)).await?;
        sqlx::query("UPDATE objectives SET schedule_id = $3 WHERE tenant_id = $1 AND id = $2")
            .bind(claim.tenant_id)
            .bind(objective_id)
            .bind(claim.schedule_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE objective_schedules SET last_objective_id = $3, last_error = NULL
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(claim.tenant_id)
        .bind(claim.schedule_id)
        .bind(objective_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok::<Uuid, TenancyError>(objective_id)
    }
    .await;
    match started {
        Ok(id) => Ok(Ok(id)),
        Err(TenancyError::Database(e)) => Err(TenancyError::Database(e)),
        Err(err) => {
            let code = match &err {
                TenancyError::Validation(_) => "invalid",
                other => reason(other),
            };
            let mut tx = context::scoped(
                pool,
                claim.run_as.unwrap_or_else(Uuid::nil),
                Some(claim.tenant_id),
            )
            .await?;
            sqlx::query(
                "UPDATE objective_schedules SET last_error = $3 WHERE tenant_id = $1 AND id = $2",
            )
            .bind(claim.tenant_id)
            .bind(claim.schedule_id)
            .bind(code)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(Err(code))
        }
    }
}
