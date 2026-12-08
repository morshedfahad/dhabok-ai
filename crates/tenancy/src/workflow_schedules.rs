//! Workflow schedules (roadmap step 7, part B): a workflow started by itself
//! every hour, day or week, at a time in the schedule's own time zone, with
//! a fixed input.
//!
//! A schedule runs as the member who last saved it: each time, the worker
//! checks that they are still a member with `workflow.run`, that the module
//! is on, and the organization's credits and limits — the same as a run
//! started by hand. When a time can't start a run, the reason is kept on
//! the schedule (`last_error`) and the next time is tried as usual.
//!
//! Needs `workflow.read` to look; `workflow.manage` and `workflow.run` to
//! add, change or remove. Changes are audited.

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
use crate::workflows::{INPUT_MAX, insert_run, open, plain, rules};

/// How often a schedule runs.
pub const FREQUENCIES: [&str; 3] = ["hourly", "daily", "weekly"];

/// A schedule, as saved.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct ScheduleInput {
    /// What each run starts with.
    #[serde(default)]
    pub input: String,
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

/// A schedule, as shown.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ScheduleView {
    pub id: Uuid,
    pub workflow_id: Uuid,
    pub input: String,
    pub frequency: String,
    pub minute: i32,
    pub hour: i32,
    pub weekday: i32,
    pub timezone: String,
    pub enabled: bool,
    /// When it runs next (`None` while switched off).
    #[serde(with = "time::serde::rfc3339::option")]
    pub next_run_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_run_at: Option<OffsetDateTime>,
    pub last_run_id: Option<Uuid>,
    /// The last run's status, while it exists.
    pub last_run_status: Option<String>,
    /// Why the last time didn't start a run, such as `too_many_active_runs`,
    /// `insufficient_credits` or `not_allowed`.
    pub last_error: Option<String>,
    /// Whose access the runs use.
    pub run_as_name: Option<String>,
}

/// A workflow's schedules.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ScheduleList {
    pub schedules: Vec<ScheduleView>,
    pub can_manage: bool,
    /// Schedules the organization may have in all.
    pub max_schedules_per_org: i64,
}

struct Checked {
    input: String,
    frequency: &'static str,
    minute: i32,
    hour: i32,
    weekday: i32,
    timezone: String,
}

/// When a schedule runs, checked: only what the frequency uses is kept, so
/// equal schedules look equal.
pub(crate) struct Timing {
    pub frequency: &'static str,
    pub minute: i32,
    pub hour: i32,
    pub weekday: i32,
    pub timezone: String,
}

/// Checks when a schedule runs.
///
/// # Errors
/// Validation errors (`frequency`, `minute`, `hour`, `weekday`,
/// `timezone`); database errors.
pub(crate) async fn timing(
    conn: &mut sqlx::PgConnection,
    frequency: &str,
    minute: i32,
    hour: i32,
    weekday: i32,
    timezone: &str,
) -> Result<Timing, TenancyError> {
    let frequency = FREQUENCIES
        .into_iter()
        .find(|f| *f == frequency)
        .ok_or_else(|| TenancyError::field("frequency", "invalid"))?;
    if !(0..=59).contains(&minute) {
        return Err(TenancyError::field("minute", "invalid"));
    }
    if !(0..=23).contains(&hour) {
        return Err(TenancyError::field("hour", "invalid"));
    }
    if !(1..=7).contains(&weekday) {
        return Err(TenancyError::field("weekday", "invalid"));
    }
    let tz = timezone.trim();
    let known: bool = !tz.is_empty()
        && tz.len() <= 64
        && sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $1)")
            .bind(tz)
            .fetch_one(&mut *conn)
            .await?;
    if !known {
        return Err(TenancyError::field("timezone", "invalid"));
    }
    Ok(Timing {
        frequency,
        minute,
        hour: if frequency == "hourly" { 0 } else { hour },
        weekday: if frequency == "weekly" { weekday } else { 1 },
        timezone: tz.to_owned(),
    })
}

async fn check(conn: &mut sqlx::PgConnection, s: &ScheduleInput) -> Result<Checked, TenancyError> {
    let input = plain(&s.input, INPUT_MAX, "input")?;
    let t = timing(conn, &s.frequency, s.minute, s.hour, s.weekday, &s.timezone).await?;
    Ok(Checked {
        input,
        frequency: t.frequency,
        minute: t.minute,
        hour: t.hour,
        weekday: t.weekday,
        timezone: t.timezone,
    })
}

