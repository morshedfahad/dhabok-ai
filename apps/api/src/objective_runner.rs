//! The Master AI CEO's planning, in the worker (workforce Phase 4).
//!
//! Each pass claims objectives waiting for a plan. The planner model (the
//! default chat model, or its fallback when it is busy) gets the goal and
//! the organization's capabilities and agents, and answers with a PlanV1.
//! The answer is checked; if it is refused, the model is told why and asked
//! once more. Every call is recorded and charged to the organization.
//! Autonomy 3 goals are confirmed right away, as the person who started them.

use std::time::Instant;

use infrastructure::crypto::SecretBox;
use sqlx::PgPool;
use tenancy::objectives::{self, PlanJob, PlanOutcome};
use workforce::plan::{self, Issue};
use workforce::planner;

/// Longer than two planner calls can take.
const LEASE_SECONDS: i32 = 300;

/// Plans up to `max` objectives. Returns how many were claimed.
pub async fn run_pass(
    pool: &PgPool,
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    max: usize,
) -> usize {
    let mut done = 0;
    while done < max {
        let claim = match objectives::claim(pool, LEASE_SECONDS).await {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => {
                tracing::warn!(error = %e, "claiming an objective failed");
                break;
            }
        };
        match objectives::load_job(pool, &claim).await {
            Ok(Some(job)) => {
                let outcome = plan_one(admin_pool, secrets, http, &job).await;
                let ok = outcome.result.is_ok();
                let planned = match objectives::finish(pool, &claim, &job, &outcome).await {
                    Ok(planned) => planned,
                    Err(e) => {
                        tracing::error!(error = %e, objective = %claim.objective_id, "saving a plan failed");
                        false
                    }
                };
                tracing::info!(objective = %claim.objective_id, ok, "objective planned");
                // Autonomy 3: confirmed as the person who started it, if
                // they may; otherwise it waits for confirmation.
                if planned && job.autonomy >= 3 {
                    match objectives::confirm_automatically(pool, &claim, job.workspace_id).await {
                        Ok(_) => {
                            tracing::info!(objective = %claim.objective_id, "plan confirmed automatically")
                        }
                        Err(e) => {
                            tracing::info!(objective = %claim.objective_id, reason = %e, "plan waits for confirmation")
                        }
                    }
                }
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(error = %e, objective = %claim.objective_id, "loading an objective failed");
            }
        }
        done += 1;
    }
    done
}

fn failed(code: &str, retryable: bool) -> PlanOutcome {
    PlanOutcome {
        result: Err(code.to_owned()),
        issues: Vec::new(),
        retryable,
        model_id: None,
        input_tokens: 0,
        output_tokens: 0,
        latency_ms: 0,
    }
}

/// The planner model: the default chat model.
async fn target(
    admin_pool: &PgPool,
    secrets: &SecretBox,
) -> Result<admin::ai::RuntimeTarget, (&'static str, bool)> {
    let mut conn = admin_pool.acquire().await.map_err(|e| {
        tracing::error!(error = %e, "database unavailable");
        ("unavailable", true)
    })?;
    match admin::ai::runtime_target(&mut conn, secrets, None).await {
        Ok(Some(t)) => Ok(t),
        Ok(None) => Err(("no_model", false)),
        Err(e) => {
            tracing::error!(error = %e, "loading the planner model failed");
            Err(("unavailable", true))
        }
    }
}

/// One call, falling back to the model's fallback when it is busy or down.
/// Returns the reply (or error) and the model that was used.
async fn call(
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    t: &admin::ai::RuntimeTarget,
    messages: &[ai::Message],
) -> (Result<ai::Completion, ai::AiError>, uuid::Uuid) {
    let request = |max: u32| ai::ChatRequest {
        messages: messages.to_vec(),
        max_output_tokens: max,
        tools: Vec::new(),
    };
    let first = t
        .target
        .client
        .complete(http, &t.target.deployment, &request(t.max_output_tokens))
        .await;
    if let Err(e) = &first
        && crate::workflow_runner::retryable(e.code())
        && let Some(f) =
            crate::workflow_runner::fallback(admin_pool, secrets, t.target.model_id).await
    {
        let second = f
            .target
            .client
            .complete(http, &f.target.deployment, &request(f.max_output_tokens))
            .await;
        return (second, f.target.model_id);
    }
    (first, t.target.model_id)
}

async fn plan_one(
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    job: &PlanJob,
) -> PlanOutcome {
    let started = Instant::now();
    let t = match target(admin_pool, secrets).await {
        Ok(t) => t,
        Err((code, retryable)) => return failed(code, retryable),
    };
    let mut messages = vec![
        ai::Message::new(ai::Role::System, planner::system_prompt()),
        ai::Message::new(
            ai::Role::User,
            planner::user_prompt(
                &job.goal,
                &job.changes,
                job.budget,
                &job.capabilities,
                &job.agents,
            ),
        ),
    ];
    let mut out = PlanOutcome {
        result: Err("bad_response".to_owned()),
        issues: Vec::new(),
        retryable: false,
        model_id: None,
        input_tokens: 0,
        output_tokens: 0,
        latency_ms: 0,
    };
    let names: Vec<(uuid::Uuid, String)> =
        job.agents.iter().map(|a| (a.id, a.name.clone())).collect();
    // The first answer, and one more after telling the model what was wrong.
    for round in 0..2 {
        let (reply, model_id) = call(admin_pool, secrets, http, &t, &messages).await;
        out.model_id = Some(model_id);
        let reply = match reply {
            Ok(r) => r,
            Err(e) => {
                out.result = Err(e.code().to_owned());
                out.retryable = crate::workflow_runner::retryable(e.code());
                break;
            }
        };
        out.input_tokens = out.input_tokens.saturating_add(reply.usage.input_tokens);
        out.output_tokens = out.output_tokens.saturating_add(reply.usage.output_tokens);
        let checked = plan::parse_with(&reply.text, &names)
            .map_err(|i| vec![i])
            .and_then(|p| plan::validate(&p, &job.registry, job.budget));
        match checked {
            Ok(p) => {
                out.result = Ok(p);
                out.issues.clear();
                break;
            }
            Err(issues) => {
                out.result = Err("plan_rejected".to_owned());
                out.retryable = false;
                if round == 0 {
                    messages.push(ai::Message::new(ai::Role::Assistant, reply.text));
                    messages.push(ai::Message::new(
                        ai::Role::User,
                        planner::retry_prompt(&issues),
                    ));
                }
                out.issues = issues.into_iter().take(30).collect::<Vec<Issue>>();
            }
        }
    }
    out.latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
    out
}

/// Starts goals for due schedules (up to `max`). Returns how many were due.
pub async fn schedule_pass(pool: &PgPool, max: i32) -> usize {
    let claims = match tenancy::objective_schedules::claim(pool, max).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "claiming goal schedules failed");
            return 0;
        }
    };
    for claim in &claims {
        match tenancy::objective_schedules::fire(pool, claim).await {
            Ok(Ok(objective)) => {
                tracing::info!(schedule = %claim.schedule_id, %objective, "scheduled goal started");
            }
            Ok(Err(reason)) => {
                tracing::info!(schedule = %claim.schedule_id, reason, "scheduled goal not started");
            }
            Err(e) => {
                tracing::warn!(error = %e, schedule = %claim.schedule_id, "goal schedule failed")
            }
        }
    }
    claims.len()
}
