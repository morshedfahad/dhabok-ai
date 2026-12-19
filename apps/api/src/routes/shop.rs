//! Shop (module `shop`): products, settings and orders for the
//! organization; the public storefront and order page for buyers; and the
//! payment providers' callbacks.
//!
//! Online payments go to the organization's own SSLCommerz store or bKash
//! merchant account. Nothing a callback carries is trusted: the payment is
//! checked with the provider (SSLCommerz's validation API, bKash's
//! execute), and the confirmed amount must match the order's total.

use std::collections::HashMap;
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use infrastructure::storage::ObjectKey;
use payments::bkash::{self, Bkash};
use payments::sslcommerz::{Callbacks, Goods, SslCommerz};
use payments::{OrderRequest, Verdict};
use platform_core::ErrorCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tenancy::error::TenancyError;
use tenancy::shop::{
    self as store, BuyerOrder, ConnectionInput, ConnectionView, OrderUpdate, OrderView,
    PaymentSetup, PlaceOrder, PlacedOrder, ProductInput, ProductView, SealedSecrets, ShopPage,
    ShopUpdate, ShopView, Storefront,
};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{AuthState, ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::state::AppState;

/// Largest product picture.
pub const IMAGE_MAX: usize = 5 * 1024 * 1024;
/// The body limit of the picture upload route.
pub const IMAGE_BODY_MAX: usize = IMAGE_MAX + 1024;

pub(crate) fn unavailable(reason: &str) -> ApiError {
    ApiError::new(ErrorCode::ServiceUnavailable).with_details(json!({ "reason": reason }))
}

pub(crate) fn image_key(tenant_id: Uuid, image_id: Uuid) -> Result<ObjectKey, ApiError> {
    ObjectKey::tenant(tenant_id, "shop-products", image_id).map_err(|e| ApiError::internal(&e))
}

/// The storage key of a saved picture (its id is the last part).
pub(crate) fn stored_key(tenant_id: Uuid, key: &str) -> Option<ObjectKey> {
    let id = key
        .rsplit('/')
        .next()
        .and_then(|s| Uuid::parse_str(s).ok())?;
    ObjectKey::tenant(tenant_id, "shop-products", id).ok()
}

pub(crate) fn picture_response(bytes: Bytes, content_type: &str, public: bool) -> Response {
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    if let Ok(v) = HeaderValue::from_str(content_type) {
        h.insert(header::CONTENT_TYPE, v);
    }
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(if public {
            "public, max-age=300"
        } else {
            "private, max-age=300"
        }),
    );
    res
}

async fn read_picture(auth: &AuthState, tenant_id: Uuid, key: &str) -> Result<Bytes, ApiError> {
    let key = stored_key(tenant_id, key).ok_or(TenancyError::NotFound)?;
    auth.storage
        .get(&key)
        .await
        .map_err(|_| unavailable("storage"))
}

// ---------- the organization ----------

/// The Shop page. Needs `shop.read`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/shop", tag = "shop",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = ShopPage), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn page(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<ShopPage>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(store::page(&auth.pool, s.user.id, tenant_id).await?))
}

