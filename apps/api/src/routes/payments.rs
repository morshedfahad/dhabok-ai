//! Buying credits (roadmap step 5, part B).
//!
//! 1. An owner starts an order (`POST …/payment-orders`); the API asks the
//!    provider for a payment page and returns its address.
//! 2. The payment is confirmed only by the provider itself:
//!    - Stripe: when the customer comes back, reading the order asks Stripe
//!      about its checkout session; a signed webhook does the same.
//!    - SSLCommerz: its browser callback and its IPN carry a `val_id`, which
//!      is checked with SSLCommerz's validation API.
//!
//!    In both, the confirmed amount and currency must match the order
//!    (checked again in the database), and credits are added once.
//!
//! The callbacks (`/api/v1/payments/callbacks/…`) come from the providers,
//! not from the site, so they skip the origin check and carry no session;
//! nothing they send is trusted without asking the provider.

use std::collections::HashMap;
use std::time::Duration;

use admin::payments::{OrderPage, PackInput, PackView, ProviderUpdate, ProviderView, Runtime};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use payments::sslcommerz::{Callbacks, SslCommerz};
use payments::stripe::Stripe;
use payments::{OrderRequest, Verdict};
use platform_core::ErrorCode;
use serde::{Deserialize, Serialize};
use tenancy::TenancyError;
use tenancy::payments::{OrderView, PurchaseOptions};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{AuthState, ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::routes::credits::PageQuery;
use crate::state::AppState;

/// A purchase to start.
#[derive(Debug, Deserialize, ToSchema)]
pub struct StartPurchase {
    pub pack_id: Uuid,
    /// `stripe` or `sslcommerz`.
    pub provider: String,
}

/// A started purchase: send the customer to `redirect_url`.
#[derive(Debug, Serialize, ToSchema)]
pub struct StartedPurchase {
    pub order: OrderView,
    pub redirect_url: String,
}

fn stripe(auth: &AuthState, secret_key: String) -> Stripe {
    Stripe {
        base: auth.pay_hosts.stripe.clone(),
        secret_key,
    }
}

fn sslcommerz(
    auth: &AuthState,
    sandbox: bool,
    store_id: String,
    store_password: String,
) -> SslCommerz {
    SslCommerz {
        base: if sandbox {
            auth.pay_hosts.sslcommerz_sandbox.clone()
        } else {
            auth.pay_hosts.sslcommerz_live.clone()
        },
        store_id,
        store_password,
    }
}

async fn provider_runtime(
    auth: &AuthState,
    kind: &str,
    only_enabled: bool,
) -> Result<Option<Runtime>, ApiError> {
    let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
    Ok(admin::payments::runtime(&mut conn, &auth.secrets, kind, only_enabled).await?)
}

/// Records a provider's confirmation: adds the credits if it matches the order.
async fn settle(auth: &AuthState, order_id: Uuid, verdict: Verdict) -> Result<(), ApiError> {
    let Verdict::Paid {
        reference,
        order_id: paid_for,
        minor,
        currency,
    } = verdict
    else {
        return Ok(());
    };
    if paid_for != order_id.to_string() {
        tracing::warn!(%order_id, "a payment confirmation was for another order");
        return Ok(());
    }
    let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
    let outcome =
        admin::payments::complete_order(&mut conn, order_id, &reference, minor, &currency).await?;
    match outcome.as_str() {
        "paid" => tracing::info!(%order_id, "payment completed; credits added"),
        "mismatch" => {
            tracing::error!(%order_id, "payment amount or currency did not match the order")
        }
        _ => {}
    }
    Ok(())
}

/// What can be bought, and whether the caller may buy. Needs `billing.read`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/billing/purchase-options", tag = "credits",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = PurchaseOptions), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn purchase_options(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<PurchaseOptions>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        tenancy::payments::options(&auth.pool, s.user.id, tenant_id).await?,
    ))
}

/// The organization's purchases, newest first. Needs `billing.read`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/payment-orders", tag = "credits",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = [OrderView]), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_orders(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<Vec<OrderView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        tenancy::payments::orders(&auth.pool, s.user.id, tenant_id).await?,
    ))
}

