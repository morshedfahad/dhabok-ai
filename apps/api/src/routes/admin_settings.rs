//! Admin-managed settings and email templates under `/api/v1/admin`.
//!
//! Same guard as the rest of the admin module ([`Staff`]): staff role,
//! two-step verified session, then `admin.settings.read` to look and
//! `admin.settings.manage` to change. Changes are audited.

use std::time::Duration;

use admin::branding::{BrandColorsInput, BrandingView};
use admin::languages::LanguageView;
use admin::settings::{EmailUpdate, PasswordChange, SettingsView, TestEmailResult};
use admin::templates::{TemplateDetail, TemplateDraft, TemplatePreview, TemplateSummary};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse as _, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::{ClientMeta, Limit, auth_state, enforce};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::state::AppState;

#[derive(Debug, Deserialize, ToSchema)]
pub struct SiteRequest {
    /// 1 to 80 characters.
    pub name: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct EmailRequest {
    pub host: String,
    pub port: u16,
    /// `starttls`, `tls`, or `none` (not in staging or production).
    pub security: String,
    pub username: Option<String>,
    /// A new password. Leave out to keep the saved one.
    pub password: Option<String>,
    /// Remove the saved password (ignored when `password` is given).
    #[serde(default)]
    pub remove_password: bool,
    /// Sender, for example `Dhabok AI <no-reply@example.com>`.
    pub from: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PublishRequest {
    /// The version the editor started from. If someone published since,
    /// nothing is saved (409, `reason: template_changed`).
    pub based_on: i32,
    pub subject: String,
    pub body_text: String,
    pub body_html: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct PublishedView {
    pub version: i32,
}

pub(crate) async fn admin_conn(
    state: &AppState,
) -> Result<sqlx::pool::PoolConnection<sqlx::Postgres>, ApiError> {
    auth_state(state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)
}

pub(crate) async fn admin_tx(
    state: &AppState,
) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, ApiError> {
    auth_state(state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)
}

/// Site and email settings. Needs `admin.settings.read`.
#[utoipa::path(get, path = "/api/v1/admin/settings", tag = "admin",
    responses(
        (status = 200, description = "Settings (never the SMTP password)", body = SettingsView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn get_settings(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<SettingsView>, ApiError> {
    let auth = auth_state(&state)?;
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::settings::get(&mut conn, &staff.access, &auth.email_policy).await?,
    ))
}

/// Rename the site (emails, authenticator apps). Needs `admin.settings.manage`.
#[utoipa::path(put, path = "/api/v1/admin/settings/site", tag = "admin", request_body = SiteRequest,
    responses(
        (status = 204, description = "Saved"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid name", body = platform_core::ErrorEnvelope)))]
pub async fn update_site(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<SiteRequest>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::settings::update_site(&mut tx, &staff.access, &body.name, &request_meta(&meta)).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Save email (SMTP) settings. They replace the server's environment
/// settings and take effect within seconds. Needs `admin.settings.manage`.
#[utoipa::path(put, path = "/api/v1/admin/settings/email", tag = "admin", request_body = EmailRequest,
    responses(
        (status = 204, description = "Saved"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 409, description = "The saved password can't be read with this master key; enter it again", body = platform_core::ErrorEnvelope),
        (status = 422, description = "A field is invalid", body = platform_core::ErrorEnvelope)))]
pub async fn update_email(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<EmailRequest>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let update = EmailUpdate {
        host: body.host,
        port: body.port,
        security: body.security,
        username: body.username,
        from: body.from,
        password: match body.password {
            Some(p) if !p.is_empty() => PasswordChange::Set(p),
            _ if body.remove_password => PasswordChange::Remove,
            _ => PasswordChange::Keep,
        },
    };
    let mut tx = admin_tx(&state).await?;
    admin::settings::update_email(
        &mut tx,
        &staff.access,
        &auth.secrets,
        &update,
        &auth.email_policy,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Forget the saved email settings and use the server's environment again.
/// Needs `admin.settings.manage`.
#[utoipa::path(delete, path = "/api/v1/admin/settings/email", tag = "admin",
    responses(
        (status = 204, description = "Removed"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "Nothing saved", body = platform_core::ErrorEnvelope)))]
pub async fn reset_email(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::settings::reset_email(&mut tx, &staff.access, &request_meta(&meta)).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Send a test email to your own address with the settings in use.
/// Needs `admin.settings.manage`. At most 5 every 15 minutes.
#[utoipa::path(post, path = "/api/v1/admin/settings/email/test", tag = "admin",
    responses(
        (status = 200, description = "Tried; see `delivered`", body = TestEmailResult),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 429, description = "Too many tests", body = platform_core::ErrorEnvelope)))]
pub async fn test_email(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
) -> Result<Json<TestEmailResult>, ApiError> {
    let auth = auth_state(&state)?;
    staff
        .access
        .require(admin::AdminPermission::SettingsManage)?;
    enforce(
        auth,
        &[Limit {
            key: format!("smtp-test:{}", staff.session.user.id),
            max: 5,
            window: Duration::from_secs(15 * 60),
        }],
    )
    .await?;
    let mut tx = admin_tx(&state).await?;
    let result = admin::settings::send_test(
        &mut tx,
        &staff.access,
        &auth.secrets,
        &auth.email_policy,
        &staff.session.user.email,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(result))
}

/// The newest version of every email template, by language.
/// Needs `admin.settings.read`.
#[utoipa::path(get, path = "/api/v1/admin/email-templates", tag = "admin",
    responses(
        (status = 200, description = "Templates", body = [TemplateSummary]),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list_templates(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<TemplateSummary>>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::templates::list(&mut conn, &staff.access).await?,
    ))
}

/// One template in one language with its versions, newest first.
/// Needs `admin.settings.read`.
#[utoipa::path(get, path = "/api/v1/admin/email-templates/{key}/{locale}", tag = "admin",
    params(("key" = String, Path), ("locale" = String, Path)),
    responses(
        (status = 200, description = "Template", body = TemplateDetail),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such template", body = platform_core::ErrorEnvelope)))]
pub async fn get_template(
    State(state): State<AppState>,
    staff: Staff,
    Path((key, locale)): Path<(String, String)>,
) -> Result<Json<TemplateDetail>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::templates::get(&mut conn, &staff.access, &key, &locale).await?,
    ))
}