pub(crate) fn filled(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

pub(crate) fn seal(auth: &AuthState, text: &[u8], context: &str) -> Result<Vec<u8>, ApiError> {
    auth.secrets
        .seal(text, context)
        .map_err(|e| ApiError::internal(&e))
}

/// Save the shop's settings (the first save sets the shop up). Payment
/// secrets are sealed and never returned; leave them empty to keep the
/// saved ones. bKash's app secret, username and password change together.
/// Needs `shop.manage`.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/shop", tag = "shop",
    params(("tenant_id" = Uuid, Path)), request_body = ShopUpdate,
    responses((status = 200, body = ShopView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    meta: ClientMeta,
    Path(tenant_id): Path<Uuid>,
    Json(body): Json<ShopUpdate>,
) -> Result<Json<ShopView>, ApiError> {
    let auth = auth_state(&state)?;

    let mut secrets = SealedSecrets::default();
    if let Some(password) = filled(&body.sslcommerz_store_password) {
        if password.len() > 200 {
            return Err(TenancyError::field("sslcommerz_store_password", "invalid").into());
        }
        secrets.sslcommerz = Some(seal(
            auth,
            password.as_bytes(),
            &store::secret_context(tenant_id, "sslcommerz"),
        )?);
    }
    let parts = [
        filled(&body.bkash_app_secret),
        filled(&body.bkash_username),
        filled(&body.bkash_password),
    ];
    if parts.iter().any(Option::is_some) {
        let [Some(app_secret), Some(username), Some(password)] = parts else {
            return Err(TenancyError::field("bkash_app_secret", "all_three").into());
        };
        if [app_secret, username, password]
            .iter()
            .any(|v| v.len() > 200)
        {
            return Err(TenancyError::field("bkash_app_secret", "invalid").into());
        }
        let text = serde_json::to_vec(&bkash::Secrets {
            app_secret: app_secret.to_owned(),
            username: username.to_owned(),
            password: password.to_owned(),
        })
        .map_err(|e| ApiError::internal(&e))?;
        secrets.bkash = Some(seal(
            auth,
            &text,
            &store::secret_context(tenant_id, "bkash"),
        )?);
    }
    Ok(Json(
        store::update(
            &auth.pool,
            s.user.id,
            tenant_id,
            &body,
            &secrets,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Add a product. Needs `shop.manage`.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/shop/products", tag = "shop",
    params(("tenant_id" = Uuid, Path)), request_body = ProductInput,
    responses((status = 201, body = ProductView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn create_product(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Json(body): Json<ProductInput>,
) -> Result<(StatusCode, Json<ProductView>), ApiError> {
    let auth = auth_state(&state)?;
    let p = store::create_product(&auth.pool, s.user.id, tenant_id, &body).await?;
    Ok((StatusCode::CREATED, Json(p)))
}

/// Change a product. Needs `shop.manage`.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/shop/products/{product_id}", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("product_id" = Uuid, Path)), request_body = ProductInput,
    responses((status = 200, body = ProductView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_product(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, product_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<ProductInput>,
) -> Result<Json<ProductView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        store::update_product(&auth.pool, s.user.id, tenant_id, product_id, &body).await?,
    ))
}

/// Remove a product (orders keep their copy). Needs `shop.manage`.
#[utoipa::path(delete, path = "/api/v1/tenants/{tenant_id}/shop/products/{product_id}", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("product_id" = Uuid, Path)),
    responses((status = 204, description = "Removed"), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn delete_product(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, product_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    if let Some(key) = store::delete_product(&auth.pool, s.user.id, tenant_id, product_id).await?
        && let Some(key) = stored_key(tenant_id, &key)
    {
        let _ = auth.storage.delete(&key).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Set a product's picture (PNG or JPEG, up to 5 MB; the picture is the
/// body). Needs `shop.manage`.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/shop/products/{product_id}/image", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("product_id" = Uuid, Path)),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 204, description = "Saved"), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn upload_image(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, product_id)): Path<(Uuid, Uuid)>,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    let actor = s.user.id;
    enforce(
        auth,
        &[Limit {
            key: format!("shop-image:{actor}"),
            max: 120,
            window: Duration::from_secs(3600),
        }],
    )
    .await?;
    let Some(content_type) = crate::routes::social::picture_type(&body) else {
        return Err(TenancyError::field("file", "not_a_picture").into());
    };
    if body.len() > IMAGE_MAX {
        return Err(TenancyError::field("file", "too_large").into());
    }
    let key = image_key(tenant_id, Uuid::now_v7())?;
    auth.storage
        .put(&key, body, content_type)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "storing a product picture failed");
            unavailable("storage")
        })?;
    match store::set_image(
        &auth.pool,
        actor,
        tenant_id,
        product_id,
        (key.as_str(), content_type),
    )
    .await
    {
        Ok(old) => {
            if let Some(old) = old.and_then(|k| stored_key(tenant_id, &k)) {
                let _ = auth.storage.delete(&old).await;
            }
            Ok(StatusCode::NO_CONTENT)
        }
        Err(e) => {
            let _ = auth.storage.delete(&key).await;
            Err(e.into())
        }
    }
}

/// A product's picture, for members.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/shop/products/{product_id}/image", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("product_id" = Uuid, Path)),
    responses((status = 200, description = "The picture"), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn image(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, product_id)): Path<(Uuid, Uuid)>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let (key, content_type) = store::image(&auth.pool, s.user.id, tenant_id, product_id).await?;
    let bytes = read_picture(auth, tenant_id, &key).await?;
    Ok(picture_response(bytes, &content_type, false))
}

/// The organization's orders.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderList {
    pub orders: Vec<OrderView>,
}

/// Orders, latest first (the last 200). Needs `shop.read`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/shop/orders", tag = "shop",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = OrderList), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn orders(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<OrderList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(OrderList {
        orders: store::orders(&auth.pool, s.user.id, tenant_id).await?,
    }))
}