/// Start buying a credit pack. Needs `billing.manage`. Answers with the
/// provider's payment page; `service_unavailable` when the provider can't be
/// reached or refuses.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/payment-orders", tag = "credits",
    params(("tenant_id" = Uuid, Path)), request_body = StartPurchase,
    responses((status = 201, body = StartedPurchase), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope), (status = 503, body = platform_core::ErrorEnvelope)))]
pub async fn start_purchase(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Json(body): Json<StartPurchase>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let actor = s.user.id;
    enforce(
        auth,
        &[Limit {
            key: format!("purchase:{tenant_id}"),
            max: 20,
            window: Duration::from_secs(60 * 60),
        }],
    )
    .await?;
    let runtime = provider_runtime(auth, &body.provider, true)
        .await?
        .ok_or_else(|| ApiError::from(TenancyError::field("provider", "invalid")))?;
    let new =
        tenancy::payments::start_order(&auth.pool, actor, tenant_id, body.pack_id, &body.provider)
            .await?;
    let order = &new.order;
    let id = order.id.to_string();
    let minor = payments::money::to_minor(&order.amount)
        .ok_or_else(|| ApiError::new(ErrorCode::Internal))?;
    let description = format!("{} credits", order.credits);
    let request = OrderRequest {
        order_id: &id,
        minor,
        currency: &order.currency,
        description: &description,
        customer_name: &new.customer_name,
        customer_email: &new.customer_email,
    };
    let base = auth.public_url.trim_end_matches('/');
    let back = format!("{base}/orgs/{tenant_id}/credits/return?order={id}");
    let result = match runtime {
        Runtime::Stripe { secret_key, .. } => {
            stripe(auth, secret_key)
                .checkout(
                    &auth.pay_http,
                    &request,
                    &back,
                    &format!("{back}&cancelled=1"),
                )
                .await
        }
        Runtime::SslCommerz {
            sandbox,
            store_id,
            store_password,
        } => {
            let cb = format!("{base}/api/v1/payments/callbacks/sslcommerz/{id}");
            sslcommerz(auth, sandbox, store_id, store_password)
                .checkout(
                    &auth.pay_http,
                    &request,
                    &Callbacks {
                        success: format!("{cb}/success"),
                        fail: format!("{cb}/fail"),
                        cancel: format!("{cb}/cancel"),
                        ipn: format!("{base}/api/v1/payments/callbacks/sslcommerz/ipn"),
                    },
                )
                .await
        }
    };
    match result {
        Ok(checkout) => {
            tenancy::payments::set_reference(
                &auth.pool,
                actor,
                tenant_id,
                order.id,
                &checkout.reference,
            )
            .await?;
            Ok((
                StatusCode::CREATED,
                Json(StartedPurchase {
                    order: new.order,
                    redirect_url: checkout.redirect_url,
                }),
            )
                .into_response())
        }
        Err(e) => {
            tracing::error!(provider = %body.provider, error = %e, "starting a checkout failed");
            tenancy::payments::fail_order(&auth.pool, actor, tenant_id, order.id, e.code()).await?;
            Err(ApiError::new(ErrorCode::ServiceUnavailable)
                .with_details(serde_json::json!({ "reason": e.code() })))
        }
    }
}