const SCHEDULE_SELECT: &str = "SELECT s.id, s.workflow_id, s.input, s.frequency, s.minute, s.hour,
        s.weekday, s.timezone, s.enabled, s.next_run_at, s.last_run_at, s.last_run_id,
        r.status AS last_run_status, s.last_error, u.display_name AS run_as_name
   FROM workflow_schedules s
   LEFT JOIN workflow_runs r ON r.tenant_id = s.tenant_id AND r.id = s.last_run_id
   LEFT JOIN users u ON u.id = s.run_as
  WHERE s.tenant_id = $1 AND s.workspace_id = $2 ";

fn view(r: &PgRow) -> Result<ScheduleView, sqlx::Error> {
    let enabled: bool = r.try_get("enabled")?;
    Ok(ScheduleView {
        id: r.try_get("id")?,
        workflow_id: r.try_get("workflow_id")?,
        input: r.try_get("input")?,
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
        last_run_id: r.try_get("last_run_id")?,
        last_run_status: r.try_get("last_run_status")?,
        last_error: r.try_get("last_error")?,
        run_as_name: r.try_get("run_as_name")?,
    })
}

fn can_manage(access: &Access, workspace_id: Uuid) -> bool {
    access.can_in(Permission::WorkflowManage, workspace_id)
        && access.can_in(Permission::WorkflowRun, workspace_id)
}

/// A workflow's schedules.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    workflow_id: Uuid,
) -> Result<ScheduleList, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM workflows WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3)",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(workflow_id)
    .fetch_one(&mut *tx)
    .await?;
    if !exists {
        return Err(TenancyError::NotFound);
    }
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SCHEDULE_SELECT} AND s.workflow_id = $3 ORDER BY s.created_at"
    )))
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(workflow_id)
    .fetch_all(&mut *tx)
    .await?;
    let rules = rules(&mut tx).await?;
    tx.commit().await?;
    Ok(ScheduleList {
        schedules: rows.iter().map(view).collect::<Result<_, _>>()?,
        can_manage: can_manage(&access, workspace_id),
        max_schedules_per_org: rules.max_schedules_per_org,
    })
}

/// Adds a schedule; it runs as the caller.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`; validation errors (`input`,
/// `frequency`, `minute`, `hour`, `weekday`, `timezone`);
/// `Conflict("schedule_limit")`.
pub async fn create(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    workflow_id: Uuid,
    input: &ScheduleInput,
    meta: &RequestMeta,
) -> Result<ScheduleView, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    if !can_manage(&access, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    let c = check(&mut tx, input).await?;
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('workflow-schedules:' || $1::text, 0))",
    )
    .bind(tenant_id)
    .execute(&mut *tx)
    .await?;
    let rules = rules(&mut tx).await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workflow_schedules WHERE tenant_id = $1")
            .bind(tenant_id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= rules.max_schedules_per_org {
        return Err(TenancyError::Conflict("schedule_limit"));
    }
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO workflow_schedules (id, tenant_id, workspace_id, workflow_id, input, frequency,
                                         minute, hour, weekday, timezone, enabled, next_run_at, run_as)
         SELECT $1, w.tenant_id, w.workspace_id, w.id, $5, $6, $7, $8, $9, $10, $11,
                workflow_schedule_next($6, $7, $8, $9, $10, now()), $12
           FROM workflows w WHERE w.tenant_id = $2 AND w.workspace_id = $3 AND w.id = $4",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(workflow_id)
    .bind(&c.input)
    .bind(c.frequency)
    .bind(c.minute)
    .bind(c.hour)
    .bind(c.weekday)
    .bind(&c.timezone)
    .bind(input.enabled)
    .bind(actor)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(TenancyError::NotFound);
    }
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "workflow.schedule_created",
            target_type: "workflow_schedule",
            target_id: Some(id.to_string()),
            metadata: json!({
                "workflow_id": workflow_id, "frequency": c.frequency, "timezone": c.timezone,
                "enabled": input.enabled,
            }),
        },
        meta,
    )
    .await?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SCHEDULE_SELECT} AND s.id = $3"
    )))
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(view(&row)?)
}