/// Move an order along (`confirmed`, `shipped`, `delivered`, `cancelled`;
/// cancelling puts counted stock back), or mark cash on delivery as
/// received. Needs `shop.orders`.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/shop/orders/{order_id}", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("order_id" = Uuid, Path)), request_body = OrderUpdate,
    responses((status = 200, body = OrderView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_order(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    meta: ClientMeta,
    Path((tenant_id, order_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<OrderUpdate>,
) -> Result<Json<OrderView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        store::update_order(
            &auth.pool,
            s.user.id,
            tenant_id,
            order_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

// ---------- Shopify and WooCommerce ----------

fn store_provider(provider: &str) -> Result<&'static str, ApiError> {
    match provider {
        "shopify" => Ok("shopify"),
        "woocommerce" => Ok("woocommerce"),
        _ => Err(ApiError::new(ErrorCode::NotFound)),
    }
}

/// Connect a Shopify store (`name.myshopify.com` and a custom app's Admin
/// API access token with `read_products`) or a WooCommerce store (its https
/// address and a read-only REST API key and secret). Products are read
/// every 30 minutes; nothing is written to the store. The secret is sealed
/// and never returned; leave it empty to keep it. Needs `shop.manage`.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/shop/connections/{provider}", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("provider" = String, Path, description = "`shopify` or `woocommerce`")),
    request_body = ConnectionInput,
    responses((status = 200, body = ConnectionView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn save_connection(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    meta: ClientMeta,
    Path((tenant_id, provider)): Path<(Uuid, String)>,
    Json(body): Json<ConnectionInput>,
) -> Result<Json<ConnectionView>, ApiError> {
    let auth = auth_state(&state)?;
    let provider = store_provider(&provider)?;
    let address =
        crate::shop_sync::normalize(provider, &body.store_url, auth.store_test_base.is_some())
            .map_err(|_| TenancyError::field("store_url", "invalid"))?;
    let sealed = match filled(&body.secret) {
        Some(secret) if secret.len() > 300 => {
            return Err(TenancyError::field("secret", "invalid").into());
        }
        Some(secret) => Some(seal(
            auth,
            secret.as_bytes(),
            &crate::shop_sync::secret_context(tenant_id, provider),
        )?),
        None => None,
    };
    Ok(Json(
        store::save_connection(
            &auth.pool,
            s.user.id,
            tenant_id,
            provider,
            &address,
            &body,
            sealed,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// How a sync went.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SyncResult {
    /// Products read from the store and kept.
    pub products: usize,
}

/// Read the store's products now. Needs `shop.manage`; `503` with the
/// reason (`credentials_rejected`, `unreachable`, `blocked_address`, …)
/// when it fails.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/shop/connections/{provider}/sync", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("provider" = String, Path)),
    responses((status = 200, body = SyncResult), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope),
              (status = 503, body = platform_core::ErrorEnvelope)))]
pub async fn sync_now(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, provider)): Path<(Uuid, String)>,
) -> Result<Json<SyncResult>, ApiError> {
    let auth = auth_state(&state)?;
    let provider = store_provider(&provider)?;
    enforce(
        auth,
        &[Limit {
            key: format!("shop-sync:{tenant_id}"),
            max: 12,
            window: Duration::from_secs(3600),
        }],
    )
    .await?;
    let target = store::sync_target(&auth.pool, s.user.id, tenant_id, provider).await?;
    let env = crate::shop_sync::SyncEnv {
        pool: &auth.pool,
        secrets: &auth.secrets,
        test_base: auth.store_test_base.as_deref(),
    };
    match crate::shop_sync::sync_one(env, &target).await {
        Ok(products) => Ok(Json(SyncResult { products })),
        Err(code) => Err(unavailable(&code)),
    }
}

// ---------- buyers (no session) ----------

fn ip_of(meta: &ClientMeta) -> String {
    meta.ip
        .map_or_else(|| "unknown".to_owned(), |ip| ip.to_string())
}

/// A shop's storefront: its products and how buyers can pay. No session.
#[utoipa::path(get, path = "/api/v1/public/shops/{key}", tag = "shop",
    params(("key" = String, Path)),
    responses((status = 200, body = Storefront), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn storefront(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<Storefront>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(store::storefront(&auth.pool, &key).await?))
}

/// A storefront product's picture. No session.
#[utoipa::path(get, path = "/api/v1/public/shops/{key}/products/{product_id}/image", tag = "shop",
    params(("key" = String, Path), ("product_id" = Uuid, Path)),
    responses((status = 200, description = "The picture"), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn public_image(
    State(state): State<AppState>,
    Path((key, product_id)): Path<(String, Uuid)>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let (stored, content_type) = store::public_image(&auth.pool, &key, product_id).await?;
    let tenant_id = tenant_of_key(&stored).ok_or(TenancyError::NotFound)?;
    let bytes = read_picture(auth, tenant_id, &stored).await?;
    Ok(picture_response(bytes, &content_type, true))
}

/// The organization in a stored key (`tenants/<id>/…`).
fn tenant_of_key(key: &str) -> Option<Uuid> {
    key.strip_prefix("tenants/")
        .and_then(|rest| rest.split('/').next())
        .and_then(|id| Uuid::parse_str(id).ok())
}

/// Place an order on a storefront. Counted stock is taken at once; online
/// payments start with `POST /api/v1/public/shop-orders/{token}/pay`. No
/// session.
#[utoipa::path(post, path = "/api/v1/public/shops/{key}/orders", tag = "shop",
    params(("key" = String, Path)), request_body = PlaceOrder,
    responses((status = 201, body = PlacedOrder), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn place_order(
    State(state): State<AppState>,
    meta: ClientMeta,
    Path(key): Path<String>,
    Json(body): Json<PlaceOrder>,
) -> Result<(StatusCode, Json<PlacedOrder>), ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("shop-order:{}", ip_of(&meta)),
            max: 20,
            window: Duration::from_secs(3600),
        }],
    )
    .await?;
    let placed = store::place_order(&auth.pool, &key, &body).await?;
    Ok((StatusCode::CREATED, Json(placed)))
}

/// An order, from the buyer's private link. No session.
#[utoipa::path(get, path = "/api/v1/public/shop-orders/{token}", tag = "shop",
    params(("token" = String, Path)),
    responses((status = 200, body = BuyerOrder), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn buyer_order(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<BuyerOrder>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(store::buyer_order(&auth.pool, &token).await?))
}

/// Where to send the buyer to pay.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PaymentStart {
    pub redirect_url: String,
}

fn sslcommerz(auth: &AuthState, setup: &PaymentSetup) -> Option<SslCommerz> {
    let (store_id, sandbox, sealed) = setup.sslcommerz.as_ref()?;
    let password = auth
        .secrets
        .open(
            sealed,
            &store::secret_context(setup.tenant_id, "sslcommerz"),
        )
        .ok()
        .and_then(|b| String::from_utf8(b).ok())?;
    Some(SslCommerz {
        base: if *sandbox {
            auth.pay_hosts.sslcommerz_sandbox.clone()
        } else {
            auth.pay_hosts.sslcommerz_live.clone()
        },
        store_id: store_id.clone(),
        store_password: password,
    })
}

fn bkash_of(auth: &AuthState, setup: &PaymentSetup) -> Option<Bkash> {
    let (app_key, sandbox, sealed) = setup.bkash.as_ref()?;
    let s: bkash::Secrets = auth
        .secrets
        .open(sealed, &store::secret_context(setup.tenant_id, "bkash"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())?;
    Some(Bkash {
        base: if *sandbox {
            auth.pay_hosts.bkash_sandbox.clone()
        } else {
            auth.pay_hosts.bkash_live.clone()
        },
        app_key: app_key.clone(),
        app_secret: s.app_secret,
        username: s.username,
        password: s.password,
    })
}

fn buyer_page(auth: &AuthState, setup: &PaymentSetup, outcome: &str) -> String {
    format!(
        "{}/shop/{}/orders/{}?payment={outcome}",
        auth.public_url.trim_end_matches('/'),
        setup.shop_key,
        setup.buyer_token
    )
}

/// Start paying an order online (SSLCommerz or bKash, as chosen). Returns
/// the provider's payment page. A failed payment may be tried again. No
/// session.
#[utoipa::path(post, path = "/api/v1/public/shop-orders/{token}/pay", tag = "shop",
    params(("token" = String, Path)),
    responses((status = 200, body = PaymentStart), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope),
              (status = 503, body = platform_core::ErrorEnvelope)))]