/// Render a draft with example values, as the email would look.
/// Saves nothing. Needs `admin.settings.read`.
#[utoipa::path(post, path = "/api/v1/admin/email-templates/{key}/{locale}/preview", tag = "admin",
    params(("key" = String, Path), ("locale" = String, Path)), request_body = TemplateDraft,
    responses(
        (status = 200, description = "Rendered", body = TemplatePreview),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such template", body = platform_core::ErrorEnvelope),
        (status = 422, description = "A field is invalid", body = platform_core::ErrorEnvelope)))]
pub async fn preview_template(
    State(state): State<AppState>,
    staff: Staff,
    Path((key, _locale)): Path<(String, String)>,
    Json(draft): Json<TemplateDraft>,
) -> Result<Json<TemplatePreview>, ApiError> {
    staff.access.require(admin::AdminPermission::SettingsRead)?;
    let mut conn = admin_conn(&state).await?;
    let site = settings::site(&mut *conn)
        .await
        .map_or_else(|_| settings::DEFAULT_SITE_NAME.to_owned(), |s| s.name);
    Ok(Json(admin::templates::preview(&key, &draft, &site)?))
}

/// Publish a new version of a template; new emails use it at once.
/// Needs `admin.settings.manage`.
#[utoipa::path(post, path = "/api/v1/admin/email-templates/{key}/{locale}", tag = "admin",
    params(("key" = String, Path), ("locale" = String, Path)), request_body = PublishRequest,
    responses(
        (status = 201, description = "Published", body = PublishedView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such template", body = platform_core::ErrorEnvelope),
        (status = 409, description = "Someone published a newer version first", body = platform_core::ErrorEnvelope),
        (status = 422, description = "A field is invalid", body = platform_core::ErrorEnvelope)))]
pub async fn publish_template(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path((key, locale)): Path<(String, String)>,
    Json(body): Json<PublishRequest>,
) -> Result<Response, ApiError> {
    let draft = TemplateDraft {
        subject: body.subject,
        body_text: body.body_text,
        body_html: body.body_html,
    };
    let mut tx = admin_tx(&state).await?;
    let version = admin::templates::publish(
        &mut tx,
        &staff.access,
        &key,
        &locale,
        body.based_on,
        &draft,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(PublishedView { version })).into_response())
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SignUpRequest {
    /// `open` or `invite_only`.
    pub mode: String,
    /// People may sign in with a code sent by email. Left out: unchanged.
    #[serde(default)]
    pub email_code: Option<bool>,
}

/// Choose who may create an account. Needs `admin.settings.manage`.
#[utoipa::path(put, path = "/api/v1/admin/settings/sign-up", tag = "admin", request_body = SignUpRequest,
    responses(
        (status = 204, description = "Saved"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 422, description = "Unknown mode", body = platform_core::ErrorEnvelope)))]
