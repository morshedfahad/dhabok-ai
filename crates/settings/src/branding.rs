//! Branding: brand colours, logos, the app icon and the share image, all
//! managed in the Admin Portal. Anything not set, or no longer readable,
//! falls back to the built-in Dhabok look.

use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, Row as _};

use crate::color::{DARK_TEXTS, LIGHT_TEXTS, check_brand, check_graphic, check_surface, normalize};
use crate::{SettingsError, keys};

/// Built-in colours (`packages/ui/src/theme.css` and `logo-mark.tsx`).
pub mod defaults {
    pub const BACKGROUND_LIGHT: &str = "#ffffff";
    pub const CARD_LIGHT: &str = "#fdfcf3";
    pub const BACKGROUND_DARK: &str = "#142636";
    pub const CARD_DARK: &str = "#0e1b26";
    pub const ICON_TILE: &str = "#234e70";
    pub const ICON_TILE_DARK: &str = "#3a73a0";
    pub const ICON_ACCENT: &str = "#fbf8be";
    /// The icon figure's colour; tiles must stand out from it.
    pub const ICON_FIGURE: &str = "#ffffff";
}

/// Brand colours as saved (`#rrggbb`); `None` keeps the built-in colour.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrandColors {
    pub primary_light: Option<String>,
    pub primary_dark: Option<String>,
    #[serde(default)]
    pub background_light: Option<String>,
    #[serde(default)]
    pub card_light: Option<String>,
    #[serde(default)]
    pub background_dark: Option<String>,
    #[serde(default)]
    pub card_dark: Option<String>,
    #[serde(default)]
    pub icon_tile: Option<String>,
    #[serde(default)]
    pub icon_tile_dark: Option<String>,
    #[serde(default)]
    pub icon_accent: Option<String>,
}

/// A brand colour ready for CSS, with the text colour for buttons.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeColor {
    pub primary: String,
    pub primary_fg: String,
}

/// Page and card backgrounds of one theme.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Surfaces {
    pub background: String,
    pub card: String,
}

/// Colours of the app icon: the tile on light and dark backgrounds, and the
/// accent (the messenger's head and spark).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IconColors {
    pub tile: String,
    pub tile_dark: String,
    pub accent: String,
}

/// Every brand colour in use, with built-in ones where none is saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedBrand {
    /// Button and link colour; `None` keeps the built-in one.
    pub light: Option<ThemeColor>,
    pub dark: Option<ThemeColor>,
    pub surfaces_light: Surfaces,
    pub surfaces_dark: Surfaces,
    pub icon: IconColors,
}

/// A saved colour that passes `check`, or the built-in one.
fn pick(value: Option<&String>, fallback: &str, check: impl Fn(&str) -> bool) -> String {
    value
        .filter(|v| check(v))
        .and_then(|v| normalize(v))
        .unwrap_or_else(|| fallback.to_owned())
}

impl BrandColors {
    /// The colours that pass the contrast checks. A stored colour that no
    /// longer passes (for example after a background changes) is ignored
    /// rather than shown unreadable.
    #[must_use]
    pub fn resolved(&self) -> ResolvedBrand {
        let surface = |v: Option<&String>, d: &str, texts: &[&str]| {
            pick(v, d, |c| check_surface(c, texts).is_ok())
        };
        let surfaces_light = Surfaces {
            background: surface(
                self.background_light.as_ref(),
                defaults::BACKGROUND_LIGHT,
                &LIGHT_TEXTS,
            ),
            card: surface(self.card_light.as_ref(), defaults::CARD_LIGHT, &LIGHT_TEXTS),
        };
        let surfaces_dark = Surfaces {
            background: surface(
                self.background_dark.as_ref(),
                defaults::BACKGROUND_DARK,
                &DARK_TEXTS,
            ),
            card: surface(self.card_dark.as_ref(), defaults::CARD_DARK, &DARK_TEXTS),
        };
        let theme = |value: Option<&String>, s: &Surfaces| {
            let value = value?;
            let fg = check_brand(value, &[&s.background, &s.card]).ok()?;
            Some(ThemeColor {
                primary: normalize(value)?,
                primary_fg: fg.to_owned(),
            })
        };
        let tile = |v: Option<&String>, d: &str| {
            pick(v, d, |c| check_graphic(c, &[defaults::ICON_FIGURE]).is_ok())
        };
        let tile_light = tile(self.icon_tile.as_ref(), defaults::ICON_TILE);
        let tile_dark = tile(self.icon_tile_dark.as_ref(), defaults::ICON_TILE_DARK);
        let accent = pick(self.icon_accent.as_ref(), defaults::ICON_ACCENT, |c| {
            check_graphic(c, &[&tile_light, &tile_dark]).is_ok()
        });
        ResolvedBrand {
            light: theme(self.primary_light.as_ref(), &surfaces_light),
            dark: theme(self.primary_dark.as_ref(), &surfaces_dark),
            surfaces_light,
            surfaces_dark,
            icon: IconColors {
                tile: tile_light,
                tile_dark,
                accent,
            },
        }
    }
}

/// The saved brand colours, or none.
///
/// # Errors
/// Database errors; `Malformed` for a stored value of the wrong shape.
pub async fn brand_colors<'e>(db: impl PgExecutor<'e>) -> Result<BrandColors, SettingsError> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM platform_settings WHERE key = $1")
            .bind(keys::BRANDING)
            .fetch_optional(db)
            .await?;
    match value {
        None => Ok(BrandColors::default()),
        Some(v) => serde_json::from_value(v).map_err(|_| SettingsError::Malformed(keys::BRANDING)),
    }
}