pub async fn pay(
    State(state): State<AppState>,
    meta: ClientMeta,
    Path(token): Path<String>,
) -> Result<Json<PaymentStart>, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("shop-pay:{}", ip_of(&meta)),
            max: 30,
            window: Duration::from_secs(3600),
        }],
    )
    .await?;
    let setup = store::payment_setup(&auth.pool, None, Some(&token)).await?;
    if setup.payment_status == "paid" {
        return Err(TenancyError::Conflict("already_paid").into());
    }
    if setup.status == "cancelled" || setup.method == "cod" {
        return Err(TenancyError::Conflict("not_payable").into());
    }
    let base = auth.public_url.trim_end_matches('/');
    let id = setup.order_id.to_string();
    let callbacks = format!("{base}/api/v1/payments/callbacks/shop/{id}");
    let started = match setup.method.as_str() {
        "sslcommerz" => {
            let Some(client) = sslcommerz(auth, &setup) else {
                return Err(TenancyError::Conflict("not_payable").into());
            };
            let description = format!("{} order #{}", setup.shop_name, setup.number);
            let email = setup
                .buyer_email
                .clone()
                .unwrap_or_else(|| "buyer@example.com".to_owned());
            client
                .checkout_for(
                    &auth.pay_http,
                    &OrderRequest {
                        order_id: &id,
                        minor: setup.total_minor,
                        currency: "BDT",
                        description: &description,
                        customer_name: &setup.buyer_name,
                        customer_email: &email,
                    },
                    &Callbacks {
                        success: format!("{callbacks}/sslcommerz/success"),
                        fail: format!("{callbacks}/sslcommerz/fail"),
                        cancel: format!("{callbacks}/sslcommerz/cancel"),
                        ipn: format!("{callbacks}/sslcommerz-ipn"),
                    },
                    &Goods {
                        category: "Shop",
                        profile: "physical-goods",
                        shipping: "Courier",
                        items: setup.items.max(1),
                        address: &setup.address,
                        city: "Bangladesh",
                        phone: &setup.buyer_phone,
                    },
                )
                .await
        }
        "bkash" => {
            let Some(client) = bkash_of(auth, &setup) else {
                return Err(TenancyError::Conflict("not_payable").into());
            };
            client
                .create(
                    &auth.pay_http,
                    &id,
                    setup.total_minor,
                    &setup.buyer_phone,
                    &format!("{callbacks}/bkash"),
                )
                .await
        }
        _ => return Err(TenancyError::Conflict("not_payable").into()),
    };
    match started {
        Ok(checkout) => {
            store::set_session(
                &auth.pool,
                setup.tenant_id,
                setup.order_id,
                &checkout.reference,
            )
            .await?;
            Ok(Json(PaymentStart {
                redirect_url: checkout.redirect_url,
            }))
        }
        Err(e) => {
            tracing::warn!(method = %setup.method, error = %e, "starting a shop payment failed");
            Err(unavailable(e.code()))
        }
    }
}

