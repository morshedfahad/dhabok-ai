//! Runs objectives' tasks in the worker (workforce Phase 5).
//!
//! Each pass first ends tasks whose worker went away (their lease ran out),
//! then claims due tasks one at a time: the task's session is opened, its
//! agent's model is called (with knowledge, tools and the model's fallback,
//! like a workflow step) within the task's time limit, and the result moves
//! the task and its objective on. Usage is recorded and charged.

use std::time::{Duration, Instant};

use infrastructure::crypto::SecretBox;
use sqlx::PgPool;
use tenancy::tasks::{self, TaskOutcome, TaskResult};

use crate::workflow_runner::{AgentCall, ToolEnv, agent_answer, retryable};

/// How long a claimed task stays with this worker before it starts; once
/// started, the lease covers the task's time limit.
const CLAIM_LEASE_SECONDS: i32 = 120;

/// Runs up to `max` tasks. Returns how many were claimed.
pub async fn run_pass(
    pool: &PgPool,
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    env: &ToolEnv,
    max: usize,
) -> usize {
    match tasks::expire(pool).await {
        Ok(0) => {}
        Ok(n) => tracing::warn!(tasks = n, "tasks whose worker went away were moved on"),
        Err(e) => tracing::warn!(error = %e, "expiring tasks failed"),
    }
    let mut done = 0;
    while done < max {
        let claim = match tasks::claim(pool, CLAIM_LEASE_SECONDS, tasks::TENANT_CAP).await {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => {
                tracing::warn!(error = %e, "claiming a task failed");
                break;
            }
        };
        match tasks::start(pool, &claim).await {
            Ok(Some(job)) => {
                let result = run_one(pool, admin_pool, secrets, http, env, &claim, job).await;
                tracing::info!(task = %claim.task_id, attempt = claim.attempt, ?result, "task");
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, task = %claim.task_id, "starting a task failed"),
        }
        done += 1;
    }
    done
}

async fn run_one(
    pool: &PgPool,
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    env: &ToolEnv,
    claim: &tasks::Claim,
    mut job: tasks::TaskJob,
) -> Option<TaskResult> {
    let started = Instant::now();
    let call = agent_answer(
        pool,
        admin_pool,
        secrets,
        http,
        env,
        AgentCall {
            actor: claim.actor.unwrap_or_else(uuid::Uuid::nil),
            tenant_id: claim.tenant_id,
            workspace_id: job.workspace_id,
            instructions: &job.instructions,
            model_id: job.model_id,
            message: &job.message,
            passages: job.passages.take(),
            tool_ids: &job.tool_ids,
        },
    );
    let (answer, model_id) =
        match tokio::time::timeout(Duration::from_secs(job.timeout_seconds), call).await {
            Ok((answer, model_id, _)) => (answer, model_id),
            // Too slow: tried again later, like a busy provider.
            Err(_) => (
                crate::tool_loop::Answer {
                    error: Some("timeout".into()),
                    ..Default::default()
                },
                None,
            ),
        };
    let error = answer.error.as_deref();
    let outcome = TaskOutcome {
        output: &answer.text,
        model_id,
        input_tokens: answer.usage.input_tokens,
        output_tokens: answer.usage.output_tokens,
        latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
        rounds: u32::try_from(answer.calls.len())
            .unwrap_or(u32::MAX)
            .saturating_add(1),
        retryable: error.is_some_and(|c| retryable(c) || c == "timeout"),
        error,
        tool_calls: &answer.calls,
    };
    tasks::finish(pool, claim, &job, &outcome)
        .await
        .map_err(|e| tracing::error!(error = %e, task = %claim.task_id, "saving a task failed"))
        .ok()
}
