//! Platform settings that staff change in the Admin Portal (Phase 2,
//! slice 3, part C), stored in `platform_settings`.
//!
//! This crate only reads them. It is used by the customer app and the email
//! worker (role `dhabok_app`, read-only on the table); the admin module writes
//! them (role `dhabok_admin`) with an audit record in the same transaction.
//!
//! - `site`: the site's name, used in emails and by authenticator apps.
//! - `email`: the SMTP server. Without a saved row the server falls back to
//!   the `SMTP_*` / `MAIL_FROM` environment variables, so a new install can
//!   send its first emails before anyone has configured anything. The SMTP
//!   password is sealed with the master key ([`SMTP_PASSWORD_CONTEXT`]).

pub mod branding;
pub mod color;
pub mod mailer;
pub mod site;

use infrastructure::crypto::SecretBox;
use infrastructure::mail::{SmtpConfig, SmtpSecurity};
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, Row as _};
use time::OffsetDateTime;

pub use mailer::{DynamicMailer, DynamicSmtpCheck};
pub use site::{
    Language, SignUpMode, SignUpSettings, all_languages, enabled_languages, language_enabled,
    sign_up,
};

/// The site name before anyone changes it.
pub const DEFAULT_SITE_NAME: &str = "Dhabok AI";

/// Setting keys (rows in `platform_settings`).
pub mod keys {
    pub const SITE: &str = "site";
    pub const EMAIL: &str = "email";
    pub const SIGN_UP: &str = "sign_up";
    pub const BRANDING: &str = "branding";
}

/// Associated data for the sealed SMTP password; a value sealed for anything
/// else won't open as the password.
pub const SMTP_PASSWORD_CONTEXT: &str = "platform_settings:email.password";

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("database error")]
    Database(#[from] sqlx::Error),
    /// A stored value doesn't have the expected shape.
    #[error("stored setting {0} is malformed")]
    Malformed(&'static str),
    /// The sealed SMTP password can't be opened (wrong or changed master key).
    #[error("the stored SMTP password can't be decrypted with this master key")]
    Sealed,
}

/// General site settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteSettings {
    pub name: String,
}

impl Default for SiteSettings {
    fn default() -> Self {
        Self {
            name: DEFAULT_SITE_NAME.to_owned(),
        }
    }
}

/// The site settings, or the defaults when none are saved.
///
/// # Errors
/// Database errors; `Malformed` for a stored value of the wrong shape.
pub async fn site<'e>(db: impl PgExecutor<'e>) -> Result<SiteSettings, SettingsError> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM platform_settings WHERE key = $1")
            .bind(keys::SITE)
            .fetch_optional(db)
            .await?;
    match value {
        None => Ok(SiteSettings::default()),
        Some(v) => serde_json::from_value(v).map_err(|_| SettingsError::Malformed(keys::SITE)),
    }
}

/// The SMTP settings as stored, without the password.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailValues {
    pub host: String,
    pub port: u16,
    /// `none`, `starttls` or `tls`.
    pub security: String,
    pub username: Option<String>,
    /// Sender, for example `Dhabok AI <no-reply@example.com>`.
    pub from: String,
}

impl EmailValues {
    /// The values of an environment-built SMTP configuration.
    #[must_use]
    pub fn from_config(config: &SmtpConfig) -> Self {
        Self {
            host: config.host.clone(),
            port: config.port,
            security: config.security.as_str().to_owned(),
            username: config.username.clone(),
            from: config.from.clone(),
        }
    }
}

/// The saved SMTP settings.
#[derive(Clone, Debug)]
pub struct StoredEmail {
    pub values: EmailValues,
    pub password_sealed: Option<Vec<u8>>,
    pub updated_at: OffsetDateTime,
}