/// Which image: the logo for light or dark backgrounds, the app icon (tab
/// and home-screen icons are made from it), or the share image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogoVariant {
    Light,
    Dark,
    Icon,
    Share,
}

impl LogoVariant {
    pub const ALL: [Self; 4] = [Self::Light, Self::Dark, Self::Icon, Self::Share];

    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Light => "logo_light",
            Self::Dark => "logo_dark",
            Self::Icon => "app_icon",
            Self::Share => "share_image",
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Icon => "icon",
            Self::Share => "share",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == value)
    }
}

/// A stored logo.
#[derive(Clone, Debug)]
pub struct Logo {
    pub content_type: String,
    pub data: Vec<u8>,
    /// Hex SHA-256 of `data`, for ETags and cache-busting URLs.
    pub sha256_hex: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One logo, or `None`.
///
/// # Errors
/// Database errors.
pub async fn logo<'e>(
    db: impl PgExecutor<'e>,
    variant: LogoVariant,
) -> Result<Option<Logo>, SettingsError> {
    let row = sqlx::query("SELECT content_type, data, sha256 FROM site_assets WHERE key = $1")
        .bind(variant.key())
        .fetch_optional(db)
        .await?;
    let Some(row) = row else { return Ok(None) };
    let sha: Vec<u8> = row.try_get("sha256")?;
    Ok(Some(Logo {
        content_type: row.try_get("content_type")?,
        data: row.try_get("data")?,
        sha256_hex: hex(&sha),
    }))
}

/// Short versions of the stored logos (first 16 hex digits of their
/// SHA-256), to build cache-busting URLs without loading the images.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogoVersions {
    pub light: Option<String>,
    pub dark: Option<String>,
    pub icon: Option<String>,
    pub share: Option<String>,
}

impl LogoVersions {
    /// The public, versioned address of a logo, if there is one.
    #[must_use]
    pub fn url(&self, variant: LogoVariant) -> Option<String> {
        let version = match variant {
            LogoVariant::Light => self.light.as_ref(),
            LogoVariant::Dark => self.dark.as_ref(),
            LogoVariant::Icon => self.icon.as_ref(),
            LogoVariant::Share => self.share.as_ref(),
        }?;
        Some(format!(
            "/api/v1/site/logo/{}?v={version}",
            variant.as_str()
        ))
    }
}

/// # Errors
/// Database errors.
pub async fn logo_versions<'e>(db: impl PgExecutor<'e>) -> Result<LogoVersions, SettingsError> {
    let rows: Vec<(String, Vec<u8>)> = sqlx::query_as("SELECT key, sha256 FROM site_assets")
        .fetch_all(db)
        .await?;
    let mut out = LogoVersions::default();
    for (key, sha) in rows {
        let short = Some(hex(sha.get(..8).unwrap_or(&sha)));
        match LogoVariant::ALL.into_iter().find(|v| v.key() == key) {
            Some(LogoVariant::Light) => out.light = short,
            Some(LogoVariant::Dark) => out.dark = short,
            Some(LogoVariant::Icon) => out.icon = short,
            Some(LogoVariant::Share) => out.share = short,
            None => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_stored_colours_are_ignored() {
        let colors = BrandColors {
            primary_light: Some("#FFD400".into()),
            primary_dark: Some("#7AA7FF".into()),
            background_light: Some("#777777".into()),
            icon_tile: Some("#eeeeee".into()),
            ..BrandColors::default()
        };
        let r = colors.resolved();
        assert_eq!(r.light, None);
        assert_eq!(
            r.dark,
            Some(ThemeColor {
                primary: "#7aa7ff".into(),
                primary_fg: "#0b1020".into()
            })
        );
        assert_eq!(r.surfaces_light.background, defaults::BACKGROUND_LIGHT);
        assert_eq!(r.icon.tile, defaults::ICON_TILE);
    }

    #[test]
    fn nothing_saved_gives_the_built_in_look() {
        let r = BrandColors::default().resolved();
        assert_eq!((r.light, r.dark), (None, None));
        assert_eq!(r.surfaces_dark.card, defaults::CARD_DARK);
        assert_eq!(r.icon.accent, defaults::ICON_ACCENT);
    }

    #[test]
    fn saved_colours_are_used_and_normalised() {
        let r = BrandColors {
            background_light: Some("#F7F7F2".into()),
            icon_tile: Some("#1E3A8A".into()),
            icon_accent: Some("#FDE68A".into()),
            ..BrandColors::default()
        }
        .resolved();
        assert_eq!(r.surfaces_light.background, "#f7f7f2");
        assert_eq!(r.icon.tile, "#1e3a8a");
        assert_eq!(r.icon.accent, "#fde68a");
    }

    #[test]
    fn old_saved_settings_still_load() {
        let old = serde_json::json!({"primary_light": "#1f5fd1", "primary_dark": null});
        let colors: BrandColors = serde_json::from_value(old).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(colors.primary_light.as_deref(), Some("#1f5fd1"));
        assert_eq!(colors.icon_tile, None);
    }

    #[test]
    fn variants_round_trip() {
        for v in LogoVariant::ALL {
            assert_eq!(LogoVariant::parse(v.as_str()), Some(v));
        }
        assert_eq!(LogoVariant::parse("x"), None);
    }
}
