//! Branding: brand colours and logos.

use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, Row as _};

use crate::color::{DARK_SURFACES, LIGHT_SURFACES, check_brand};
use crate::{SettingsError, keys};

/// Brand colours as saved (`#rrggbb`); `None` keeps the built-in colour.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrandColors {
    pub primary_light: Option<String>,
    pub primary_dark: Option<String>,
}

/// A brand colour ready for CSS, with the text colour for buttons.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeColor {
    pub primary: String,
    pub primary_fg: String,
}

impl BrandColors {
    /// The light and dark colours that pass the contrast checks. A stored
    /// colour that no longer passes (for example after the surfaces change)
    /// is ignored rather than shown unreadable.
    #[must_use]
    pub fn resolved(&self) -> (Option<ThemeColor>, Option<ThemeColor>) {
        let pick = |value: &Option<String>, surfaces: &[&str]| {
            let value = value.as_deref()?;
            let fg = check_brand(value, surfaces).ok()?;
            Some(ThemeColor {
                primary: crate::color::normalize(value)?,
                primary_fg: fg.to_owned(),
            })
        };
        (
            pick(&self.primary_light, &LIGHT_SURFACES),
            pick(&self.primary_dark, &DARK_SURFACES),
        )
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

/// Which logo: for light or dark backgrounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogoVariant {
    Light,
    Dark,
}

impl LogoVariant {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Light => "logo_light",
            Self::Dark => "logo_dark",
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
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
}

impl LogoVersions {
    /// The public, versioned address of a logo, if there is one.
    #[must_use]
    pub fn url(&self, variant: LogoVariant) -> Option<String> {
        let version = match variant {
            LogoVariant::Light => self.light.as_ref(),
            LogoVariant::Dark => self.dark.as_ref(),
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
        let short = hex(sha.get(..8).unwrap_or(&sha));
        if key == LogoVariant::Light.key() {
            out.light = Some(short);
        } else if key == LogoVariant::Dark.key() {
            out.dark = Some(short);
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
        };
        let (light, dark) = colors.resolved();
        assert_eq!(light, None);
        assert_eq!(
            dark,
            Some(ThemeColor {
                primary: "#7aa7ff".into(),
                primary_fg: "#0b1020".into()
            })
        );
    }

    #[test]
    fn variants_round_trip() {
        for v in [LogoVariant::Light, LogoVariant::Dark] {
            assert_eq!(LogoVariant::parse(v.as_str()), Some(v));
        }
        assert_eq!(LogoVariant::parse("x"), None);
    }
}
