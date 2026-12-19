//! Dropshipping (module `shop`): connect a CJ Dropshipping account, search
//! its products and add them to the shop at the organization's price.
//! Needs `shop.manage`; CJ's key and tokens are sealed and never returned.

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::response::Response;
use platform_core::ErrorCode;
use serde::{Deserialize, Serialize};
use tenancy::dropship::{
    self as store, ForwardInput, Imported, SealedKeys, SupplierInput, SupplierView,
};
use tenancy::error::TenancyError;
use tenancy::shop::{self as shop_store, OrderView, ProductView, from_minor, to_minor};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AuthState, ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::dropship::{Cj, DropEnv, SHIP_FROM, fetch_picture, with_token};
use crate::error::ApiError;
use crate::routes::shop::{filled, image_key, picture_response, seal, stored_key, unavailable};
use crate::state::AppState;

fn provider(p: &str) -> Result<&'static str, ApiError> {
    match p {
        "cj" => Ok("cj"),
        _ => Err(ApiError::new(ErrorCode::NotFound)),
    }
}

fn env(auth: &AuthState) -> DropEnv<'_> {
    DropEnv {
        pool: &auth.pool,
        secrets: &auth.secrets,
        test_base: auth.store_test_base.as_deref(),
    }
}

fn client(auth: &AuthState) -> Result<Cj, ApiError> {
    Cj::new(auth.store_test_base.as_deref()).map_err(|_| unavailable("unavailable"))
}

async fn limit(auth: &AuthState, key: String, max: u32) -> Result<(), ApiError> {
    enforce(
        auth,
        &[Limit {
            key,
            max,
            window: Duration::from_secs(3600),
        }],
    )
    .await
}

/// Connect a CJ Dropshipping account (its API key, from CJ's My CJ →
/// Authorization → API) and set how prices are made: taka per US dollar
/// and the markup on cost plus shipping. The key is checked with CJ, sealed
/// and never returned; leave it empty to keep it. Needs `shop.manage`.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/shop/suppliers/{provider}", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("provider" = String, Path, description = "`cj`")),
    request_body = SupplierInput,
    responses((status = 200, body = SupplierView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope), (status = 503, body = platform_core::ErrorEnvelope)))]
pub async fn save_supplier(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    meta: ClientMeta,
    Path((tenant_id, provider_name)): Path<(Uuid, String)>,
    Json(body): Json<SupplierInput>,
) -> Result<Json<SupplierView>, ApiError> {
    let auth = auth_state(&state)?;
    let provider = provider(&provider_name)?;
    let mut keys = SealedKeys::default();
    if let Some(key) = filled(&body.api_key) {
        if !(8..=300).contains(&key.len()) {
            return Err(TenancyError::field("api_key", "invalid").into());
        }
        // Check rights before calling CJ.
        shop_store::page(&auth.pool, s.user.id, tenant_id)
            .await
            .and_then(|p| {
                if p.rights.manage {
                    Ok(())
                } else {
                    Err(TenancyError::Forbidden)
                }
            })?;
        limit(auth, format!("shop-supplier-key:{tenant_id}"), 20).await?;
        let (token, expires) = match client(auth)?.token(key).await {
            Ok(t) => t,
            Err("credentials_rejected") => {
                return Err(TenancyError::field("api_key", "rejected").into());
            }
            Err(code) => return Err(unavailable(code)),
        };
        let ctx = |what| store::secret_context(tenant_id, provider, what);
        keys.api_key = Some(seal(auth, key.as_bytes(), &ctx("key"))?);
        keys.token = Some((seal(auth, token.as_bytes(), &ctx("token"))?, expires));
    }
    Ok(Json(
        store::save_supplier(
            &auth.pool,
            s.user.id,
            tenant_id,
            provider,
            &body,
            keys,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// What to search for.
#[derive(Debug, Deserialize, IntoParams)]
pub struct SearchQuery {
    /// Words, e.g. `led strip`.
    pub q: String,
    /// 1, 2, …
    #[serde(default)]
    pub page: Option<u32>,
}

/// A product found at the supplier.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SupplierProduct {
    pub id: String,
    pub name: String,
    pub sku: String,
    /// Show it through `…/suppliers/{provider}/picture?url=`.
    pub image_url: Option<String>,
    /// US dollars, e.g. `"2.10"`.
    pub cost: Option<String>,
    pub stock: Option<i64>,
    /// Taka, before shipping (added when it's put in the shop).
    pub price_before_shipping: Option<String>,
}

/// A page of search results.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SupplierSearch {
    pub products: Vec<SupplierProduct>,
    pub page: u32,
    pub pages: u32,
}

/// Search the supplier's products. Needs `shop.manage`; `503` with the
/// reason when the supplier fails.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/shop/suppliers/{provider}/products", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("provider" = String, Path), SearchQuery),
    responses((status = 200, body = SupplierSearch), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope), (status = 503, body = platform_core::ErrorEnvelope)))]