pub async fn update_sign_up(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<SignUpRequest>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::settings::update_sign_up(
        &mut tx,
        &staff.access,
        &body.mode,
        body.email_code,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Every language, with whether it is on and which is the default.
/// Needs `admin.settings.read`.
#[utoipa::path(get, path = "/api/v1/admin/languages", tag = "admin",
    responses(
        (status = 200, description = "Languages in menu order", body = [LanguageView]),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list_languages(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<LanguageView>>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::languages::list(&mut conn, &staff.access).await?,
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LanguageRequest {
    /// People can choose it.
    pub enabled: bool,
    /// Make it the default (turns it on too). Setting `false` changes nothing:
    /// make another language the default instead.
    #[serde(default)]
    pub default: bool,
}

/// Turn a language on or off, or make it the default.
/// Needs `admin.settings.manage`.
#[utoipa::path(put, path = "/api/v1/admin/languages/{code}", tag = "admin",
    params(("code" = String, Path)), request_body = LanguageRequest,
    responses(
        (status = 204, description = "Saved"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such language", body = platform_core::ErrorEnvelope),
        (status = 409, description = "The default language can't be turned off", body = platform_core::ErrorEnvelope)))]
pub async fn update_language(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(code): Path<String>,
    Json(body): Json<LanguageRequest>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::languages::update(
        &mut tx,
        &staff.access,
        &code,
        body.enabled,
        body.default,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Brand colours and which logos are set. Needs `admin.settings.read`.
#[utoipa::path(get, path = "/api/v1/admin/branding", tag = "admin",
    responses(
        (status = 200, description = "Branding", body = BrandingView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn get_branding(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<BrandingView>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(admin::branding::get(&mut conn, &staff.access).await?))
}

/// Save all brand colours at once; empty or missing means the built-in
/// colour. Backgrounds must keep every text readable, buttons and links must
/// be readable on the backgrounds (WCAG AA), and icon parts must stand out
/// from each other. Needs `admin.settings.manage`.
#[utoipa::path(put, path = "/api/v1/admin/branding/colors", tag = "admin", request_body = BrandColorsInput,
    responses(
        (status = 204, description = "Saved"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 422, description = "`invalid` or `low_contrast`, naming the field", body = platform_core::ErrorEnvelope)))]
pub async fn update_colors(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<BrandColorsInput>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::branding::update_colors(&mut tx, &staff.access, &body, &request_meta(&meta)).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

fn variant(value: &str) -> Result<settings::branding::LogoVariant, ApiError> {
    settings::branding::LogoVariant::parse(value)
        .ok_or_else(|| ApiError::new(platform_core::ErrorCode::NotFound))
}

/// Upload a brand image: the request body is the file itself, with its
/// `Content-Type`. Logos (`light`, `dark`): PNG, WebP or SVG up to 256 KB.
/// App icon (`icon`, square, ideally 512 px or SVG): PNG or SVG up to 256 KB.
/// Share image (`share`, 1200 × 630): PNG or JPEG up to 1 MB.
/// Needs `admin.settings.manage`.
#[utoipa::path(put, path = "/api/v1/admin/branding/logo/{variant}", tag = "admin",
    params(("variant" = String, Path, description = "`light`, `dark`, `icon` or `share`")),
    request_body(content = Vec<u8>, content_type = "image/png"),
    responses(
        (status = 204, description = "Saved"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 422, description = "`unsupported_type`, `too_large` or `unsafe_svg`", body = platform_core::ErrorEnvelope)))]
pub async fn upload_logo(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(which): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let which = variant(&which)?;
    let declared = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let mut tx = admin_tx(&state).await?;
    admin::branding::upload_logo(
        &mut tx,
        &staff.access,
        which,
        declared,
        &body,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Remove a brand image; the site goes back to the built-in mark (logos and
/// app icon) or the generated share image. Needs `admin.settings.manage`.
#[utoipa::path(delete, path = "/api/v1/admin/branding/logo/{variant}", tag = "admin",
    params(("variant" = String, Path, description = "`light`, `dark`, `icon` or `share`")),
    responses(
        (status = 204, description = "Removed"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such logo", body = platform_core::ErrorEnvelope)))]
pub async fn delete_logo(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(which): Path<String>,
) -> Result<Response, ApiError> {
    let which = variant(&which)?;
    let mut tx = admin_tx(&state).await?;
    admin::branding::delete_logo(&mut tx, &staff.access, which, &request_meta(&meta)).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
