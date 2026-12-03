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
    let pool = &auth_state(&state)?.pool;
    let site = settings::site(pool).await.map_err(settings_error)?;
    let languages = settings::enabled_languages(pool)
        .await
        .map_err(settings_error)?;
    let sign_up = settings::sign_up(pool).await.map_err(settings_error)?;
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
    };
    Ok(([(CACHE_CONTROL, "public, max-age=15")], Json(view)).into_response())
}
