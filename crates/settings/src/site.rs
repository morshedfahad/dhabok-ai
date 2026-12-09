//! Languages and the sign-up policy.

use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, Row as _};

use crate::{SettingsError, keys};

/// One language from the `locales` catalogue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Language {
    /// BCP 47 tag, like `en` or `bn-BD`.
    pub code: String,
    pub english_name: String,
    /// The name in the language itself, for language menus.
    pub native_name: String,
    pub enabled: bool,
    pub is_default: bool,
}

fn language(row: &sqlx::postgres::PgRow) -> Result<Language, sqlx::Error> {
    Ok(Language {
        code: row.try_get("code")?,
        english_name: row.try_get("english_name")?,
        native_name: row.try_get("native_name")?,
        enabled: row.try_get("enabled")?,
        is_default: row.try_get("is_default")?,
    })
}

/// Every language, enabled or not, in menu order.
///
/// # Errors
/// Database errors.
pub async fn all_languages<'e>(db: impl PgExecutor<'e>) -> Result<Vec<Language>, SettingsError> {
    let rows = sqlx::query(
        "SELECT code, english_name, native_name, enabled, is_default
           FROM locales ORDER BY sort_order, code",
    )
    .fetch_all(db)
    .await?;
    Ok(rows.iter().map(language).collect::<Result<_, _>>()?)
}

/// The languages people can choose, in menu order; the default is among them.
///
/// # Errors
/// Database errors.
pub async fn enabled_languages<'e>(
    db: impl PgExecutor<'e>,
) -> Result<Vec<Language>, SettingsError> {
    let rows = sqlx::query(
        "SELECT code, english_name, native_name, enabled, is_default
           FROM locales WHERE enabled ORDER BY sort_order, code",
    )
    .fetch_all(db)
    .await?;
    Ok(rows.iter().map(language).collect::<Result<_, _>>()?)
}

/// Whether `code` is a language people can choose now.
///
/// # Errors
/// Database errors.
pub async fn language_enabled<'e>(
    db: impl PgExecutor<'e>,
    code: &str,
) -> Result<bool, SettingsError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM locales WHERE code = $1 AND enabled)")
            .bind(code)
            .fetch_one(db)
            .await?,
    )
}

/// Who may create an account.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignUpMode {
    /// Anyone.
    #[default]
    Open,
    /// Only someone with a valid invitation for the same email address.
    InviteOnly,
}

impl SignUpMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::InviteOnly => "invite_only",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "open" => Some(Self::Open),
            "invite_only" => Some(Self::InviteOnly),
            _ => None,
        }
    }
}

/// The sign-up policy, and the optional ways to sign in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignUpSettings {
    pub mode: SignUpMode,
    /// People may sign in with a code sent by email.
    #[serde(default)]
    pub email_code: bool,
}

/// The sign-up policy, or open sign-up when none is saved.
///
/// # Errors
/// Database errors; `Malformed` for a stored value of the wrong shape.
pub async fn sign_up<'e>(db: impl PgExecutor<'e>) -> Result<SignUpSettings, SettingsError> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM platform_settings WHERE key = $1")
            .bind(keys::SIGN_UP)
            .fetch_optional(db)
            .await?;
    match value {
        None => Ok(SignUpSettings::default()),
        Some(v) => serde_json::from_value(v).map_err(|_| SettingsError::Malformed(keys::SIGN_UP)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_up_modes_round_trip() {
        for m in [SignUpMode::Open, SignUpMode::InviteOnly] {
            assert_eq!(SignUpMode::parse(m.as_str()), Some(m));
            assert_eq!(
                serde_json::to_value(m).ok(),
                Some(serde_json::Value::String(m.as_str().to_owned()))
            );
        }
        assert_eq!(SignUpMode::parse("closed"), None);
        assert_eq!(SignUpSettings::default().mode, SignUpMode::Open);
    }
}