// ---------- provider callbacks ----------

async fn callback_limit(auth: &AuthState, meta: &ClientMeta) -> Result<(), ApiError> {
    enforce(
        auth,
        &[Limit {
            key: format!("shop-callback:{}", ip_of(meta)),
            max: 120,
            window: Duration::from_secs(10 * 60),
        }],
    )
    .await
}

/// Records what the provider confirmed; returns whether the order is paid.
async fn record(
    auth: &AuthState,
    setup: &PaymentSetup,
    verdict: Verdict,
) -> Result<bool, ApiError> {
    match verdict {
        Verdict::Paid {
            reference,
            order_id,
            minor,
            currency,
        } if order_id == setup.order_id.to_string() => Ok(store::settle(
            &auth.pool,
            setup.tenant_id,
            setup.order_id,
            &reference,
            minor,
            &currency,
        )
        .await?),
        Verdict::Paid { .. } => {
            tracing::warn!(order = %setup.order_id, "a shop payment was for another order");
            Ok(false)
        }
        Verdict::NotPaid => Ok(false),
    }
}

async fn check_sslcommerz(
    auth: &AuthState,
    setup: &PaymentSetup,
    val_id: Option<&str>,
) -> Result<bool, ApiError> {
    if setup.payment_status == "paid" {
        return Ok(true);
    }
    let (Some(val_id), Some(client)) = (val_id, sslcommerz(auth, setup)) else {
        return Ok(false);
    };
    match client.validate(&auth.pay_http, val_id).await {
        Ok(verdict) => record(auth, setup, verdict).await,
        Err(e) => {
            tracing::warn!(error = %e, "validating a shop SSLCommerz payment failed");
            Ok(false)
        }
    }
}

