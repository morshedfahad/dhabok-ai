//! Customer chat: chat boxes for a business's website, the public API its
//! visitors' page uses (no sign-in: a public key and a visitor token), and
//! the inbox. Authorization, module checks and auditing happen in
//! `tenancy::customer_chat`.

use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use tenancy::customer_chat::{
    self as chat, ConversationAction, Inbox, InboxConversation, PersonReply, PublicWidget,
    VisitorInput, VisitorNext, VisitorPrepared, VisitorReply, VisitorSession, VisitorStart,
    VisitorThread, WidgetInput, WidgetList, WidgetView,
};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AuthState, ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::routes::admin::db_error;
use crate::state::AppState;
use platform_core::ErrorCode;

const HOUR: Duration = Duration::from_secs(3600);
/// The longest a visitor waits for an answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(90);
/// The header carrying the visitor's token.
pub const TOKEN_HEADER: &str = "x-visitor-token";

/// A chat box for its visitors' page, with the sites that may show it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PublicWidgetView {
    #[serde(flatten)]
    pub widget: PublicWidget,
    pub allowed_origins: Vec<String>,
}

/// Which conversations to list.
#[derive(Clone, Debug, Default, Deserialize, IntoParams)]
pub struct InboxQuery {
    /// `open`, `needs_person` or `solved`.
    pub status: Option<String>,
}

fn ip_key(meta: &ClientMeta) -> String {
    meta.ip
        .map_or_else(|| "unknown".to_owned(), |ip| ip.to_string())
}

fn token(headers: &HeaderMap) -> String {
    headers
        .get(TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

/// A workspace's chat boxes (needs `agent.read`).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/chat-widgets", tag = "customer-chat",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)),
    responses((status = 200, body = WidgetList), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_widgets(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<WidgetList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        chat::list_widgets(&auth.pool, s.user.id, tenant_id, workspace_id).await?,
    ))
}

/// Set up a chat box for a website (needs `agent.manage`).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/chat-widgets", tag = "customer-chat",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)), request_body = WidgetInput,
    responses((status = 201, body = WidgetView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn create_widget(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<WidgetInput>,
) -> Result<(StatusCode, Json<WidgetView>), ApiError> {
    let auth = auth_state(&state)?;
    let w = chat::create_widget(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        &body,
        &meta.request_meta(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(w)))
}

/// Change a chat box, or turn it off (needs `agent.manage`).
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/chat-widgets/{widget_id}", tag = "customer-chat",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("widget_id" = Uuid, Path)), request_body = WidgetInput,
    responses((status = 200, body = WidgetView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_widget(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, widget_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<WidgetInput>,
) -> Result<Json<WidgetView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        chat::update_widget(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            widget_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Visitor conversations, people-needed first, then newest (needs `agent.read`).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/visitor-conversations", tag = "customer-chat",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), InboxQuery),
    responses((status = 200, body = Inbox), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn inbox(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Query(q): Query<InboxQuery>,
) -> Result<Json<Inbox>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        chat::inbox(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            q.status.as_deref(),
        )
        .await?,
    ))
}

/// One visitor conversation with its messages (needs `agent.read`).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/visitor-conversations/{conversation_id}", tag = "customer-chat",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("conversation_id" = Uuid, Path)),
    responses((status = 200, body = InboxConversation), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn get_conversation(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, conversation_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<InboxConversation>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        chat::get_conversation(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            conversation_id,
        )
        .await?,
    ))
}

/// Answer a visitor yourself; you take the conversation over (needs `agent.chat`).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/visitor-conversations/{conversation_id}/reply", tag = "customer-chat",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("conversation_id" = Uuid, Path)), request_body = PersonReply,
    responses((status = 200, body = InboxConversation), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn reply(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, conversation_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<PersonReply>,
) -> Result<Json<InboxConversation>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        chat::reply(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            conversation_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Take over, hand back to the team member, solve or reopen (needs `agent.chat`).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/visitor-conversations/{conversation_id}/{action}", tag = "customer-chat",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("conversation_id" = Uuid, Path),
           ("action" = ConversationAction, Path, description = "`take_over`, `hand_back`, `solve` or `reopen`")),
    responses((status = 200, body = InboxConversation), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn act(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, conversation_id, action)): Path<(
        Uuid,
        Uuid,
        Uuid,
        ConversationAction,
    )>,
) -> Result<Json<InboxConversation>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        chat::act(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            conversation_id,
            action,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// A chat box for its visitors' page (no sign-in).
#[utoipa::path(get, path = "/api/v1/public/chat/{key}", tag = "customer-chat",
    params(("key" = String, Path)),
    responses((status = 200, body = PublicWidgetView), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn public_widget(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<PublicWidgetView>, ApiError> {
    let auth = auth_state(&state)?;
    let (widget, allowed_origins) = chat::public_widget(&auth.pool, &key).await?;
    Ok(Json(PublicWidgetView {
        widget,
        allowed_origins,
    }))
}

/// Start a visitor conversation. The token comes back once; send it as
/// `x-visitor-token` afterwards.
#[utoipa::path(post, path = "/api/v1/public/chat/{key}/conversations", tag = "customer-chat",
    params(("key" = String, Path)), request_body = VisitorStart,
    responses((status = 201, body = VisitorSession), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn start(
    State(state): State<AppState>,
    meta: ClientMeta,
    Path(key): Path<String>,
    Json(body): Json<VisitorStart>,
) -> Result<(StatusCode, Json<VisitorSession>), ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("visitor-start:{}", ip_key(&meta)),
            max: 20,
            window: HOUR,
        }],
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(chat::start(&auth.pool, &key, &body).await?),
    ))
}

/// A visitor's conversation (needs its token).
#[utoipa::path(get, path = "/api/v1/public/chat/{key}/conversations/{conversation_id}", tag = "customer-chat",
    params(("key" = String, Path), ("conversation_id" = Uuid, Path),
           ("x-visitor-token" = String, Header, description = "The token from starting the conversation")),
    responses((status = 200, body = VisitorThread), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn thread(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((key, conversation_id)): Path<(String, Uuid)>,
) -> Result<Json<VisitorThread>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        chat::visitor_thread(&auth.pool, &key, conversation_id, &token(&headers)).await?,
    ))
}

