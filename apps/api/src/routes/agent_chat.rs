//! Chatting with an agent (roadmap step 4, part C).
//!
//! `POST …/agents/{agent_id}/chat` stores the person's message, then answers
//! with server-sent events while the model writes:
//! - `start`: `{ "conversation_id", "message" }` (the stored message);
//! - `delta`: `{ "text" }`, a piece of the reply;
//! - `done`: `{ "message" }`, the stored reply (with its `sources` when the
//!   agent answers from the workspace's documents, and `tools_used`);
//! - `error`: `{ "code", "message" }`, the stored failed reply (`code` is
//!   `no_model`, `rate_limited`, `unavailable`, …).
//!
//! The reply runs in its own task, so it is stored even if the person
//! leaves the page. Errors before the stream starts (access, validation,
//! limits) are ordinary JSON errors.

use std::convert::Infallible;
use std::time::{Duration, Instant};

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse as _, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use tenancy::chat::{self, ConversationDetail, ConversationView, Prepared, Reply};
use tokio::sync::mpsc;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::state::AppState;

/// A message to an agent.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ChatInput {
    /// Continue this conversation; omit to start a new one.
    #[serde(default)]
    pub conversation_id: Option<Uuid>,
    /// Up to 8,000 characters.
    pub message: String,
}

/// The caller's conversations with an agent, newest first.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}/conversations", tag = "agents",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path)),
    responses((status = 200, body = [ConversationView]), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_conversations(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<Vec<ConversationView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        chat::list(&auth.pool, s.user.id, tenant_id, workspace_id, agent_id).await?,
    ))
}

/// One of the caller's conversations, with its messages.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}/conversations/{conversation_id}", tag = "agents",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path), ("conversation_id" = Uuid, Path)),
    responses((status = 200, body = ConversationDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn get_conversation(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id, conversation_id)): Path<(Uuid, Uuid, Uuid, Uuid)>,
) -> Result<Json<ConversationDetail>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        chat::get(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            agent_id,
            conversation_id,
        )
        .await?,
    ))
}

fn event(name: &str, data: &Value) -> Bytes {
    Bytes::from(format!("event: {name}\ndata: {data}\n\n"))
}

/// Send a message to an agent; the reply streams back as server-sent events
/// (`start`, `delta`…, then `done` or `error`). Needs `agent.chat`.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}/chat", tag = "agents",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path)), request_body = ChatInput,
    responses((status = 200, description = "Server-sent events", content_type = "text/event-stream", body = String),
              (status = 403, body = platform_core::ErrorEnvelope), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn send_message(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<ChatInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let actor = s.user.id;
    enforce(
        auth,
        &[
            Limit {
                key: format!("agent-chat:{actor}"),
                max: 30,
                window: Duration::from_secs(10 * 60),
            },
            Limit {
                key: format!("agent-chat-org:{tenant_id}"),
                max: 600,
                window: Duration::from_secs(10 * 60),
            },
        ],
    )
    .await?;
    let prepared = chat::prepare(
        &auth.pool,
        actor,
        tenant_id,
        workspace_id,
        agent_id,
        body.conversation_id,
        &body.message,
    )
    .await?;

    let (tx, rx) = mpsc::unbounded_channel::<Bytes>();
    let _ = tx.send(event(
        "start",
        &json!({ "conversation_id": prepared.conversation_id, "message": prepared.user_message }),
    ));
    tokio::spawn(answer(
        state.clone(),
        actor,
        tenant_id,
        workspace_id,
        prepared,
        tx,
    ));

    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|b| (Ok::<_, Infallible>(b), rx))
    });
    let mut res = Body::from_stream(stream).into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-store, no-transform"),
    );
    // Tell nginx not to hold the stream back.
    h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(res)
}