/// One purchase. While it is pending, this also asks the provider whether it
/// has been paid (Stripe), so coming back from the payment page shows the
/// result. Needs `billing.read`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/payment-orders/{order_id}", tag = "credits",
    params(("tenant_id" = Uuid, Path), ("order_id" = Uuid, Path)),
    responses((status = 200, body = OrderView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn get_order(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, order_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<OrderView>, ApiError> {
    let auth = auth_state(&state)?;
    let (order, reference) =
        tenancy::payments::order(&auth.pool, s.user.id, tenant_id, order_id).await?;
    if (order.status != "pending" && order.status != "cancelled") || order.provider != "stripe" {
        return Ok(Json(order));
    }
    let Some(session_id) = reference else {
        return Ok(Json(order));
    };
    if let Some(Runtime::Stripe {
        sandbox,
        secret_key,
        ..
    }) = provider_runtime(auth, "stripe", false).await?
        && sandbox == order.sandbox
    {
        match stripe(auth, secret_key)
            .session(&auth.pay_http, &session_id)
            .await
        {
            Ok(verdict) => settle(auth, order_id, verdict).await?,
            Err(e) => tracing::warn!(error = %e, "checking a Stripe payment failed"),
        }
    }
    let (order, _) = tenancy::payments::order(&auth.pool, s.user.id, tenant_id, order_id).await?;
    Ok(Json(order))
}

/// Checks a `val_id` with SSLCommerz for an order and settles it. Returns
/// the order's organization (for the way back), if the order exists.
async fn check_sslcommerz(
    auth: &AuthState,
    order_id: Uuid,
    val_id: Option<&str>,
) -> Result<Option<Uuid>, ApiError> {
    let order = {
        let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
        admin::payments::callback_order(&mut conn, order_id).await?
    };
    let Some(order) = order.filter(|o| o.provider == "sslcommerz") else {
        return Ok(None);
    };
    if let (
        Some(val_id),
        Some(Runtime::SslCommerz {
            sandbox,
            store_id,
            store_password,
        }),
    ) = (val_id, provider_runtime(auth, "sslcommerz", false).await?)
        && sandbox == order.sandbox
        && order.status != "paid"
    {
        match sslcommerz(auth, sandbox, store_id, store_password)
            .validate(&auth.pay_http, val_id)
            .await
        {
            Ok(verdict) => settle(auth, order_id, verdict).await?,
            Err(e) => tracing::warn!(error = %e, "validating an SSLCommerz payment failed"),
        }
    }
    Ok(Some(order.tenant_id))
}

async fn callback_limit(auth: &AuthState, meta: &ClientMeta) -> Result<(), ApiError> {
    let ip = meta
        .ip
        .map_or_else(|| "unknown".to_owned(), |ip| ip.to_string());
    enforce(
        auth,
        &[Limit {
            key: format!("payment-callback:{ip}"),
            max: 120,
            window: Duration::from_secs(10 * 60),
        }],
    )
    .await
}

/// SSLCommerz sends the customer back here (a form POST) after paying,
/// failing or cancelling. The payment is checked with SSLCommerz; then the
/// customer goes on to the site's result page.
#[utoipa::path(post, path = "/api/v1/payments/callbacks/sslcommerz/{order_id}/{outcome}", tag = "credits",
    params(("order_id" = Uuid, Path), ("outcome" = String, Path, description = "`success`, `fail` or `cancel`")),
    responses((status = 303, description = "On to the result page"), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn sslcommerz_return(
    State(state): State<AppState>,
    meta: ClientMeta,
    Path((order_id, outcome)): Path<(Uuid, String)>,
    Form(form): Form<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    callback_limit(auth, &meta).await?;
    if !matches!(outcome.as_str(), "success" | "fail" | "cancel") {
        return Err(ApiError::new(ErrorCode::NotFound));
    }
    let tenant_id = check_sslcommerz(auth, order_id, form.get("val_id").map(String::as_str))
        .await?
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound))?;
    if outcome != "success" {
        let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
        let (status, failure) = if outcome == "cancel" {
            ("cancelled", "cancelled")
        } else {
            ("failed", "declined")
        };
        admin::payments::close_order(&mut conn, order_id, status, failure).await?;
    }
    let to = format!(
        "{}/orgs/{tenant_id}/credits/return?order={order_id}",
        auth.public_url.trim_end_matches('/')
    );
    Ok((StatusCode::SEE_OTHER, [(header::LOCATION, to)]).into_response())
}

/// SSLCommerz's server-to-server notice (IPN). Checked with SSLCommerz like
/// the customer's return.
#[utoipa::path(post, path = "/api/v1/payments/callbacks/sslcommerz/ipn", tag = "credits",
    responses((status = 200, description = "Received")))]
pub async fn sslcommerz_ipn(
    State(state): State<AppState>,
    meta: ClientMeta,
    Form(form): Form<HashMap<String, String>>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    callback_limit(auth, &meta).await?;
    if let Some(order_id) = form.get("tran_id").and_then(|t| Uuid::parse_str(t).ok()) {
        check_sslcommerz(auth, order_id, form.get("val_id").map(String::as_str)).await?;
    }
    Ok(StatusCode::OK)
}

