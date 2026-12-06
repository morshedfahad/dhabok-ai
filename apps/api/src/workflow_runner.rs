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

/// Runs up to `max` steps. Returns how many were run.
pub async fn run_pass(
    pool: &PgPool,
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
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
                let result = run_step(pool, admin_pool, secrets, http, &claim, job).await;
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

fn retryable(code: &str) -> bool {
    matches!(code, "unavailable" | "rate_limited")
}

async fn run_step(
    pool: &PgPool,
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    claim: &Claim,
    mut job: StepJob,
) -> Option<StepResult> {
    let started = Instant::now();
    let actor = claim.started_by.unwrap_or_else(uuid::Uuid::nil);
    if let Some(words) = job.passages.take() {
        job.passages = Some(
            crate::knowledge_vectors::refine(
                pool,
                admin_pool,
                secrets,
                http,
                actor,
                claim.tenant_id,
                job.workspace_id,
                &job.message,
                words,
            )
            .await,
        );
    }
    let target = match admin_pool.acquire().await {
        Ok(mut conn) => admin::ai::runtime_target(&mut conn, secrets, job.model_id)
            .await
            .map_err(|e| tracing::error!(error = %e, "loading the model failed")),
        Err(e) => {
            tracing::error!(error = %e, "database unavailable");
            Err(())
        }
    };
    let (text, model_id, usage, error): (String, _, ai::TokenUsage, Option<String>) = match target {
        Err(()) => (
            String::new(),
            None,
            ai::TokenUsage::default(),
            Some("unavailable".into()),
        ),
        Ok(None) => (
            String::new(),
            None,
            ai::TokenUsage::default(),
            Some("no_model".into()),
        ),
        Ok(Some(t)) => {
            let mut messages = vec![ai::Message {
                role: ai::Role::System,
                content: job.instructions.clone(),
            }];
            if let Some(passages) = &job.passages {
                messages.push(ai::Message {
                    role: ai::Role::System,
                    content: chat::knowledge_prompt(passages),
                });
            }
            messages.push(ai::Message {
                role: ai::Role::User,
                content: job.message.clone(),
            });
            let request = ai::ChatRequest {
                messages,
                max_output_tokens: t.max_output_tokens,
            };
            match t
                .target
                .client
                .complete(http, &t.target.deployment, &request)
                .await
            {
                Ok(c) if c.text.trim().is_empty() => (
                    String::new(),
                    Some(t.target.model_id),
                    c.usage,
                    Some("empty_reply".into()),
                ),
                Ok(c) => (c.text, Some(t.target.model_id), c.usage, None),
                Err(e) => (
                    String::new(),
                    Some(t.target.model_id),
                    ai::TokenUsage::default(),
                    Some(e.code().to_owned()),
                ),
            }
        }
    };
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
    };
    workflows::finish_step(pool, claim, &job, &outcome)
        .await
        .map_err(
            |e| tracing::error!(error = %e, run = %claim.run_id, "saving a workflow step failed"),
        )
        .ok()
}