pub async fn search(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, provider_name)): Path<(Uuid, String)>,
    Query(q): Query<SearchQuery>,
) -> Result<Json<SupplierSearch>, ApiError> {
    let auth = auth_state(&state)?;
    let provider = provider(&provider_name)?;
    let words = q.q.trim();
    if !(2..=100).contains(&words.chars().count()) {
        return Err(TenancyError::field("q", "invalid").into());
    }
    let page = q.page.unwrap_or(1).clamp(1, 1000);
    let access = store::supplier(&auth.pool, s.user.id, tenant_id, provider).await?;
    limit(auth, format!("shop-supplier-search:{tenant_id}"), 300).await?;
    let cj = client(auth)?;
    let (found, pages) = with_token!(env(auth), &cj, &access, |t| cj.search(&t, words, page))
        .map_err(unavailable)?;
    Ok(Json(SupplierSearch {
        products: found
            .into_iter()
            .map(|f| SupplierProduct {
                price_before_shipping: f.cost_cents.map(|c| from_minor(access.price(c, 0))),
                cost: f.cost_cents.map(store::dollars),
                id: f.id,
                name: f.name,
                sku: f.sku,
                image_url: f.image,
                stock: f.stock,
            })
            .collect(),
        page,
        pages,
    }))
}

/// A supplier's product to put in the shop.
#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct ImportRequest {
    pub supplier_product_id: String,
    /// Which variant; the first when left out.
    #[serde(default)]
    pub supplier_variant_id: Option<String>,
    /// Taka; worked out from cost, shipping, rate and markup when left out.
    #[serde(default)]
    pub price: Option<String>,
}

/// Put a supplier's product in the shop: name, description, picture and
/// the cheapest shipping to the buyers' country, at the organization's
/// price. Needs `shop.manage`; `409 already_added`; `503` with the reason
/// (`no_shipping`, …) when the supplier fails.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/shop/suppliers/{provider}/import", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("provider" = String, Path)),
    request_body = ImportRequest,
    responses((status = 200, body = ProductView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope),
              (status = 503, body = platform_core::ErrorEnvelope)))]
pub async fn import(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    meta: ClientMeta,
    Path((tenant_id, provider_name)): Path<(Uuid, String)>,
    Json(body): Json<ImportRequest>,
) -> Result<Json<ProductView>, ApiError> {
    let auth = auth_state(&state)?;
    let provider = provider(&provider_name)?;
    let actor = s.user.id;
    let pid = body.supplier_product_id.trim();
    if pid.is_empty() || pid.len() > 100 {
        return Err(TenancyError::field("supplier_product_id", "invalid").into());
    }
    let price = match filled(&body.price) {
        Some(p) => Some(to_minor(p, false).ok_or_else(|| TenancyError::field("price", "invalid"))?),
        None => None,
    };
    let access = store::supplier(&auth.pool, actor, tenant_id, provider).await?;
    if !access.enabled {
        return Err(TenancyError::Conflict("supplier_off").into());
    }
    limit(auth, format!("shop-supplier-import:{tenant_id}"), 100).await?;
    let cj = client(auth)?;
    let detail = with_token!(env(auth), &cj, &access, |t| cj.product(&t, pid))
        .map_err(unavailable)?
        .ok_or(TenancyError::NotFound)?;
    let variant = match filled(&body.supplier_variant_id) {
        Some(v) => detail.variants.iter().find(|x| x.id == v),
        None => detail.variants.first(),
    }
    .ok_or_else(|| TenancyError::field("supplier_variant_id", "invalid"))?
    .clone();
    let freight = with_token!(env(auth), &cj, &access, |t| cj.freight(
        &t,
        SHIP_FROM,
        &access.ship_to,
        &variant.id
    ))
    .map_err(unavailable)?;
    let item = Imported {
        supplier_product_id: detail.id.clone(),
        supplier_variant_id: variant.id.clone(),
        name: detail.name.clone(),
        description: detail.description.clone(),
        variant_name: variant.name.clone(),
        cost_cents: variant.cost_cents,
        shipping_cents: freight.cents,
        ship_from: SHIP_FROM.to_owned(),
        logistic_name: freight.name,
        shipping_days: freight.days,
        supplier_stock: variant.stock,
    };
    let price = price.unwrap_or_else(|| access.price(item.cost_cents, item.shipping_cents));
    let mut view = store::import(
        &auth.pool,
        actor,
        tenant_id,
        provider,
        &item,
        price,
        &meta.request_meta(),
    )
    .await?;
    // The picture is a nice-to-have: the product stays without it.
    if let Some(address) = variant.image.or(detail.image) {
        match save_picture(auth, actor, tenant_id, view.id, &address).await {
            Ok(()) => view.has_image = true,
            Err(code) => tracing::info!(code, "a supplier picture wasn't saved"),
        }
    }
    Ok(Json(view))
}

