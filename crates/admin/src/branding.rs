//! Branding: every brand colour, the logos, the app icon and the share image.
//!
//! Colours must stay readable: buttons and links against the page and card
//! backgrounds (WCAG AA 4.5:1), backgrounds against every kind of text, and
//! icon parts against each other (3:1). Images are checked by their
//! contents, not by the type the browser claims: PNG, WebP, JPEG or an SVG
//! with no scripts, event handlers, external references or embedded
//! documents, depending on the slot. Every change is audited.

use serde::{Deserialize, Serialize};
use serde_json::json;
use settings::branding::{BrandColors, LogoVariant, defaults};
use settings::color::{
    BrandColorError, DARK_TEXTS, LIGHT_TEXTS, check_brand, check_graphic, check_surface, normalize,
};
use settings::keys;
use sha2::{Digest as _, Sha256};
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

/// The largest logo or app icon file.
pub const LOGO_MAX_BYTES: usize = 256 * 1024;
/// The largest share image file.
pub const SHARE_MAX_BYTES: usize = 1024 * 1024;

/// Brand colours to save: `#rrggbb`, or empty or absent for the built-in one.
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct BrandColorsInput {
    /// Buttons and links, light theme.
    pub primary_light: Option<String>,
    /// Buttons and links, dark theme.
    pub primary_dark: Option<String>,
    /// Page background, light theme.
    #[serde(default)]
    pub background_light: Option<String>,
    /// Card background, light theme.
    #[serde(default)]
    pub card_light: Option<String>,
    /// Page background, dark theme.
    #[serde(default)]
    pub background_dark: Option<String>,
    /// Card background, dark theme.
    #[serde(default)]
    pub card_dark: Option<String>,
    /// App icon tile on light backgrounds.
    #[serde(default)]
    pub icon_tile: Option<String>,
    /// App icon tile on dark backgrounds.
    #[serde(default)]
    pub icon_tile_dark: Option<String>,
    /// The icon's accent: the messenger's head and spark.
    #[serde(default)]
    pub icon_accent: Option<String>,
}

/// The built-in colours, shown where nothing is saved.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BuiltInColors {
    pub primary_light: String,
    pub primary_dark: String,
    pub background_light: String,
    pub card_light: String,
    pub background_dark: String,
    pub card_dark: String,
    pub icon_tile: String,
    pub icon_tile_dark: String,
    pub icon_accent: String,
}

/// Built-in button colours (`packages/ui/src/theme.css`).
pub const BUILT_IN_PRIMARY_LIGHT: &str = "#234e70";
pub const BUILT_IN_PRIMARY_DARK: &str = "#9cc3e4";

fn built_in() -> BuiltInColors {
    BuiltInColors {
        primary_light: BUILT_IN_PRIMARY_LIGHT.into(),
        primary_dark: BUILT_IN_PRIMARY_DARK.into(),
        background_light: defaults::BACKGROUND_LIGHT.into(),
        card_light: defaults::CARD_LIGHT.into(),
        background_dark: defaults::BACKGROUND_DARK.into(),
        card_dark: defaults::CARD_DARK.into(),
        icon_tile: defaults::ICON_TILE.into(),
        icon_tile_dark: defaults::ICON_TILE_DARK.into(),
        icon_accent: defaults::ICON_ACCENT.into(),
    }
}

/// Branding as the settings page shows it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BrandingView {
    /// Saved colours (`#rrggbb`); none means the built-in colour.
    pub colors: BrandColorsInput,
    /// The built-in colours.
    pub built_in: BuiltInColors,
    /// The logo's public address, or none.
    pub logo_light: Option<String>,
    pub logo_dark: Option<String>,
    /// The uploaded app icon's address, or none for the built-in mark.
    pub app_icon: Option<String>,
    /// The uploaded share image's address, or none for the generated one.
    pub share_image: Option<String>,
    pub logo_max_bytes: usize,
    pub share_max_bytes: usize,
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
        colors: BrandColorsInput {
            primary_light: colors.primary_light,
            primary_dark: colors.primary_dark,
            background_light: colors.background_light,
            card_light: colors.card_light,
            background_dark: colors.background_dark,
            card_dark: colors.card_dark,
            icon_tile: colors.icon_tile,
            icon_tile_dark: colors.icon_tile_dark,
            icon_accent: colors.icon_accent,
        },
        built_in: built_in(),
        logo_light: logos.url(LogoVariant::Light),
        logo_dark: logos.url(LogoVariant::Dark),
        app_icon: logos.url(LogoVariant::Icon),
        share_image: logos.url(LogoVariant::Share),
        logo_max_bytes: LOGO_MAX_BYTES,
        share_max_bytes: SHARE_MAX_BYTES,
    })
}