/// A visitor writes, or asks for a person. The team member answers within
/// the request unless a person has the conversation; returns the thread.
#[utoipa::path(post, path = "/api/v1/public/chat/{key}/conversations/{conversation_id}/messages", tag = "customer-chat",
    params(("key" = String, Path), ("conversation_id" = Uuid, Path),
           ("x-visitor-token" = String, Header, description = "The token from starting the conversation")),
    request_body = VisitorInput,
    responses((status = 200, body = VisitorThread), (status = 402, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn send(
    State(state): State<AppState>,
    meta: ClientMeta,
    headers: HeaderMap,
    Path((key, conversation_id)): Path<(String, Uuid)>,
    Json(body): Json<VisitorInput>,
) -> Result<Json<VisitorThread>, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[
            Limit {
                key: format!("visitor-send:{}", ip_key(&meta)),
                max: 60,
                window: HOUR,
            },
            Limit {
                key: format!("visitor-conversation:{conversation_id}"),
                max: 40,
                window: HOUR,
            },
        ],
    )
    .await?;
    let token = token(&headers);
    let next = chat::visitor_send(&auth.pool, &key, conversation_id, &token, &body).await?;
    if let VisitorNext::Answer(prepared) = next {
        answer_and_store(auth, &prepared).await?;
    }
    Ok(Json(
        chat::visitor_thread(&auth.pool, &key, conversation_id, &token).await?,
    ))
}

/// The team member answers, and the answer is stored (and queued for the
/// platform the conversation came from).
async fn answer_and_store(auth: &AuthState, prepared: &VisitorPrepared) -> Result<(), ApiError> {
    let reply = match tokio::time::timeout(ANSWER_TIMEOUT, answer(auth, prepared)).await {
        Ok(r) => r,
        Err(_) => Answered {
            text: String::new(),
            model_id: None,
            usage: ai::TokenUsage::default(),
            error: Some("timeout".into()),
            latency_ms: u32::try_from(ANSWER_TIMEOUT.as_millis()).unwrap_or(u32::MAX),
        },
    };
    chat::visitor_finish(
        &auth.pool,
        prepared,
        &VisitorReply {
            text: &reply.text,
            model_id: reply.model_id,
            input_tokens: reply.usage.input_tokens,
            output_tokens: reply.usage.output_tokens,
            latency_ms: reply.latency_ms,
            error: reply.error.as_deref(),
        },
    )
    .await?;
    Ok(())
}

/// Meta's check when the webhook is set up: `hub.challenge` is echoed when
/// `hub.verify_token` matches.
#[derive(Debug, Deserialize, IntoParams)]
pub struct WebhookCheck {
    #[serde(rename = "hub.mode")]
    #[param(rename = "hub.mode")]
    pub mode: Option<String>,
    #[serde(rename = "hub.verify_token")]
    #[param(rename = "hub.verify_token")]
    pub verify_token: Option<String>,
    #[serde(rename = "hub.challenge")]
    #[param(rename = "hub.challenge")]
    pub challenge: Option<String>,
}

async fn meta_secret(auth: &AuthState) -> Result<Option<String>, ApiError> {
    let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
    Ok(admin::social::app_secret(&mut conn, &auth.secrets, "meta").await?)
}

