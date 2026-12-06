//! Knowledge search by meaning (roadmap step 6, part B).
//!
//! With a default embedding model set up in the Admin Portal:
//! - the worker gives every passage a vector, in the background
//!   ([`index_pass`]); each call is charged to the organization's credits;
//! - an agent's question gets a vector too, and the passages closest in
//!   meaning are joined with the word matches ([`refine`]).
//!
//! Without one, or when the provider can't be reached, search uses words
//! alone, as before.

use std::time::Instant;

use ai::azure::EMBEDDING_BATCH;
use infrastructure::crypto::SecretBox;
use sqlx::PgPool;
use tenancy::knowledge::{self, EmbeddingCall, Passage, PendingDocument, SEARCH_LIMIT};
use uuid::Uuid;

/// Longest question text turned into a vector.
const QUESTION_CHARS: usize = 4000;

async fn target(admin_pool: &PgPool, secrets: &SecretBox) -> Option<admin::ai::ModelTarget> {
    let mut conn = admin_pool
        .acquire()
        .await
        .map_err(|e| tracing::warn!(error = %e, "database unavailable"))
        .ok()?;
    admin::ai::embedding_target(&mut conn, secrets)
        .await
        .map_err(|e| tracing::warn!(error = %e, "loading the embedding model failed"))
        .ok()
        .flatten()
}

fn millis(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

/// The passages for an agent's question: word matches (`words`, best first)
/// joined with the closest in meaning, at most [`SEARCH_LIMIT`].
#[allow(clippy::too_many_arguments)]
pub async fn refine(
    pool: &PgPool,
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    question: &str,
    words: Vec<Passage>,
) -> Vec<Passage> {
    let limit = usize::try_from(SEARCH_LIMIT).unwrap_or(5);
    let Some(t) = target(admin_pool, secrets).await else {
        return words.into_iter().take(limit).collect();
    };
    let text: String = question.chars().take(QUESTION_CHARS).collect();
    let started = Instant::now();
    let outcome = t.client.embed(http, &t.deployment, &[text]).await;
    let latency = millis(started);
    let result: Result<Vec<Passage>, tenancy::TenancyError> = async {
        let mut tx = tenancy::context::scoped(pool, actor, Some(tenant_id)).await?;
        let (tokens, error, vector) = match &outcome {
            Ok(e) => (e.input_tokens, None, e.vectors.first()),
            Err(err) => (0, Some(err.code()), None),
        };
        knowledge::record_embedding_usage(
            &mut tx,
            &EmbeddingCall {
                model_id: t.model_id,
                tenant_id,
                workspace_id,
                user_id: Some(actor),
                input_tokens: tokens,
                latency_ms: latency,
                error,
            },
        )
        .await?;
        let found = match vector {
            Some(v) => {
                knowledge::search_by_meaning(
                    &mut tx,
                    tenant_id,
                    workspace_id,
                    t.model_id,
                    v,
                    SEARCH_LIMIT * 2,
                )
                .await?
            }
            None => Vec::new(),
        };
        tx.commit().await?;
        Ok(found)
    }
    .await;
    match result {
        Ok(meaning) => knowledge::combine(words, meaning, limit),
        Err(e) => {
            tracing::warn!(error = %e, "search by meaning failed; using words alone");
            words.into_iter().take(limit).collect()
        }
    }
}

/// Gives passages their vectors: up to `max_calls` provider calls this pass.
/// Returns how many passages got one, or `Err` with that count when the
/// provider failed (the caller waits before trying again).
pub async fn index_pass(
    pool: &PgPool,
    admin_pool: &PgPool,
    secrets: &SecretBox,
    http: &ai::HttpClient,
    max_calls: usize,
) -> Result<usize, usize> {
    let Some(t) = target(admin_pool, secrets).await else {
        return Ok(0);
    };
    let docs = match knowledge::pending_documents(pool, t.model_id, 20).await {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e, "reading the knowledge to-do list failed");
            return Err(0);
        }
    };
    let mut calls = 0;
    let mut done = 0;
    for doc in docs {
        while calls < max_calls {
            match index_batch(pool, &t, http, &doc).await {
                Ok(0) => break,
                Ok(n) => {
                    calls += 1;
                    done += n;
                }
                Err(()) => return Err(done),
            }
        }
    }
    Ok(done)
}

/// One batch of a document: `Ok(0)` when it has nothing left (or no credits).
async fn index_batch(
    pool: &PgPool,
    t: &admin::ai::ModelTarget,
    http: &ai::HttpClient,
    doc: &PendingDocument,
) -> Result<usize, ()> {
    let batch = i64::try_from(EMBEDDING_BATCH).unwrap_or(32);
    let passages = match knowledge::next_unembedded(pool, doc, t.model_id, batch).await {
        Ok(Some(p)) if !p.is_empty() => p,
        Ok(_) => return Ok(0),
        Err(e) => {
            tracing::warn!(error = %e, "reading passages failed");
            return Err(());
        }
    };
    let texts: Vec<String> = passages.iter().map(|(_, c)| c.clone()).collect();
    let started = Instant::now();
    let outcome = t.client.embed(http, &t.deployment, &texts).await;
    let latency = millis(started);
    let call = |tokens, error| EmbeddingCall {
        model_id: t.model_id,
        tenant_id: doc.tenant_id,
        workspace_id: doc.workspace_id,
        user_id: doc.uploaded_by,
        input_tokens: tokens,
        latency_ms: latency,
        error,
    };
    match outcome {
        Ok(e) => {
            let vectors: Vec<(Uuid, Vec<f32>)> =
                passages.iter().map(|(id, _)| *id).zip(e.vectors).collect();
            let n = vectors.len();
            knowledge::save_vectors(pool, doc, &vectors, &call(e.input_tokens, None))
                .await
                .map_err(|e| tracing::warn!(error = %e, "saving vectors failed"))?;
            Ok(n)
        }
        Err(err) => {
            tracing::warn!(error = %err, "making vectors failed; will retry");
            if let Ok(mut tx) = tenancy::context::scoped(
                pool,
                doc.uploaded_by.unwrap_or_else(Uuid::nil),
                Some(doc.tenant_id),
            )
            .await
                && knowledge::record_embedding_usage(&mut tx, &call(0, Some(err.code())))
                    .await
                    .is_ok()
            {
                let _ = tx.commit().await;
            }
            Err(())
        }
    }
}
