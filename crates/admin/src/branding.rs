//! Branding: brand colours and logos.
//!
//! Colours must stay readable (WCAG AA contrast against the page and card
//! backgrounds, and for the text on buttons). Logos are checked by their
//! contents, not by the type the browser claims: PNG, WebP, or an SVG with
//! no scripts, event handlers, external references or embedded documents.
//! Every change is audited.

use serde::{Deserialize, Serialize};
use serde_json::json;
use settings::branding::{BrandColors, LogoVariant};
use settings::color::{BrandColorError, DARK_SURFACES, LIGHT_SURFACES, check_brand, normalize};
use settings::keys;
use sha2::{Digest as _, Sha256};
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

/// The largest logo file.
pub const LOGO_MAX_BYTES: usize = 256 * 1024;

/// Branding as the settings page shows it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BrandingView {
    /// `#rrggbb`, or none for the built-in colour.
    pub primary_light: Option<String>,
    pub primary_dark: Option<String>,
    /// The logo's public address, or none.
    pub logo_light: Option<String>,
    pub logo_dark: Option<String>,
    pub logo_max_bytes: usize,
}

fn settings_error(err: settings::SettingsError) -> AdminError {
    match err {
        settings::SettingsError::Database(e) => AdminError::Database(e),
        _ => AdminError::Conflict("stored_settings_unreadable"),
    }
}

/// The current branding.
///
/// # Errors
/// `Forbidden` without `admin.settings.read`; database errors.
pub async fn get(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<BrandingView, AdminError> {
    access.require(AdminPermission::SettingsRead)?;
    let colors = settings::branding::brand_colors(&mut *conn)
        .await
        .map_err(settings_error)?;
    let logos = settings::branding::logo_versions(&mut *conn)
        .await
        .map_err(settings_error)?;
    Ok(BrandingView {
        primary_light: colors.primary_light,
        primary_dark: colors.primary_dark,
        logo_light: logos.url(LogoVariant::Light),
        logo_dark: logos.url(LogoVariant::Dark),
        logo_max_bytes: LOGO_MAX_BYTES,
    })
}

fn color_field(
    field: &'static str,
    value: Option<&str>,
    surfaces: &[&str],
) -> Result<Option<String>, AdminError> {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    match check_brand(value, surfaces) {
        Ok(_) => Ok(normalize(value)),
        Err(BrandColorError::Invalid) => Err(AdminError::Validation {
            field,
            code: "invalid",
        }),
        Err(BrandColorError::LowContrast) => Err(AdminError::Validation {
            field,
            code: "low_contrast",
        }),
    }
}

/// Checks brand colours; empty or missing means the built-in colour.
///
/// # Errors
/// `Validation` on `primary_light` or `primary_dark`: `invalid` or `low_contrast`.
pub fn check_colors(light: Option<&str>, dark: Option<&str>) -> Result<BrandColors, AdminError> {
    Ok(BrandColors {
        primary_light: color_field("primary_light", light, &LIGHT_SURFACES)?,
        primary_dark: color_field("primary_dark", dark, &DARK_SURFACES)?,
    })
}

/// Saves the brand colours. Needs `admin.settings.manage`.
///
/// # Errors
/// `Forbidden`; `Validation`; database errors.
pub async fn update_colors(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    light: Option<&str>,
    dark: Option<&str>,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    let colors = check_colors(light, dark)?;
    let before = settings::branding::brand_colors(&mut **tx)
        .await
        .map_err(settings_error)?;
    sqlx::query(
        "INSERT INTO platform_settings (key, value, updated_at, updated_by)
         VALUES ($1, $2, now(), $3)
         ON CONFLICT (key) DO UPDATE
            SET value = EXCLUDED.value, updated_at = now(), updated_by = EXCLUDED.updated_by",
    )
    .bind(keys::BRANDING)
    .bind(serde_json::to_value(&colors).map_err(|_| AdminError::Conflict("could_not_save"))?)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.branding.colors_updated",
        ("settings", keys::BRANDING),
        json!({ "from": before, "to": colors }),
        meta,
    )
    .await?;
    Ok(())
}