/// Meta confirms the messages webhook (Admin → Tools shows the token).
#[utoipa::path(get, path = "/api/v1/webhooks/meta", tag = "customer-chat", params(WebhookCheck),
    responses((status = 200, body = String), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn meta_webhook_check(
    State(state): State<AppState>,
    Query(q): Query<WebhookCheck>,
) -> Result<String, ApiError> {
    let auth = auth_state(&state)?;
    let secret = meta_secret(auth)
        .await?
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound))?;
    let expected = social::messaging::verify_token(&secret);
    let given = q.verify_token.unwrap_or_default();
    let challenge = q.challenge.unwrap_or_default();
    let ok = q.mode.as_deref() == Some("subscribe")
        && given.len() == expected.len()
        && bool::from(subtle::ConstantTimeEq::ct_eq(
            given.as_bytes(),
            expected.as_bytes(),
        ))
        && !challenge.is_empty()
        && challenge.len() <= 200
        && challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(challenge)
    } else {
        Err(ApiError::new(ErrorCode::Forbidden))
    }
}

/// Messages to connected Facebook Pages, Instagram accounts and WhatsApp
/// numbers. Only deliveries signed with the Meta app secret are read; each
/// message goes to the inbox of the chat box chosen for its account, and
/// that chat box's team member answers (after the reply, in the background).
#[utoipa::path(post, path = "/api/v1/webhooks/meta", tag = "customer-chat",
    request_body(content = String, content_type = "application/json"),
    responses((status = 200, description = "Received"), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn meta_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    let secret = meta_secret(auth)
        .await?
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound))?;
    let signature = headers
        .get("x-hub-signature-256")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if !social::messaging::signed(&secret, &body, signature) {
        return Err(ApiError::new(ErrorCode::Forbidden));
    }
    let messages = social::messaging::parse(&body);
    if !messages.is_empty() {
        // Meta wants a quick answer; the team member answers afterwards.
        tokio::spawn(async move {
            let Ok(auth) = auth_state(&state) else {
                return;
            };
            for m in messages {
                if let Err(e) = receive(auth, &m).await {
                    tracing::warn!(error = ?e, platform = %m.platform, "taking in a message failed");
                }
            }
        });
    }
    Ok(StatusCode::OK)
}

async fn receive(auth: &AuthState, m: &social::messaging::Inbound) -> Result<(), ApiError> {
    let Some((tenant_id, account_id, Some(widget_id))) =
        chat::channel_account(&auth.pool, &m.platform, &m.account).await?
    else {
        // Not connected here, or no chat box answers it.
        return Ok(());
    };
    let next = chat::channel_receive(
        &auth.pool,
        &chat::ChannelMessage {
            tenant_id,
            account_id,
            widget_id,
            channel: &m.platform,
            sender: &m.sender,
            sender_name: m.sender_name.as_deref(),
            message_id: &m.message_id,
            text: &m.text,
        },
    )
    .await?;
    if let Some(VisitorNext::Answer(prepared)) = next {
        answer_and_store(auth, &prepared).await?;
    }
    Ok(())
}

struct Answered {
    text: String,
    model_id: Option<Uuid>,
    usage: ai::TokenUsage,
    error: Option<String>,
    latency_ms: u32,
}

/// The team member's answer: its instructions with the visitor rules, the
/// business's matching documents, and the conversation; no tools.
async fn answer(auth: &AuthState, prepared: &VisitorPrepared) -> Answered {
    let started = Instant::now();
    let target = match auth.admin_pool.acquire().await {
        Ok(mut conn) => admin::ai::runtime_target(&mut conn, &auth.secrets, prepared.model_id)
            .await
            .map_err(|e| tracing::error!(error = %e, "loading the model failed")),
        Err(e) => {
            tracing::error!(error = %e, "database unavailable");
            Err(())
        }
    };
    let failed = |code: &str| Answered {
        text: String::new(),
        model_id: None,
        usage: ai::TokenUsage::default(),
        error: Some(code.to_owned()),
        latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
    };
    let t = match target {
        Err(()) => return failed("unavailable"),
        Ok(None) => return failed("no_model"),
        Ok(Some(t)) => t,
    };
    let mut messages = vec![ai::Message::new(
        ai::Role::System,
        prepared.instructions.clone(),
    )];
    if let Some(passages) = &prepared.passages {
        let best: Vec<_> = passages
            .iter()
            .take(usize::try_from(tenancy::knowledge::SEARCH_LIMIT).unwrap_or(5))
            .cloned()
            .collect();
        messages.push(ai::Message::new(
            ai::Role::System,
            tenancy::chat::knowledge_prompt(&best),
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
        max_output_tokens: t.max_output_tokens.min(1500),
        tools: Vec::new(),
    };
    let ctx = crate::tool_loop::Context {
        pool: &auth.pool,
        admin_pool: &auth.admin_pool,
        secrets: &auth.secrets,
        http: &auth.ai_http,
        google: &auth.google,
        browser: None,
        storage: None,
        store_test_base: None,
        actor: Uuid::nil(),
        tenant_id: prepared.tenant_id,
    };
    let a = crate::tool_loop::answer(&ctx, &t.target, request, None, false, |_| {}).await;
    Answered {
        text: a.text,
        model_id: Some(t.target.model_id),
        usage: a.usage,
        error: a.error,
        latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
    }
}
