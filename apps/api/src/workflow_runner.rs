//! Runs workflow steps in the worker (roadmap step 7, part A).
//!
//! Each pass claims due runs one at a time and runs one step of each: the
//! step's agent gets its instructions (and knowledge, when it uses it) and
//! the step's message, and the model's whole reply becomes the step's
//! answer. Usage is recorded and charged like agent chat. A busy or
//! unreachable provider makes the step wait and try again
//! (`tenancy::workflows::MAX_ATTEMPTS` tries).

use std::time::Instant;

use infrastructure::crypto::SecretBox;
use sqlx::PgPool;
use tenancy::chat;
use tenancy::workflows::{self, Claim, StepJob, StepOutcome, StepResult};

/// How long a claimed run stays with this worker: longer than one model
/// call can take.
const LEASE_SECONDS: i32 = 300;

/// Where tools may go: the endpoint policy and Google's addresses.
pub struct ToolEnv {
    pub policy: ai::endpoint::EndpointPolicy,
    pub google: ai::google::Endpoints,
    pub browser: Option<ai::browser::BrowserWorker>,
}

/// Runs up to `max` steps. Returns how many were run.
pub async fn run_pass(
    pool: &PgPool,
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    env: &ToolEnv,
    max: usize,
) -> usize {
    let mut done = 0;
    while done < max {
        let claim = match workflows::claim(pool, LEASE_SECONDS).await {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => {
                tracing::warn!(error = %e, "claiming a workflow run failed");
                break;
            }
        };
        match workflows::load_step(pool, &claim).await {
            Ok(Some(job)) => {
                let result = run_step(pool, admin_pool, secrets, http, env, &claim, job).await;
                tracing::info!(run = %claim.run_id, ?result, "workflow step");
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(error = %e, run = %claim.run_id, "loading a workflow step failed")
            }
        }
        done += 1;
    }
    done
}

/// Starts runs for due schedules (up to `max`). Returns how many schedules
/// were due.
pub async fn schedule_pass(pool: &PgPool, max: i32) -> usize {
    let claims = match tenancy::workflow_schedules::claim(pool, max).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "claiming workflow schedules failed");
            return 0;
        }
    };
    for claim in &claims {
        match tenancy::workflow_schedules::fire(pool, claim).await {
            Ok(Ok(run)) => {
                tracing::info!(schedule = %claim.schedule_id, %run, "scheduled run started")
            }
            Ok(Err(reason)) => {
                tracing::info!(schedule = %claim.schedule_id, reason, "scheduled run not started");
            }
            Err(e) => tracing::warn!(error = %e, schedule = %claim.schedule_id, "schedule failed"),
        }
    }
    claims.len()
}

pub(crate) fn retryable(code: &str) -> bool {
    matches!(code, "unavailable" | "rate_limited")
}

/// The switched-on fallback of a model, if it has one.
pub(crate) async fn fallback(
    admin_pool: &PgPool,
    secrets: &SecretBox,
    model_id: uuid::Uuid,
) -> Option<admin::ai::RuntimeTarget> {
    let mut conn = admin_pool
        .acquire()
        .await
        .map_err(|e| tracing::error!(error = %e, "database unavailable"))
        .ok()?;
    admin::ai::fallback_target(&mut conn, secrets, model_id)
        .await
        .map_err(|e| tracing::error!(error = %e, "loading the fallback model failed"))
        .ok()
        .flatten()
}

/// One agent call, as workflows and tasks make it.
pub(crate) struct AgentCall<'a> {
    pub actor: uuid::Uuid,
    pub tenant_id: uuid::Uuid,
    pub workspace_id: uuid::Uuid,
    pub instructions: &'a str,
    /// `None`: the default model.
    pub model_id: Option<uuid::Uuid>,
    pub message: &'a str,
    /// Knowledge passages found by words, refined by vectors here.
    pub passages: Option<Vec<tenancy::knowledge::Passage>>,
    pub tool_ids: &'a [uuid::Uuid],
    /// Go on from a saved conversation instead of starting one.
    pub resume: Option<Vec<ai::Message>>,
    /// Approvals for tools that need them (goal tasks only).
    pub gate: Option<&'a mut crate::tool_loop::Gate>,
}