/// Saves changes; from now on it runs as the caller.
///
/// # Errors
/// As [`create`], without the limit.
pub async fn update(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    schedule_id: Uuid,
    input: &ScheduleInput,
    meta: &RequestMeta,
) -> Result<ScheduleView, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let c = check(&mut tx, input).await?;
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT workflow_id FROM workflow_schedules
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(schedule_id)
    .fetch_optional(&mut *tx)
    .await?;
    let workflow_id = found.ok_or(TenancyError::NotFound)?;
    if !can_manage(&access, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    sqlx::query(
        "UPDATE workflow_schedules
            SET input = $3, frequency = $4, minute = $5, hour = $6, weekday = $7, timezone = $8,
                enabled = $9, run_as = $10, last_error = NULL, updated_at = now(),
                next_run_at = workflow_schedule_next($4, $5, $6, $7, $8, now())
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(schedule_id)
    .bind(&c.input)
    .bind(c.frequency)
    .bind(c.minute)
    .bind(c.hour)
    .bind(c.weekday)
    .bind(&c.timezone)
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
            action: "workflow.schedule_updated",
            target_type: "workflow_schedule",
            target_id: Some(schedule_id.to_string()),
            metadata: json!({
                "workflow_id": workflow_id, "frequency": c.frequency, "timezone": c.timezone,
                "enabled": input.enabled,
            }),
        },
        meta,
    )
    .await?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SCHEDULE_SELECT} AND s.id = $3"
    )))
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(schedule_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(view(&row)?)
}

/// Removes a schedule. Runs it started stay.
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
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT workflow_id FROM workflow_schedules
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(schedule_id)
    .fetch_optional(&mut *tx)
    .await?;
    let workflow_id = found.ok_or(TenancyError::NotFound)?;
    if !can_manage(&access, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    sqlx::query("DELETE FROM workflow_schedules WHERE tenant_id = $1 AND id = $2")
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
            action: "workflow.schedule_removed",
            target_type: "workflow_schedule",
            target_id: Some(schedule_id.to_string()),
            metadata: json!({ "workflow_id": workflow_id }),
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
pub struct ScheduleClaim {
    pub schedule_id: Uuid,
    pub tenant_id: Uuid,
    pub run_as: Option<Uuid>,
}

/// Takes up to `limit` due schedules, across organizations.
///
/// # Errors
/// Database errors.
pub async fn claim(pool: &PgPool, limit: i32) -> Result<Vec<ScheduleClaim>, TenancyError> {
    let rows: Vec<(Uuid, Uuid, Option<Uuid>)> =
        sqlx::query_as("SELECT * FROM claim_workflow_schedules($1)")
            .bind(limit)
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(schedule_id, tenant_id, run_as)| ScheduleClaim {
            schedule_id,
            tenant_id,
            run_as,
        })
        .collect())
}

/// The reason kept on a schedule when a time couldn't start a run.
pub(crate) fn reason(err: &TenancyError) -> &'static str {
    match err {
        TenancyError::Conflict(code) => code,
        TenancyError::InsufficientCredits => "insufficient_credits",
        TenancyError::ModuleNotEnabled(_) => "module_not_enabled",
        TenancyError::NotFound | TenancyError::Forbidden => "not_allowed",
        _ => "unavailable",
    }
}

/// Starts a run for a taken schedule, as its `run_as` member. Returns the
/// run, or the reason kept on the schedule.
///
/// # Errors
/// Database errors (only when even the reason can't be saved).
pub async fn fire(
    pool: &PgPool,
    claim: &ScheduleClaim,
) -> Result<Result<Uuid, &'static str>, TenancyError> {
    let started = async {
        let actor = claim.run_as.ok_or(TenancyError::Forbidden)?;
        // Where the schedule is, read in the organization's scope.
        let mut tx = context::scoped(pool, actor, Some(claim.tenant_id)).await?;
        let found: Option<(Uuid, Uuid, String)> = sqlx::query_as(
            "SELECT workspace_id, workflow_id, input FROM workflow_schedules
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(claim.tenant_id)
        .bind(claim.schedule_id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.rollback().await?;
        let (workspace_id, workflow_id, input) = found.ok_or(TenancyError::NotFound)?;
        let (mut tx, access) = open(pool, actor, claim.tenant_id, workspace_id).await?;
        let run = insert_run(
            &mut tx,
            &access,
            workspace_id,
            workflow_id,
            &input,
            Some(claim.schedule_id),
            &RequestMeta::default(),
        )
        .await?;
        sqlx::query(
            "UPDATE workflow_schedules SET last_run_id = $3, last_error = NULL
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(claim.tenant_id)
        .bind(claim.schedule_id)
        .bind(run)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok::<Uuid, TenancyError>(run)
    }
    .await;
    match started {
        Ok(run) => Ok(Ok(run)),
        Err(TenancyError::Database(e)) => Err(TenancyError::Database(e)),
        Err(err) => {
            let code = reason(&err);
            let mut tx = context::scoped(
                pool,
                claim.run_as.unwrap_or_else(Uuid::nil),
                Some(claim.tenant_id),
            )
            .await?;
            sqlx::query(
                "UPDATE workflow_schedules SET last_error = $3 WHERE tenant_id = $1 AND id = $2",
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