fn validation(field: &'static str, err: BrandColorError) -> AdminError {
    AdminError::Validation {
        field,
        code: match err {
            BrandColorError::Invalid => "invalid",
            BrandColorError::LowContrast => "low_contrast",
        },
    }
}

/// A non-empty, trimmed value.
fn given(value: Option<&String>) -> Option<&str> {
    value.map(|v| v.trim()).filter(|v| !v.is_empty())
}

/// Checks one colour with `check`; returns the saved form, or none for the
/// built-in colour.
fn color_field(
    field: &'static str,
    value: Option<&String>,
    check: impl Fn(&str) -> Result<(), BrandColorError>,
) -> Result<Option<String>, AdminError> {
    let Some(value) = given(value) else {
        return Ok(None);
    };
    check(value).map_err(|e| validation(field, e))?;
    Ok(normalize(value))
}

/// Checks brand colours; empty or missing means the built-in colour.
/// Backgrounds are checked first, then buttons and links against the
/// backgrounds that will be in use, then the icon's tile and accent.
///
/// # Errors
/// `Validation` naming the field: `invalid` or `low_contrast`.
pub fn check_colors(input: &BrandColorsInput) -> Result<BrandColors, AdminError> {
    let surface = |field, value, texts: &'static [&'static str]| {
        color_field(field, value, |c| check_surface(c, texts))
    };
    let background_light = surface(
        "background_light",
        input.background_light.as_ref(),
        &LIGHT_TEXTS,
    )?;
    let card_light = surface("card_light", input.card_light.as_ref(), &LIGHT_TEXTS)?;
    let background_dark = surface(
        "background_dark",
        input.background_dark.as_ref(),
        &DARK_TEXTS,
    )?;
    let card_dark = surface("card_dark", input.card_dark.as_ref(), &DARK_TEXTS)?;

    let light_surfaces = [
        background_light
            .clone()
            .unwrap_or_else(|| defaults::BACKGROUND_LIGHT.into()),
        card_light
            .clone()
            .unwrap_or_else(|| defaults::CARD_LIGHT.into()),
    ];
    let dark_surfaces = [
        background_dark
            .clone()
            .unwrap_or_else(|| defaults::BACKGROUND_DARK.into()),
        card_dark
            .clone()
            .unwrap_or_else(|| defaults::CARD_DARK.into()),
    ];
    let primary = |field, value, surfaces: &[String; 2]| {
        color_field(field, value, |c| {
            check_brand(c, &[surfaces[0].as_str(), surfaces[1].as_str()]).map(|_| ())
        })
    };
    let primary_light = primary(
        "primary_light",
        input.primary_light.as_ref(),
        &light_surfaces,
    )?;
    let primary_dark = primary("primary_dark", input.primary_dark.as_ref(), &dark_surfaces)?;

    let tile =
        |field, value| color_field(field, value, |c| check_graphic(c, &[defaults::ICON_FIGURE]));
    let icon_tile = tile("icon_tile", input.icon_tile.as_ref())?;
    let icon_tile_dark = tile("icon_tile_dark", input.icon_tile_dark.as_ref())?;
    let tiles = [
        icon_tile
            .clone()
            .unwrap_or_else(|| defaults::ICON_TILE.into()),
        icon_tile_dark
            .clone()
            .unwrap_or_else(|| defaults::ICON_TILE_DARK.into()),
    ];
    let icon_accent = color_field("icon_accent", input.icon_accent.as_ref(), |c| {
        check_graphic(c, &[tiles[0].as_str(), tiles[1].as_str()])
    })?;

    Ok(BrandColors {
        primary_light,
        primary_dark,
        background_light,
        card_light,
        background_dark,
        card_dark,
        icon_tile,
        icon_tile_dark,
        icon_accent,
    })
}