/// Calls the agent's model (its fallback when it is busy or down), with its
/// knowledge and tools. Returns the answer, the model that answered and the
/// passages that were given.
pub(crate) async fn agent_answer(
    pool: &PgPool,
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    env: &ToolEnv,
    mut call: AgentCall<'_>,
) -> (
    crate::tool_loop::Answer,
    Option<uuid::Uuid>,
    Option<Vec<tenancy::knowledge::Passage>>,
) {
    let passages = match call.passages.take().filter(|_| call.resume.is_none()) {
        Some(words) => Some(
            crate::knowledge_vectors::refine(
                pool,
                admin_pool,
                secrets,
                http,
                call.actor,
                call.tenant_id,
                call.workspace_id,
                call.message,
                words,
            )
            .await,
        ),
        None => None,
    };
    let target = match admin_pool.acquire().await {
        Ok(mut conn) => admin::ai::runtime_target(&mut conn, secrets, call.model_id)
            .await
            .map_err(|e| tracing::error!(error = %e, "loading the model failed")),
        Err(e) => {
            tracing::error!(error = %e, "database unavailable");
            Err(())
        }
    };
    let failed = |code: &str| crate::tool_loop::Answer {
        error: Some(code.into()),
        ..Default::default()
    };
    let t = match target {
        Err(()) => return (failed("unavailable"), None, passages),
        Ok(None) => return (failed("no_model"), None, passages),
        Ok(Some(t)) => t,
    };
    let messages = match call.resume.take() {
        Some(saved) => saved,
        None => {
            let mut messages = vec![ai::Message::new(
                ai::Role::System,
                call.instructions.to_owned(),
            )];
            if let Some(passages) = &passages {
                messages.push(ai::Message::new(
                    ai::Role::System,
                    chat::knowledge_prompt(passages),
                ));
            }
            messages.push(ai::Message::new(ai::Role::User, call.message.to_owned()));
            messages
        }
    };
    let request = ai::ChatRequest {
        messages,
        max_output_tokens: t.max_output_tokens,
        tools: Vec::new(),
    };
    let tools = crate::tool_loop::load(admin_pool, secrets, env.policy, call.tool_ids).await;
    let ctx = crate::tool_loop::Context {
        pool,
        admin_pool,
        secrets,
        http,
        google: &env.google,
        browser: env.browser.as_ref(),
        storage: None,
        store_test_base: None,
        actor: call.actor,
        tenant_id: call.tenant_id,
    };
    let answer = crate::tool_loop::answer_gated(
        &ctx,
        &t.target,
        request.clone(),
        tools.as_ref(),
        false,
        |_| {},
        call.gate.as_deref_mut(),
    )
    .await;
    // Busy or unreachable: the model's fallback answers, if it has one.
    let fallback = if answer.error.as_deref().is_some_and(retryable) && answer.text.is_empty() {
        fallback(admin_pool, secrets, t.target.model_id).await
    } else {
        None
    };
    match fallback {
        Some(f) => {
            let request = ai::ChatRequest {
                max_output_tokens: f.max_output_tokens,
                ..request
            };
            let answer = crate::tool_loop::answer_gated(
                &ctx,
                &f.target,
                request,
                tools.as_ref(),
                false,
                |_| {},
                call.gate.as_deref_mut(),
            )
            .await;
            (answer, Some(f.target.model_id), passages)
        }
        None => (answer, Some(t.target.model_id), passages),
    }
}

async fn run_step(
    pool: &PgPool,
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    env: &ToolEnv,
    claim: &Claim,
    mut job: StepJob,
) -> Option<StepResult> {
    let started = Instant::now();
    let (answer, model_id, passages) = agent_answer(
        pool,
        admin_pool,
        secrets,
        http,
        env,
        AgentCall {
            actor: claim.started_by.unwrap_or_else(uuid::Uuid::nil),
            tenant_id: claim.tenant_id,
            workspace_id: job.workspace_id,
            instructions: &job.instructions,
            model_id: job.model_id,
            message: &job.message,
            passages: job.passages.take(),
            tool_ids: &job.tool_ids,
            resume: None,
            gate: None,
        },
    )
    .await;
    job.passages = passages;
    let crate::tool_loop::Answer {
        text,
        usage,
        error,
        tools_used,
        calls,
    } = answer;
    let sources = match (&job.passages, &error) {
        (Some(passages), None) => chat::sources_of(passages),
        _ => Vec::new(),
    };
    let outcome = StepOutcome {
        output: &text,
        model_id,
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
        retryable: error.as_deref().is_some_and(retryable),
        error: error.as_deref(),
        sources: &sources,
        tools_used: &tools_used,
        tool_calls: &calls,
    };
    workflows::finish_step(pool, claim, &job, &outcome)
        .await
        .map_err(
            |e| tracing::error!(error = %e, run = %claim.run_id, "saving a workflow step failed"),
        )
        .ok()
}