/// What a logo file really is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    Webp,
    Svg,
}

impl ImageKind {
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Webp => "image/webp",
            Self::Svg => "image/svg+xml",
        }
    }
}

fn logo_error(code: &'static str) -> AdminError {
    AdminError::Validation {
        field: "logo",
        code,
    }
}

/// Whether an SVG is plain artwork: no scripts, event handlers, embedded
/// documents, entity declarations, or references outside the file.
fn svg_is_safe(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const FORBIDDEN: [&str; 10] = [
        "<script",
        "javascript:",
        "<foreignobject",
        "<iframe",
        "<embed",
        "<object",
        "<!entity",
        "<!doctype",
        "@import",
        "<?xml-stylesheet",
    ];
    if FORBIDDEN.iter().any(|f| lower.contains(f)) {
        return false;
    }
    // Event handler attributes such as onload= or onclick=.
    let bytes = lower.as_bytes();
    for (i, w) in bytes.windows(3).enumerate() {
        if w[1..] == *b"on"
            && (w[0].is_ascii_whitespace() || w[0] == b'/' || w[0] == b'"' || w[0] == b'\'')
        {
            let rest = &lower[i + 3..];
            let name_len = rest
                .bytes()
                .take_while(|b| b.is_ascii_alphabetic() || *b == b'-')
                .count();
            if name_len > 0 && rest[name_len..].trim_start().starts_with('=') {
                return false;
            }
        }
    }
    // Links and url() may only point inside the file (#id).
    let internal_only = |marker: &str, quoted: bool| {
        lower.match_indices(marker).all(|(i, _)| {
            let mut rest = lower[i + marker.len()..].trim_start();
            if quoted {
                let Some(r) = rest.strip_prefix('=') else {
                    return true;
                };
                rest = r.trim_start().trim_start_matches(['"', '\'']);
            } else {
                rest = rest.trim_start_matches(['"', '\'']);
            }
            rest.starts_with('#')
        })
    };
    internal_only("href", true) && internal_only("url(", false)
}

/// Works out what a logo file is from its contents.
///
/// # Errors
/// `Validation` on `logo`: `too_large`, `unsupported_type` (not PNG, WebP
/// or SVG, or not what `declared` says) or `unsafe_svg`.
pub fn check_logo(declared: &str, data: &[u8]) -> Result<ImageKind, AdminError> {
    if data.is_empty() || data.len() > LOGO_MAX_BYTES {
        return Err(logo_error(if data.is_empty() {
            "unsupported_type"
        } else {
            "too_large"
        }));
    }
    let kind = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageKind::Png
    } else if data.len() > 12 && data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        ImageKind::Webp
    } else {
        let text = std::str::from_utf8(data).map_err(|_| logo_error("unsupported_type"))?;
        if !text.to_ascii_lowercase().contains("<svg") {
            return Err(logo_error("unsupported_type"));
        }
        if !svg_is_safe(text) {
            return Err(logo_error("unsafe_svg"));
        }
        ImageKind::Svg
    };
    let declared = declared.split(';').next().unwrap_or_default().trim();
    if !declared.eq_ignore_ascii_case(kind.content_type()) {
        return Err(logo_error("unsupported_type"));
    }
    Ok(kind)
}

/// Saves a logo. Needs `admin.settings.manage`.
///
/// # Errors
/// `Forbidden`; `Validation` on `logo`; database errors.
pub async fn upload_logo(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    variant: LogoVariant,
    declared_type: &str,
    data: &[u8],
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    let kind = check_logo(declared_type, data)?;
    let sha = Sha256::digest(data);
    sqlx::query(
        "INSERT INTO site_assets (key, content_type, data, sha256, updated_at, updated_by)
         VALUES ($1, $2, $3, $4, now(), $5)
         ON CONFLICT (key) DO UPDATE
            SET content_type = EXCLUDED.content_type, data = EXCLUDED.data,
                sha256 = EXCLUDED.sha256, updated_at = now(), updated_by = EXCLUDED.updated_by",
    )
    .bind(variant.key())
    .bind(kind.content_type())
    .bind(data)
    .bind(sha.as_slice())
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.branding.logo_uploaded",
        ("logo", variant.as_str()),
        json!({ "type": kind.content_type(), "bytes": data.len() }),
        meta,
    )
    .await?;
    Ok(())
}

