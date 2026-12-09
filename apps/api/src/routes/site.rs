//! `GET /api/v1/site`: the public site configuration the apps render with.
//!
//! No sign-in needed and nothing secret: the site name, the languages people
//! can choose, and whether anyone may sign up. Set in the Admin Portal.

use axum::Json;
use axum::extract::State;
use axum::http::header::CACHE_CONTROL;
use axum::response::{IntoResponse as _, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::auth_state;
use crate::error::ApiError;
use crate::state::AppState;

/// A language people can choose.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SiteLanguage {
    /// BCP 47 tag, like `en` or `bn-BD`.
    pub code: String,
    /// The name in the language itself, for language menus.
    pub native_name: String,
}

/// Public site configuration.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SiteView {
    pub name: String,
    /// Languages that are turned on, in menu order.
    pub languages: Vec<SiteLanguage>,
    pub default_language: String,
    /// `open` or `invite_only`.
    pub sign_up: String,
    /// Brand colours that replace the built-in ones; absent for the default.
    pub brand: SiteBrand,
    /// Logo addresses (versioned, so they can be cached); absent for none.
    pub logo: SiteLogos,
    /// Page and card backgrounds of each theme.
    pub surfaces: SiteSurfaces,
    /// The app icon: its colours, and an uploaded image if there is one.
    pub icon: SiteIcon,
    /// The uploaded share image's address; absent for the generated one.
    pub share_image: Option<String>,
    /// People may sign in with Google.
    pub google_sign_in: bool,
    /// People may sign in with a code sent by email.
    pub email_code: bool,
}

/// Brand colour for one theme, with the text colour for buttons filled with it.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SiteColor {
    pub primary: String,
    pub primary_fg: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SiteBrand {
    pub light: Option<SiteColor>,
    pub dark: Option<SiteColor>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SiteLogos {
    pub light: Option<String>,
    pub dark: Option<String>,
}

/// Page and card background of one theme (`#rrggbb`).
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SiteSurface {
    pub background: String,
    pub card: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SiteSurfaces {
    pub light: SiteSurface,
    pub dark: SiteSurface,
}

/// App icon colours (`#rrggbb`), and the uploaded icon's address if any.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SiteIcon {
    pub tile: String,
    pub tile_dark: String,
    pub accent: String,
    pub image: Option<String>,
}

fn settings_error(err: settings::SettingsError) -> ApiError {
    match err {
        settings::SettingsError::Database(e) => ApiError::internal(&e),
        other => {
            tracing::error!(error = %other, "platform settings unreadable");
            ApiError::new(platform_core::ErrorCode::Internal)
        }
    }
}

/// Public site configuration: name, languages and sign-up policy.
#[utoipa::path(get, path = "/api/v1/site", tag = "system",
    responses((status = 200, description = "Site configuration (cache up to 15 seconds)", body = SiteView)))]
pub async fn site(State(state): State<AppState>) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let pool = &auth.pool;
    let site = settings::site(pool).await.map_err(settings_error)?;
    let languages = settings::enabled_languages(pool)
        .await
        .map_err(settings_error)?;
    let sign_up = settings::sign_up(pool).await.map_err(settings_error)?;
    let brand = settings::branding::brand_colors(pool)
        .await
        .map_err(settings_error)?
        .resolved();
    let logos = settings::branding::logo_versions(pool)
        .await
        .map_err(settings_error)?;
    let color = |c: settings::branding::ThemeColor| SiteColor {
        primary: c.primary,
        primary_fg: c.primary_fg,
    };
    let surface = |s: settings::branding::Surfaces| SiteSurface {
        background: s.background,
        card: s.card,
    };
    use settings::branding::LogoVariant;

    let default_language = languages
        .iter()
        .find(|l| l.is_default)
        .or_else(|| languages.first())
        .map_or_else(|| "en".to_owned(), |l| l.code.clone());
    let view = SiteView {
        name: site.name,
        languages: languages
            .into_iter()
            .map(|l| SiteLanguage {
                code: l.code,
                native_name: l.native_name,
            })
            .collect(),
        default_language,
        sign_up: sign_up.mode.as_str().to_owned(),
        brand: SiteBrand {
            light: brand.light.map(color),
            dark: brand.dark.map(color),
        },
        logo: SiteLogos {
            light: logos.url(LogoVariant::Light),
            dark: logos.url(LogoVariant::Dark),
        },
        surfaces: SiteSurfaces {
            light: surface(brand.surfaces_light),
            dark: surface(brand.surfaces_dark),
        },
        icon: SiteIcon {
            tile: brand.icon.tile,
            tile_dark: brand.icon.tile_dark,
            accent: brand.icon.accent,
            image: logos.url(LogoVariant::Icon),
        },
        share_image: logos.url(LogoVariant::Share),
        google_sign_in: crate::routes::google_sign_in::available(auth).await?,
        email_code: sign_up.email_code,
    };
    Ok(([(CACHE_CONTROL, "public, max-age=15")], Json(view)).into_response())
}

/// A brand image: a logo, the app icon or the share image. Served with a
/// strict sandbox policy, so even an SVG opened directly can't run anything
/// (SVGs are also checked on upload).
#[utoipa::path(get, path = "/api/v1/site/logo/{variant}", tag = "system",
    params(("variant" = String, Path, description = "`light`, `dark`, `icon` or `share`")),
    responses(
        (status = 200, description = "The image: PNG, WebP, JPEG or SVG", content_type = "image/png"),
        (status = 404, description = "No logo", body = platform_core::ErrorEnvelope)))]
pub async fn logo(
    State(state): State<AppState>,
    axum::extract::Path(variant): axum::extract::Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<Response, ApiError> {
    use axum::http::StatusCode;
    use axum::http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
    let not_found = || ApiError::new(platform_core::ErrorCode::NotFound);
    let variant = settings::branding::LogoVariant::parse(&variant).ok_or_else(not_found)?;
    let auth = auth_state(&state)?;
    let pool = &auth.pool;
    let logo = settings::branding::logo(pool, variant)
        .await
        .map_err(settings_error)?
        .ok_or_else(not_found)?;
    let etag = format!("\"{}\"", logo.sha256_hex);
    let cache = [
        (CACHE_CONTROL, "public, max-age=300".to_owned()),
        (ETAG, etag.clone()),
        (
            CONTENT_SECURITY_POLICY,
            "default-src 'none'; style-src 'unsafe-inline'; sandbox".to_owned(),
        ),
    ];
    if headers
        .get(IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == etag)
    {
        return Ok((StatusCode::NOT_MODIFIED, cache).into_response());
    }
    Ok((cache, [(CONTENT_TYPE, logo.content_type)], logo.data).into_response())
}
