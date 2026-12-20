//! Runs objectives' tasks in the worker (workforce Phases 5 and 6).
//!
//! Each pass first ends tasks whose worker went away (their lease ran out),
//! then runs due tasks, several at once: the task's session is opened, its
//! agent's model is called (with knowledge, tools and the model's fallback,
//! like a workflow step) within the task's time limit, and the result moves
//! the task and its objective on. Usage is recorded and charged.

use std::time::{Duration, Instant};

use futures_util::StreamExt as _;
use futures_util::stream::FuturesUnordered;

use infrastructure::crypto::SecretBox;
use sqlx::PgPool;
use tenancy::tasks::{self, TaskOutcome, TaskResult};

use crate::workflow_runner::{AgentCall, ToolEnv, agent_answer, retryable};

/// How long a claimed task stays with this worker before it starts; once
/// started, the lease covers the task's time limit.
const CLAIM_LEASE_SECONDS: i32 = 120;

/// Runs up to `max` tasks, up to `slots` at once (each organization stays
/// within `tasks::TENANT_CAP`). A free slot is filled as soon as a task
/// ends. Returns how many were claimed.
pub async fn run_pass(
    pool: &PgPool,
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    env: &ToolEnv,
    slots: usize,
    max: usize,
) -> usize {
    match tasks::expire(pool).await {
        Ok(0) => {}
        Ok(n) => tracing::warn!(tasks = n, "tasks whose worker went away were moved on"),
        Err(e) => tracing::warn!(error = %e, "expiring tasks failed"),
    }
    let cap = tasks::tenant_cap(pool).await.unwrap_or(tasks::TENANT_CAP);
    let mut running = FuturesUnordered::new();
    let mut claimed = 0;
    let mut more = true;
    loop {
        while more && claimed < max && running.len() < slots.max(1) {
            match tasks::claim(pool, CLAIM_LEASE_SECONDS, cap).await {
                Ok(Some(claim)) => {
                    claimed += 1;
                    running.push(async move {
                        match tasks::start(pool, &claim).await {
                            Ok(Some(job)) => {
                                let result =
                                    run_one(pool, admin_pool, secrets, http, env, &claim, job)
                                        .await;
                                tracing::info!(task = %claim.task_id, attempt = claim.attempt, ?result, "task");
                            }
                            Ok(None) => {}
                            Err(e) => {
                                tracing::warn!(error = %e, task = %claim.task_id, "starting a task failed")
                            }
                        }
                    });
                }
                Ok(None) => more = false,
                Err(e) => {
                    tracing::warn!(error = %e, "claiming a task failed");
                    more = false;
                }
            }
        }
        if running.next().await.is_none() {
            break;
        }
        // A finished task may have released the tasks waiting for it.
        more = true;
    }
    claimed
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
    let mut gate = crate::tool_loop::Gate {
        decisions: std::mem::take(&mut job.decisions),
        paused: None,
        trusted_kinds: tenancy::dropship::trusted_kinds(pool, claim.tenant_id)
            .await
            .unwrap_or_default(),
    };
    // A checkpoint that can't be read is ignored: the task starts afresh.
    let resume = job
        .resume
        .take()
        .and_then(|v| serde_json::from_value::<Vec<ai::Message>>(v).ok())
        .filter(|m| !m.is_empty());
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
            resume,
            gate: Some(&mut gate),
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
    let paused = gate.paused.take().map(|p| tasks::PauseRequest {
        messages: serde_json::to_value(&p.messages).unwrap_or_else(|_| serde_json::json!([])),
        tool_id: p.tool_id,
        tool_key: p.tool_key,
        tool_name: serde_json::to_value(&p.tool_name).unwrap_or_else(|_| serde_json::json!({})),
        arguments: p.arguments,
    });
    // Stopping to ask a person isn't an error.
    let error = answer.error.as_deref().filter(|_| paused.is_none());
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
        paused,
    };
    tasks::finish(pool, claim, &job, &outcome)
        .await
        .map_err(|e| tracing::error!(error = %e, task = %claim.task_id, "saving a task failed"))
        .ok()
}