/// Calls the model, streams its pieces to `tx` (if the person is still
/// there), and stores the result either way.
async fn answer(
    state: AppState,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    mut prepared: Prepared,
    tx: mpsc::UnboundedSender<Bytes>,
) {
    let Ok(auth) = auth_state(&state) else { return };
    let started = Instant::now();
    // Knowledge: join the word matches with the passages closest in meaning.
    if let Some(words) = prepared.passages.take() {
        prepared.passages = Some(
            crate::knowledge_vectors::refine(
                &auth.pool,
                &auth.admin_pool,
                &auth.secrets,
                &auth.ai_http,
                actor,
                tenant_id,
                workspace_id,
                &prepared.question,
                words,
            )
            .await,
        );
    }
    let target = match auth.admin_pool.acquire().await {
        Ok(mut conn) => admin::ai::runtime_target(&mut conn, &auth.secrets, prepared.model_id)
            .await
            .map_err(|e| tracing::error!(error = %e, "loading the model failed")),
        Err(e) => {
            tracing::error!(error = %e, "database unavailable");
            Err(())
        }
    };
    let (answer, model_id) = match target {
        Err(()) => (
            crate::tool_loop::Answer {
                error: Some("unavailable".into()),
                ..Default::default()
            },
            None,
        ),
        Ok(None) => (
            crate::tool_loop::Answer {
                error: Some("no_model".into()),
                ..Default::default()
            },
            None,
        ),
        Ok(Some(t)) => {
            let mut messages = vec![ai::Message::new(
                ai::Role::System,
                prepared.instructions.clone(),
            )];
            if let Some(passages) = &prepared.passages {
                messages.push(ai::Message::new(
                    ai::Role::System,
                    chat::knowledge_prompt(passages),
                ));
            }
            messages.extend(prepared.history.iter().map(|(role, content)| {
                ai::Message::new(
                    if role == "assistant" {
                        ai::Role::Assistant
                    } else {
                        ai::Role::User
                    },
                    content.clone(),
                )
            }));
            let request = ai::ChatRequest {
                messages,
                max_output_tokens: t.max_output_tokens,
                tools: Vec::new(),
            };
            let tools = crate::tool_loop::load(
                &auth.admin_pool,
                &auth.secrets,
                auth.ai_endpoints,
                &prepared.tool_ids,
            )
            .await;
            let ctx = crate::tool_loop::Context {
                pool: &auth.pool,
                admin_pool: &auth.admin_pool,
                secrets: &auth.secrets,
                http: &auth.ai_http,
                google: &auth.google,
                browser: auth.browser.as_ref(),
                storage: Some(auth.storage.as_ref()),
                store_test_base: auth.store_test_base.as_deref(),
                actor,
                tenant_id,
            };
            let answer =
                crate::tool_loop::answer(&ctx, &t.target, request, tools.as_ref(), true, |piece| {
                    let _ = tx.send(event("delta", &json!({ "text": piece })));
                })
                .await;
            (answer, Some(t.target.model_id))
        }
    };
    let crate::tool_loop::Answer {
        text,
        usage,
        error,
        tools_used,
        calls,
    } = answer;
    let latency = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
    // Sources only for a reply that was written from them.
    let sources = match (&prepared.passages, &error) {
        (Some(passages), None) => chat::sources_of(passages),
        _ => Vec::new(),
    };
    let stored = chat::finish(
        &auth.pool,
        actor,
        tenant_id,
        workspace_id,
        prepared.conversation_id,
        &Reply {
            text: &text,
            agent_version: prepared.agent_version,
            model_id,
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            latency_ms: latency,
            error: error.as_deref(),
            sources: &sources,
            tools_used: &tools_used,
            tool_calls: &calls,
            agent_id: prepared.agent_id,
        },
    )
    .await;
    match (stored, error) {
        (Ok(message), None) => {
            let _ = tx.send(event("done", &json!({ "message": message })));
        }
        (Ok(message), Some(code)) => {
            let _ = tx.send(event("error", &json!({ "code": code, "message": message })));
        }
        (Err(e), _) => {
            tracing::error!(error = %e, "storing the reply failed");
            let _ = tx.send(event("error", &json!({ "code": "unavailable" })));
        }
    }
}
