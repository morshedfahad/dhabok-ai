//! Liveness and readiness.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::request_context::current_request_id;
use crate::state::AppState;

pub const SERVICE_NAME: &str = "dhabok-api";

/// Liveness response.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    /// Always `ok` when the process can serve requests.
    pub status: String,
    pub service: String,
    pub version: String,
    /// The same value as the `X-Request-Id` response header.
    pub request_id: Option<String>,
}

/// State of one dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Up,
    Down,
}

/// One dependency's readiness.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct DependencyStatus {
    pub name: String,
    pub status: CheckStatus,
}

/// Readiness response.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ReadyResponse {
    /// `ready` when every dependency is up, otherwise `not_ready`.
    pub status: String,
    pub checks: Vec<DependencyStatus>,
    pub request_id: Option<String>,
}

/// Liveness: the process is running. It checks no dependencies.
#[utoipa::path(
    get,
    path = "/api/v1/health",
    tag = "system",
    responses((status = 200, description = "The API process is alive", body = HealthResponse))
)]
pub async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_owned(),
        service: SERVICE_NAME.to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        request_id: current_request_id().map(|id| id.to_string()),
    })
}

/// Readiness: every dependency the API needs is reachable. Failure reasons
/// are logged, not returned, so the response reveals nothing internal.
#[utoipa::path(
    get,
    path = "/api/v1/ready",
    tag = "system",
    responses(
        (status = 200, description = "All dependencies are reachable", body = ReadyResponse),
        (status = 503, description = "At least one dependency is down", body = ReadyResponse)
    )
)]
pub async fn ready(State(state): State<AppState>) -> (StatusCode, Json<ReadyResponse>) {
    let results = join_all(state.checks.iter().map(|check| {
        let check = check.clone();
        let timeout = state.check_timeout;
        async move {
            let status = match tokio::time::timeout(timeout, check.check()).await {
                Ok(Ok(())) => CheckStatus::Up,
                Ok(Err(err)) => {
                    tracing::warn!(dependency = check.name(), reason = %err, "dependency down");
                    CheckStatus::Down
                }
                Err(_) => {
                    tracing::warn!(dependency = check.name(), "dependency check timed out");
                    CheckStatus::Down
                }
            };
            DependencyStatus {
                name: check.name().to_owned(),
                status,
            }
        }
    }))
    .await;

    let all_up = results.iter().all(|r| r.status == CheckStatus::Up);
    let code = if all_up {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        code,
        Json(ReadyResponse {
            status: if all_up { "ready" } else { "not_ready" }.to_owned(),
            checks: results,
            request_id: current_request_id().map(|id| id.to_string()),
        }),
    )
}