/// Removes a logo; the site shows its name instead. Needs `admin.settings.manage`.
///
/// # Errors
/// `Forbidden`; `NotFound` when there is none; database errors.
pub async fn delete_logo(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    variant: LogoVariant,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    let removed = sqlx::query("DELETE FROM site_assets WHERE key = $1")
        .bind(variant.key())
        .execute(&mut **tx)
        .await?
        .rows_affected();
    if removed == 0 {
        return Err(AdminError::NotFound);
    }
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.branding.logo_removed",
        ("logo", variant.as_str()),
        json!({}),
        meta,
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(r: Result<ImageKind, AdminError>) -> &'static str {
        match r {
            Err(AdminError::Validation { code, .. }) => code,
            Ok(_) => "ok",
            Err(_) => "other",
        }
    }

    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><defs><linearGradient id="g"/></defs><rect fill="url(#g)" width="10" height="10"/><use href="#g"/></svg>"##;

    #[test]
    fn accepts_real_png_webp_and_plain_svg() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        assert_eq!(code(check_logo("image/png", png)), "ok");
        let webp = b"RIFF\x10\0\0\0WEBPVP8 ";
        assert_eq!(code(check_logo("image/webp", webp)), "ok");
        assert_eq!(code(check_logo("image/svg+xml", SVG.as_bytes())), "ok");
    }

    #[test]
    fn refuses_mismatched_unknown_and_oversized_files() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        assert_eq!(code(check_logo("image/svg+xml", png)), "unsupported_type");
        assert_eq!(
            code(check_logo("image/gif", b"GIF89a....")),
            "unsupported_type"
        );
        assert_eq!(code(check_logo("image/png", b"")), "unsupported_type");
        let big = vec![b' '; LOGO_MAX_BYTES + 1];
        assert_eq!(code(check_logo("image/svg+xml", &big)), "too_large");
    }

    #[test]
    fn refuses_svgs_that_can_run_or_load_anything() {
        for bad in [
            r#"<svg><script>alert(1)</script></svg>"#,
            r#"<svg onload="alert(1)"></svg>"#,
            r#"<svg><rect ONCLICK = "x"/></svg>"#,
            r#"<svg><a href="javascript:alert(1)">x</a></svg>"#,
            r#"<svg><image href="https://evil.example/x.png"/></svg>"#,
            r#"<svg><image xlink:href='//evil.example/x'/></svg>"#,
            r#"<svg><rect style="fill:url(https://evil.example/x)"/></svg>"#,
            r#"<svg><foreignObject><div/></foreignObject></svg>"#,
            r#"<!DOCTYPE svg [<!ENTITY x "y">]><svg>&x;</svg>"#,
            r#"<svg><style>@import url(x.css);</style></svg>"#,
        ] {
            assert_eq!(
                code(check_logo("image/svg+xml", bad.as_bytes())),
                "unsafe_svg",
                "{bad}"
            );
        }
        // Words containing "on" are fine.
        let ok = r#"<svg><text font-family="Noto Sans" class="icon">Dhaka</text></svg>"#;
        assert_eq!(code(check_logo("image/svg+xml", ok.as_bytes())), "ok");
    }

    #[test]
    fn colours_must_be_readable() {
        assert!(check_colors(Some("#1F5FD1"), None).is_ok_and(|c| {
            c.primary_light.as_deref() == Some("#1f5fd1") && c.primary_dark.is_none()
        }));
        assert!(matches!(
            check_colors(Some("#ffd400"), None),
            Err(AdminError::Validation {
                field: "primary_light",
                code: "low_contrast"
            })
        ));
        assert!(matches!(
            check_colors(None, Some("navy")),
            Err(AdminError::Validation {
                field: "primary_dark",
                code: "invalid"
            })
        ));
        assert!(check_colors(Some(" "), Some("")).is_ok_and(|c| c == BrandColors::default()));
    }
}