async fn save_picture(
    auth: &AuthState,
    actor: Uuid,
    tenant_id: Uuid,
    product_id: Uuid,
    address: &str,
) -> Result<(), &'static str> {
    let (bytes, kind) = fetch_picture(address, auth.store_test_base.is_some()).await?;
    let key = image_key(tenant_id, Uuid::now_v7()).map_err(|_| "storage")?;
    auth.storage
        .put(&key, bytes, kind)
        .await
        .map_err(|_| "storage")?;
    match shop_store::set_image(
        &auth.pool,
        actor,
        tenant_id,
        product_id,
        (key.as_str(), kind),
    )
    .await
    {
        Ok(old) => {
            if let Some(old) = old.and_then(|k| stored_key(tenant_id, &k)) {
                let _ = auth.storage.delete(&old).await;
            }
            Ok(())
        }
        Err(_) => {
            let _ = auth.storage.delete(&key).await;
            Err("storage")
        }
    }
}

/// Which picture.
#[derive(Debug, Deserialize, IntoParams)]
pub struct PictureQuery {
    /// A picture address from a search result (CJ's own hosts only).
    pub url: String,
}

/// A supplier's product picture, fetched for the search results (the page
/// shows pictures from its own site only). Needs `shop.manage`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/shop/suppliers/{provider}/picture", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("provider" = String, Path), PictureQuery),
    responses((status = 200, description = "The picture"), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn picture(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, provider_name)): Path<(Uuid, String)>,
    Query(q): Query<PictureQuery>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let provider = provider(&provider_name)?;
    store::supplier(&auth.pool, s.user.id, tenant_id, provider).await?;
    limit(auth, format!("shop-supplier-picture:{}", s.user.id), 2000).await?;
    let (bytes, kind) = fetch_picture(&q.url, auth.store_test_base.is_some())
        .await
        .map_err(|_| ApiError::new(ErrorCode::NotFound))?;
    Ok(picture_response(bytes, kind, false))
}

/// Send an order's supplied products to the supplier, to be packed and
/// shipped to the buyer (the shop's address is free text, so the city and
/// optionally province and postcode are given). The order is created at
/// CJ unpaid: pay for it in your CJ account and CJ ships it; tracking comes
/// back here. Allowed once it is paid, or for cash on delivery. Needs
/// `shop.manage`; `409` (`not_paid`, `already_sent`, `nothing_to_send`,
/// `order_closed`); `503` with the reason when CJ refuses.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/shop/orders/{order_id}/supplier/{provider}", tag = "shop",
    params(("tenant_id" = Uuid, Path), ("order_id" = Uuid, Path), ("provider" = String, Path)),
    request_body = ForwardInput,
    responses((status = 200, body = OrderView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope),
              (status = 503, body = platform_core::ErrorEnvelope)))]
pub async fn send_order(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    meta: ClientMeta,
    Path((tenant_id, order_id, provider_name)): Path<(Uuid, Uuid, String)>,
    Json(body): Json<ForwardInput>,
) -> Result<Json<OrderView>, ApiError> {
    let auth = auth_state(&state)?;
    let provider = provider(&provider_name)?;
    limit(auth, format!("shop-supplier-order:{tenant_id}"), 200).await?;
    let plan = store::start_forward(
        &auth.pool,
        s.user.id,
        tenant_id,
        order_id,
        provider,
        &body,
        &meta.request_meta(),
    )
    .await?;
    crate::dropship::forward(env(auth), &plan)
        .await
        .map_err(unavailable)?;
    Ok(Json(
        shop_store::order(&auth.pool, s.user.id, tenant_id, order_id).await?,
    ))
}