/// Saves the brand colours. Needs `admin.settings.manage`.
///
/// # Errors
/// `Forbidden`; `Validation`; database errors.
pub async fn update_colors(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &BrandColorsInput,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    let colors = check_colors(input)?;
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
    Jpeg,
    Svg,
}

impl ImageKind {
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Webp => "image/webp",
            Self::Jpeg => "image/jpeg",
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

/// What each image slot accepts, and its largest size. The app icon is
/// redrawn at many sizes, so it must be PNG or SVG; the share image is sent
/// to other sites as is, so it must be PNG or JPEG.
#[must_use]
pub const fn accepts(variant: LogoVariant) -> (&'static [ImageKind], usize) {
    match variant {
        LogoVariant::Light | LogoVariant::Dark => (
            &[ImageKind::Png, ImageKind::Webp, ImageKind::Svg],
            LOGO_MAX_BYTES,
        ),
        LogoVariant::Icon => (&[ImageKind::Png, ImageKind::Svg], LOGO_MAX_BYTES),
        LogoVariant::Share => (&[ImageKind::Png, ImageKind::Jpeg], SHARE_MAX_BYTES),
    }
}

/// Works out what an image file is from its contents, and checks that its
/// slot takes it.
///
/// # Errors
/// `Validation` on `logo`: `too_large`, `unsupported_type` (not a type the
/// slot takes, or not what `declared` says) or `unsafe_svg`.
pub fn check_logo(
    variant: LogoVariant,
    declared: &str,
    data: &[u8],
) -> Result<ImageKind, AdminError> {
    let (allowed, max) = accepts(variant);
    if data.is_empty() || data.len() > max {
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
    } else if data.starts_with(b"\xff\xd8\xff") {
        ImageKind::Jpeg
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
    if !declared.eq_ignore_ascii_case(kind.content_type()) || !allowed.contains(&kind) {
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
    let kind = check_logo(variant, declared_type, data)?;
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
        assert_eq!(code(check_logo(LogoVariant::Light, "image/png", png)), "ok");
        let webp = b"RIFF\x10\0\0\0WEBPVP8 ";
        assert_eq!(
            code(check_logo(LogoVariant::Light, "image/webp", webp)),
            "ok"
        );
        assert_eq!(
            code(check_logo(
                LogoVariant::Light,
                "image/svg+xml",
                SVG.as_bytes()
            )),
            "ok"
        );
    }

    #[test]
    fn refuses_mismatched_unknown_and_oversized_files() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        assert_eq!(
            code(check_logo(LogoVariant::Light, "image/svg+xml", png)),
            "unsupported_type"
        );
        assert_eq!(
            code(check_logo(LogoVariant::Light, "image/gif", b"GIF89a....")),
            "unsupported_type"
        );
        assert_eq!(
            code(check_logo(LogoVariant::Light, "image/png", b"")),
            "unsupported_type"
        );
        let big = vec![b' '; LOGO_MAX_BYTES + 1];
        assert_eq!(
            code(check_logo(LogoVariant::Light, "image/svg+xml", &big)),
            "too_large"
        );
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
                code(check_logo(
                    LogoVariant::Light,
                    "image/svg+xml",
                    bad.as_bytes()
                )),
                "unsafe_svg",
                "{bad}"
            );
        }
        // Words containing "on" are fine.
        let ok = r#"<svg><text font-family="Noto Sans" class="icon">Dhaka</text></svg>"#;
        assert_eq!(
            code(check_logo(
                LogoVariant::Light,
                "image/svg+xml",
                ok.as_bytes()
            )),
            "ok"
        );
    }

    #[test]
    fn each_slot_takes_its_own_image_types() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        let jpeg = b"\xff\xd8\xff\xe0\0\x10JFIF";
        let webp = b"RIFF\x10\0\0\0WEBPVP8 ";
        assert_eq!(code(check_logo(LogoVariant::Icon, "image/png", png)), "ok");
        assert_eq!(
            code(check_logo(
                LogoVariant::Icon,
                "image/svg+xml",
                SVG.as_bytes()
            )),
            "ok"
        );
        assert_eq!(
            code(check_logo(LogoVariant::Icon, "image/webp", webp)),
            "unsupported_type"
        );
        assert_eq!(
            code(check_logo(LogoVariant::Share, "image/jpeg", jpeg)),
            "ok"
        );
        assert_eq!(
            code(check_logo(
                LogoVariant::Share,
                "image/svg+xml",
                SVG.as_bytes()
            )),
            "unsupported_type"
        );
        assert_eq!(
            code(check_logo(LogoVariant::Light, "image/jpeg", jpeg)),
            "unsupported_type"
        );
        let big = [png.as_slice(), &vec![0; LOGO_MAX_BYTES]].concat();
        assert_eq!(
            code(check_logo(LogoVariant::Icon, "image/png", &big)),
            "too_large"
        );
        assert_eq!(
            code(check_logo(LogoVariant::Share, "image/png", &big)),
            "ok"
        );
    }

    fn input(pairs: &[(&str, &str)]) -> BrandColorsInput {
        let mut v = serde_json::Map::new();
        for (k, c) in pairs {
            v.insert((*k).into(), serde_json::Value::String((*c).into()));
        }
        serde_json::from_value(serde_json::Value::Object(v)).unwrap_or_else(|e| panic!("{e}"))
    }

    fn field_code(r: Result<BrandColors, AdminError>) -> (&'static str, &'static str) {
        match r {
            Err(AdminError::Validation { field, code }) => (field, code),
            Ok(_) => ("", "ok"),
            Err(_) => ("", "other"),
        }
    }

    #[test]
    fn colours_must_be_readable() {
        assert!(
            check_colors(&input(&[("primary_light", "#1F5FD1")])).is_ok_and(|c| {
                c.primary_light.as_deref() == Some("#1f5fd1") && c.primary_dark.is_none()
            })
        );
        assert_eq!(
            field_code(check_colors(&input(&[("primary_light", "#ffd400")]))),
            ("primary_light", "low_contrast")
        );
        assert_eq!(
            field_code(check_colors(&input(&[("primary_dark", "navy")]))),
            ("primary_dark", "invalid")
        );
        assert!(
            check_colors(&input(&[("primary_light", " "), ("primary_dark", "")]))
                .is_ok_and(|c| c == BrandColors::default())
        );
    }

    #[test]
    fn backgrounds_and_icon_colours_are_checked_together() {
        assert_eq!(
            field_code(check_colors(&input(&[("background_light", "#8a8a8a")]))),
            ("background_light", "low_contrast")
        );
        // A button colour that suits the built-in cream can fail on a new card colour.
        assert!(check_colors(&input(&[("primary_light", "#4a6a96")])).is_ok());
        assert_eq!(
            field_code(check_colors(&input(&[
                ("card_light", "#dde3ec"),
                ("primary_light", "#4a6a96")
            ]))),
            ("primary_light", "low_contrast")
        );
        assert_eq!(
            field_code(check_colors(&input(&[("icon_tile", "#f0f0f0")]))),
            ("icon_tile", "low_contrast")
        );
        assert_eq!(
            field_code(check_colors(&input(&[("icon_accent", "#3a73a0")]))),
            ("icon_accent", "low_contrast")
        );
        let ok = check_colors(&input(&[
            ("background_light", "#FFFFFF"),
            ("icon_tile", "#1E3A8A"),
            ("icon_tile_dark", "#2563EB"),
            ("icon_accent", "#FDE68A"),
        ]))
        .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(ok.background_light.as_deref(), Some("#ffffff"));
        assert_eq!(ok.icon_accent.as_deref(), Some("#fde68a"));
    }
}