/// The saved SMTP settings, or `None` when the server uses its environment.
///
/// # Errors
/// Database errors; `Malformed` for a stored value of the wrong shape.
pub async fn stored_email<'e>(
    db: impl PgExecutor<'e>,
) -> Result<Option<StoredEmail>, SettingsError> {
    let row = sqlx::query(
        "SELECT value, secret_sealed, updated_at FROM platform_settings WHERE key = $1",
    )
    .bind(keys::EMAIL)
    .fetch_optional(db)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let values: EmailValues = serde_json::from_value(row.try_get("value")?)
        .map_err(|_| SettingsError::Malformed(keys::EMAIL))?;
    if SmtpSecurity::parse(&values.security).is_none() {
        return Err(SettingsError::Malformed(keys::EMAIL));
    }
    Ok(Some(StoredEmail {
        values,
        password_sealed: row.try_get("secret_sealed")?,
        updated_at: row.try_get("updated_at")?,
    }))
}

/// Builds the SMTP configuration from saved settings, opening the password.
///
/// # Errors
/// `Sealed` when the password doesn't open with this master key;
/// `Malformed` for an unknown security value.
pub fn smtp_config(stored: &StoredEmail, secrets: &SecretBox) -> Result<SmtpConfig, SettingsError> {
    let password = match &stored.password_sealed {
        None => None,
        Some(sealed) => Some(
            secrets
                .open(sealed, SMTP_PASSWORD_CONTEXT)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .ok_or(SettingsError::Sealed)?,
        ),
    };
    Ok(SmtpConfig {
        host: stored.values.host.clone(),
        port: stored.values.port,
        security: SmtpSecurity::parse(&stored.values.security)
            .ok_or(SettingsError::Malformed(keys::EMAIL))?,
        username: stored.values.username.clone(),
        password,
        from: stored.values.from.clone(),
    })
}

/// Where the SMTP settings in use come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailSource {
    /// Saved in the Admin Portal.
    Admin,
    /// The server's `SMTP_*` environment variables.
    Environment,
}

/// The SMTP configuration in use: the saved one, else `fallback`.
///
/// # Errors
/// As [`stored_email`] and [`smtp_config`].
pub async fn effective_smtp<'e>(
    db: impl PgExecutor<'e>,
    secrets: &SecretBox,
    fallback: &SmtpConfig,
) -> Result<(SmtpConfig, EmailSource), SettingsError> {
    match stored_email(db).await? {
        Some(stored) => Ok((smtp_config(&stored, secrets)?, EmailSource::Admin)),
        None => Ok((fallback.clone(), EmailSource::Environment)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secrets() -> SecretBox {
        SecretBox::from_key_text(&"11".repeat(32)).unwrap_or_else(|e| panic!("{e}"))
    }

    fn stored(password_sealed: Option<Vec<u8>>) -> StoredEmail {
        StoredEmail {
            values: EmailValues {
                host: "smtp.example.com".into(),
                port: 587,
                security: "starttls".into(),
                username: Some("mailer".into()),
                from: "Site <no-reply@example.com>".into(),
            },
            password_sealed,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn builds_the_config_and_opens_the_password() {
        let sb = secrets();
        let sealed = sb
            .seal(b"pa55", SMTP_PASSWORD_CONTEXT)
            .unwrap_or_else(|e| panic!("{e}"));
        let cfg = smtp_config(&stored(Some(sealed)), &sb).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(cfg.password.as_deref(), Some("pa55"));
        assert_eq!(cfg.security, SmtpSecurity::StartTls);
        assert_eq!(cfg.port, 587);
        let none = smtp_config(&stored(None), &sb).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(none.password, None);
    }

    #[test]
    fn a_password_sealed_for_something_else_does_not_open() {
        let sb = secrets();
        let sealed = sb
            .seal(b"pa55", "mfa_totp:x")
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(
            smtp_config(&stored(Some(sealed)), &sb),
            Err(SettingsError::Sealed)
        ));
    }

    #[test]
    fn site_defaults() {
        assert_eq!(SiteSettings::default().name, DEFAULT_SITE_NAME);
    }
}