/// Stripe's webhook. Only events signed with the saved signing secret are
/// read; a completed checkout settles its order.
#[utoipa::path(post, path = "/api/v1/payments/callbacks/stripe", tag = "credits",
    request_body(content = String, content_type = "application/json"),
    responses((status = 200, description = "Received"), (status = 400, body = platform_core::ErrorEnvelope)))]
pub async fn stripe_webhook(
    State(state): State<AppState>,
    meta: ClientMeta,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    callback_limit(auth, &meta).await?;
    let Some(Runtime::Stripe {
        sandbox,
        webhook_secret: Some(secret),
        ..
    }) = provider_runtime(auth, "stripe", false).await?
    else {
        return Err(ApiError::new(ErrorCode::NotFound));
    };
    let signature = headers
        .get("stripe-signature")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
    .unwrap_or(i64::MAX);
    let verdict = payments::stripe::verify_webhook(&body, signature, &secret, now)
        .map_err(|_| ApiError::new(ErrorCode::BadRequest))?;
    if let Verdict::Paid { order_id, .. } = &verdict
        && let Ok(id) = Uuid::parse_str(order_id)
    {
        let order = {
            let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
            admin::payments::callback_order(&mut conn, id).await?
        };
        if order.is_some_and(|o| o.provider == "stripe" && o.sandbox == sandbox) {
            settle(auth, id, verdict).await?;
        }
    }
    Ok(StatusCode::OK)
}

// ---------- Admin Portal ----------

/// The payment providers (credentials are never returned). Needs
/// `admin.billing.read`.
#[utoipa::path(get, path = "/api/v1/admin/billing/payment-providers", tag = "credits",
    responses((status = 200, body = [ProviderView]), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_providers(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<ProviderView>>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::payments::providers(&mut conn, &staff.access).await?,
    ))
}

/// Set up a payment provider. Needs `admin.billing.manage`.
#[utoipa::path(put, path = "/api/v1/admin/billing/payment-providers/{kind}", tag = "credits",
    params(("kind" = String, Path, description = "`stripe` or `sslcommerz`")), request_body = ProviderUpdate,
    responses((status = 200, body = ProviderView), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn admin_update_provider(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(kind): Path<String>,
    Json(body): Json<ProviderUpdate>,
) -> Result<Json<ProviderView>, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    let saved = admin::payments::update_provider(
        &mut tx,
        &staff.access,
        &auth.secrets,
        &kind,
        &body,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(saved))
}

/// The credit packs. Needs `admin.billing.read`.
#[utoipa::path(get, path = "/api/v1/admin/billing/credit-packs", tag = "credits",
    responses((status = 200, body = [PackView]), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_packs(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<PackView>>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::payments::packs(&mut conn, &staff.access).await?,
    ))
}

/// Add a credit pack. Needs `admin.billing.manage`.
#[utoipa::path(post, path = "/api/v1/admin/billing/credit-packs", tag = "credits", request_body = PackInput,
    responses((status = 201, body = PackView), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn admin_create_pack(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<PackInput>,
) -> Result<Response, ApiError> {
    let mut tx = auth_state(&state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)?;
    let pack =
        admin::payments::create_pack(&mut tx, &staff.access, &body, &request_meta(&meta)).await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(pack)).into_response())
}

/// Change a credit pack. Needs `admin.billing.manage`.
#[utoipa::path(put, path = "/api/v1/admin/billing/credit-packs/{pack_id}", tag = "credits",
    params(("pack_id" = Uuid, Path)), request_body = PackInput,
    responses((status = 200, body = PackView), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn admin_update_pack(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(pack_id): Path<Uuid>,
    Json(body): Json<PackInput>,
) -> Result<Json<PackView>, ApiError> {
    let mut tx = auth_state(&state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)?;
    let pack =
        admin::payments::update_pack(&mut tx, &staff.access, pack_id, &body, &request_meta(&meta))
            .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(pack))
}

/// Every purchase, newest first. Needs `admin.billing.read`.
#[utoipa::path(get, path = "/api/v1/admin/billing/payment-orders", tag = "credits",
    params(PageQuery),
    responses((status = 200, body = OrderPage), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_orders(
    State(state): State<AppState>,
    staff: Staff,
    Query(q): Query<PageQuery>,
) -> Result<Json<OrderPage>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::payments::orders(&mut conn, &staff.access, admin::paging(q.limit, q.offset)).await?,
    ))
}