/// SSLCommerz sends the buyer back here (a form POST). The payment is
/// checked with SSLCommerz; then the buyer goes on to their order page.
#[utoipa::path(post, path = "/api/v1/payments/callbacks/shop/{order_id}/sslcommerz/{outcome}", tag = "shop",
    params(("order_id" = Uuid, Path), ("outcome" = String, Path, description = "`success`, `fail` or `cancel`")),
    responses((status = 303, description = "On to the order page"), (status = 404, body = platform_core::ErrorEnvelope)))]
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
    let setup = store::payment_setup(&auth.pool, Some(order_id), None).await?;
    let paid = check_sslcommerz(auth, &setup, form.get("val_id").map(String::as_str)).await?;
    if !paid && outcome != "success" {
        store::payment_failed(&auth.pool, setup.tenant_id, order_id).await?;
    }
    let to = buyer_page(auth, &setup, if paid { "paid" } else { "failed" });
    Ok((StatusCode::SEE_OTHER, [(header::LOCATION, to)]).into_response())
}

/// SSLCommerz's server-to-server notice for a shop order. Checked with
/// SSLCommerz like the buyer's return.
#[utoipa::path(post, path = "/api/v1/payments/callbacks/shop/{order_id}/sslcommerz-ipn", tag = "shop",
    params(("order_id" = Uuid, Path)),
    responses((status = 200, description = "Received")))]
pub async fn sslcommerz_ipn(
    State(state): State<AppState>,
    meta: ClientMeta,
    Path(order_id): Path<Uuid>,
    Form(form): Form<HashMap<String, String>>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    callback_limit(auth, &meta).await?;
    if let Ok(setup) = store::payment_setup(&auth.pool, Some(order_id), None).await {
        check_sslcommerz(auth, &setup, form.get("val_id").map(String::as_str)).await?;
    }
    Ok(StatusCode::OK)
}

/// What bKash adds to its callback.
#[derive(Debug, Deserialize, ToSchema)]
pub struct BkashBack {
    #[serde(rename = "paymentID", default)]
    pub payment_id: String,
    /// `success`, `failure` or `cancel`.
    #[serde(default)]
    pub status: String,
}

/// bKash sends the buyer back here. A successful approval is executed with
/// bKash (which confirms the amount); then the buyer goes on to their
/// order page.
#[utoipa::path(get, path = "/api/v1/payments/callbacks/shop/{order_id}/bkash", tag = "shop",
    params(("order_id" = Uuid, Path), ("paymentID" = String, Query), ("status" = String, Query)),
    responses((status = 303, description = "On to the order page"), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn bkash_return(
    State(state): State<AppState>,
    meta: ClientMeta,
    Path(order_id): Path<Uuid>,
    Query(back): Query<BkashBack>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    callback_limit(auth, &meta).await?;
    let setup = store::payment_setup(&auth.pool, Some(order_id), None).await?;
    let mut paid = setup.payment_status == "paid";
    // Only the payment this order started counts.
    let ours = setup.session.as_deref() == Some(back.payment_id.as_str());
    if !paid
        && ours
        && back.status == "success"
        && let Some(client) = bkash_of(auth, &setup)
    {
        match client.execute(&auth.pay_http, &back.payment_id).await {
            Ok(verdict) => paid = record(auth, &setup, verdict).await?,
            Err(e) => tracing::warn!(error = %e, "executing a bKash payment failed"),
        }
    }
    if !paid && ours {
        store::payment_failed(&auth.pool, setup.tenant_id, order_id).await?;
    }
    let to = buyer_page(auth, &setup, if paid { "paid" } else { "failed" });
    Ok((StatusCode::SEE_OTHER, [(header::LOCATION, to)]).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        let t = Uuid::now_v7();
        let i = Uuid::now_v7();
        let key = image_key(t, i).unwrap_or_else(|_| panic!("key"));
        assert_eq!(tenant_of_key(key.as_str()), Some(t));
        assert_eq!(
            stored_key(t, key.as_str()).map(|k| k.to_string()),
            Some(key.to_string())
        );
        assert!(stored_key(t, "nonsense").is_none());
    }
}
