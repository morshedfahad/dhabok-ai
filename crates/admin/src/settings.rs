//! Site and email (SMTP) settings: read, change, and send a test email.
//!
//! Every change is audited in the same transaction. The SMTP password is
//! sealed with the master key before it is stored, never returned by the
//! API, and never written to the audit log.

use infrastructure::crypto::SecretBox;
use infrastructure::mail::{MailError, OutgoingMail, SmtpConfig, SmtpMailSender, SmtpSecurity};
use serde::{Deserialize, Serialize};
use serde_json::json;
use settings::{EmailSource, EmailValues, SMTP_PASSWORD_CONTEXT, keys};
use sqlx::{PgConnection, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

/// The longest site name.
pub const SITE_NAME_MAX: usize = 80;

/// General site settings.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct SiteSettingsView {
    /// Shown in emails and by authenticator apps.
    pub name: String,
}

/// Email (SMTP) settings. The password is never returned.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct EmailSettingsView {
    /// `admin` (saved here) or `environment` (the server's `SMTP_*` variables).
    #[schema(value_type = String)]
    pub source: EmailSource,
    pub host: String,
    pub port: u16,
    /// `none`, `starttls` or `tls`.
    pub security: String,
    pub username: Option<String>,
    pub from: String,
    /// A password is saved (always false for `environment`).
    pub password_set: bool,
    /// `none` is accepted (only outside staging and production).
    pub allow_insecure: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub updated_at: Option<OffsetDateTime>,
}

/// Who may create an account.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct SignUpSettingsView {
    /// `open` (anyone) or `invite_only` (only with a valid invitation for
    /// the same email address).
    pub mode: String,
    /// People may sign in with a code sent by email.
    pub email_code: bool,
}

/// All settings on the settings page.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct SettingsView {
    pub site: SiteSettingsView,
    pub sign_up: SignUpSettingsView,
    pub email: EmailSettingsView,
}

/// What the server allows for email settings.
#[derive(Clone, Debug)]
pub struct EmailPolicy {
    /// The environment's settings, used while none are saved.
    pub fallback: SmtpConfig,
    /// Allow `security = none` (off in staging and production).
    pub allow_insecure: bool,
}

/// The current settings.
///
/// # Errors
/// `Forbidden` without `admin.settings.read`; database errors.
pub async fn get(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    policy: &EmailPolicy,
) -> Result<SettingsView, AdminError> {
    access.require(AdminPermission::SettingsRead)?;
    let site = settings::site(&mut *conn).await.map_err(map_settings)?;
    let email = match settings::stored_email(&mut *conn)
        .await
        .map_err(map_settings)?
    {
        Some(s) => EmailSettingsView {
            source: EmailSource::Admin,
            host: s.values.host,
            port: s.values.port,
            security: s.values.security,
            username: s.values.username,
            from: s.values.from,
            password_set: s.password_sealed.is_some(),
            allow_insecure: policy.allow_insecure,
            updated_at: Some(s.updated_at),
        },
        None => {
            let v = EmailValues::from_config(&policy.fallback);
            EmailSettingsView {
                source: EmailSource::Environment,
                host: v.host,
                port: v.port,
                security: v.security,
                username: v.username,
                from: v.from,
                password_set: false,
                allow_insecure: policy.allow_insecure,
                updated_at: None,
            }
        }
    };
    let sign_up = settings::sign_up(&mut *conn).await.map_err(map_settings)?;
    Ok(SettingsView {
        site: SiteSettingsView { name: site.name },
        sign_up: SignUpSettingsView {
            mode: sign_up.mode.as_str().to_owned(),
            email_code: sign_up.email_code,
        },
        email,
    })
}

fn map_settings(err: settings::SettingsError) -> AdminError {
    match err {
        settings::SettingsError::Database(e) => AdminError::Database(e),
        settings::SettingsError::Malformed(_) | settings::SettingsError::Sealed => {
            AdminError::Conflict("stored_settings_unreadable")
        }
    }
}

fn has_control(text: &str) -> bool {
    text.chars().any(char::is_control)
}

/// Checks and trims a site name.
///
/// # Errors
/// `Validation` on `name` when empty, too long or with control characters.
pub fn clean_site_name(name: &str) -> Result<String, AdminError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > SITE_NAME_MAX || has_control(name) {
        return Err(AdminError::Validation {
            field: "name",
            code: "invalid",
        });
    }
    Ok(name.to_owned())
}

/// Renames the site. Needs `admin.settings.manage`.
///
/// # Errors
/// `Forbidden`; `Validation` on `name`; database errors.
pub async fn update_site(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    name: &str,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    let name = clean_site_name(name)?;
    let before = settings::site(&mut **tx).await.map_err(map_settings)?;
    sqlx::query(
        "INSERT INTO platform_settings (key, value, updated_at, updated_by)
         VALUES ($1, $2, now(), $3)
         ON CONFLICT (key) DO UPDATE
            SET value = EXCLUDED.value, updated_at = now(), updated_by = EXCLUDED.updated_by",
    )
    .bind(keys::SITE)
    .bind(json!({ "name": name }))
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.site.updated",
        ("settings", keys::SITE),
        json!({ "name": { "from": before.name, "to": name } }),
        meta,
    )
    .await?;
    Ok(())
}

/// Sets who may create an account. Needs `admin.settings.manage`.
///
/// # Errors
/// `Forbidden`; `Validation` on `mode`; database errors.
pub async fn update_sign_up(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    mode: &str,
    email_code: Option<bool>,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    let mode = settings::SignUpMode::parse(mode).ok_or_else(|| invalid("mode"))?;
    let before = settings::sign_up(&mut **tx).await.map_err(map_settings)?;
    let email_code = email_code.unwrap_or(before.email_code);
    sqlx::query(
        "INSERT INTO platform_settings (key, value, updated_at, updated_by)
         VALUES ($1, $2, now(), $3)
         ON CONFLICT (key) DO UPDATE
            SET value = EXCLUDED.value, updated_at = now(), updated_by = EXCLUDED.updated_by",
    )
    .bind(keys::SIGN_UP)
    .bind(json!({ "mode": mode.as_str(), "email_code": email_code }))
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.sign_up.updated",
        ("settings", keys::SIGN_UP),
        json!({
            "mode": { "from": before.mode.as_str(), "to": mode.as_str() },
            "email_code": { "from": before.email_code, "to": email_code },
        }),
        meta,
    )
    .await?;
    Ok(())
}

/// What to do with the saved SMTP password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasswordChange {
    Keep,
    Remove,
    Set(String),
}

/// New email settings.
#[derive(Clone, Debug)]
pub struct EmailUpdate {
    pub host: String,
    pub port: u16,
    pub security: String,
    pub username: Option<String>,
    pub from: String,
    pub password: PasswordChange,
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

/// Checks new email settings and builds the SMTP configuration they describe.
///
/// # Errors
/// `Validation` naming the first bad field.
pub fn check_email(
    update: &EmailUpdate,
    password: Option<String>,
    allow_insecure: bool,
) -> Result<SmtpConfig, AdminError> {
    let host = update.host.trim();
    if host.is_empty()
        || host.len() > 253
        || host
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '/')
    {
        return Err(invalid("host"));
    }
    if update.port == 0 {
        return Err(invalid("port"));
    }
    let security = SmtpSecurity::parse(&update.security).ok_or_else(|| invalid("security"))?;
    if security == SmtpSecurity::None && !allow_insecure {
        return Err(AdminError::Validation {
            field: "security",
            code: "insecure",
        });
    }
    let username = update
        .username
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty());
    if username.is_some_and(|u| u.len() > 256 || has_control(u)) {
        return Err(invalid("username"));
    }
    if let PasswordChange::Set(p) = &update.password
        && (p.is_empty() || p.len() > 1024 || has_control(p))
    {
        return Err(invalid("password"));
    }
    let from = update.from.trim();
    if from.is_empty() || from.len() > 320 || has_control(from) {
        return Err(invalid("from"));
    }
    let config = SmtpConfig {
        host: host.to_owned(),
        port: update.port,
        security,
        username: username.map(str::to_owned),
        password,
        from: from.to_owned(),
    };
    match SmtpMailSender::new(&config) {
        Ok(_) => Ok(config),
        Err(MailError::InvalidAddress) => Err(invalid("from")),
        Err(_) => Err(invalid("host")),
    }
}

/// Saves email settings, replacing the environment's. Needs
/// `admin.settings.manage`. The mailer picks them up within seconds.
///
/// # Errors
/// `Forbidden`; `Validation` naming a field; `Conflict` when the saved
/// password can't be kept because it doesn't open with this master key;
/// database errors.
pub async fn update_email(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    secrets: &SecretBox,
    update: &EmailUpdate,
    policy: &EmailPolicy,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    let before = sqlx::query_scalar::<_, Option<Vec<u8>>>(
        "SELECT secret_sealed FROM platform_settings WHERE key = $1 FOR UPDATE",
    )
    .bind(keys::EMAIL)
    .fetch_optional(&mut **tx)
    .await?;
    let existed = before.is_some();
    let old_sealed = before.flatten();
    let sealed = match &update.password {
        PasswordChange::Keep => old_sealed.clone(),
        PasswordChange::Remove => None,
        PasswordChange::Set(p) => Some(
            secrets
                .seal(p.as_bytes(), SMTP_PASSWORD_CONTEXT)
                .map_err(|_| AdminError::Conflict("could_not_encrypt"))?,
        ),
    };
    let password = match (&update.password, &sealed) {
        (PasswordChange::Set(p), _) => Some(p.clone()),
        (_, Some(s)) => Some(
            secrets
                .open(s, SMTP_PASSWORD_CONTEXT)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .ok_or(AdminError::Conflict("stored_settings_unreadable"))?,
        ),
        _ => None,
    };
    let config = check_email(update, password, policy.allow_insecure)?;
    let values = EmailValues::from_config(&config);
    sqlx::query(
        "INSERT INTO platform_settings (key, value, secret_sealed, updated_at, updated_by)
         VALUES ($1, $2, $3, now(), $4)
         ON CONFLICT (key) DO UPDATE
            SET value = EXCLUDED.value, secret_sealed = EXCLUDED.secret_sealed,
                updated_at = now(), updated_by = EXCLUDED.updated_by",
    )
    .bind(keys::EMAIL)
    .bind(serde_json::to_value(&values).map_err(|_| AdminError::Conflict("could_not_save"))?)
    .bind(sealed.as_deref())
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    let password_change = match (&update.password, old_sealed.is_some(), sealed.is_some()) {
        (PasswordChange::Set(_), _, _) => "changed",
        (_, true, false) => "removed",
        (_, _, true) => "kept",
        _ => "none",
    };
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.email.updated",
        ("settings", keys::EMAIL),
        json!({
            "previously": if existed { "admin" } else { "environment" },
            "host": values.host,
            "port": values.port,
            "security": values.security,
            "username_set": values.username.is_some(),
            "from": values.from,
            "password": password_change,
        }),
        meta,
    )
    .await?;
    Ok(())
}

/// Removes the saved email settings, so the server uses its environment
/// again. Needs `admin.settings.manage`.
///
/// # Errors
/// `Forbidden`; `NotFound` when nothing is saved; database errors.
pub async fn reset_email(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    let removed = sqlx::query("DELETE FROM platform_settings WHERE key = $1")
        .bind(keys::EMAIL)
        .execute(&mut **tx)
        .await?
        .rows_affected();
    if removed == 0 {
        return Err(AdminError::NotFound);
    }
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.email.reset",
        ("settings", keys::EMAIL),
        json!({}),
        meta,
    )
    .await?;
    Ok(())
}

/// Outcome of a test email.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TestEmailResult {
    /// The SMTP server accepted the email.
    pub delivered: bool,
    /// Where it went: the staff member's own address.
    pub to: String,
    /// When not delivered: `settings_unusable` (the saved settings can't be
    /// read with this master key) or `send_failed` (connection, sign-in or
    /// sender refused; the server log has the cause).
    pub reason: Option<String>,
}

/// Sends a test email with the settings in use to the staff member's own
/// address, so the portal can't be used to send mail to anyone else.
/// Needs `admin.settings.manage`. Audited.
///
/// # Errors
/// `Forbidden`; database errors. A failed send is a result, not an error.
pub async fn send_test(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    secrets: &SecretBox,
    policy: &EmailPolicy,
    to_email: &str,
    meta: &RequestMeta,
) -> Result<TestEmailResult, AdminError> {
    access.require(AdminPermission::SettingsManage)?;
    let site = settings::site(&mut **tx).await.map_err(map_settings)?;
    let outcome = match settings::effective_smtp(&mut **tx, secrets, &policy.fallback).await {
        Err(settings::SettingsError::Database(e)) => return Err(AdminError::Database(e)),
        Err(_) => Err("settings_unusable"),
        Ok((config, _)) => match SmtpMailSender::new(&config) {
            Err(_) => Err("settings_unusable"),
            Ok(sender) => {
                use infrastructure::mail::MailSender as _;
                sender
                    .send(OutgoingMail {
                        to: to_email.to_owned(),
                        subject: format!("{}: test email", site.name),
                        text_body: format!(
                            "This is a test email from the {} Admin Portal. If you can read it, the email settings work.",
                            site.name
                        ),
                        html_body: None,
                    })
                    .await
                    .map_err(|err| {
                        tracing::warn!(error = %err, source = ?std::error::Error::source(&err), "test email failed");
                        "send_failed"
                    })
            }
        },
    };
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.email.tested",
        ("settings", keys::EMAIL),
        json!({ "delivered": outcome.is_ok(), "reason": outcome.err() }),
        meta,
    )
    .await?;
    Ok(TestEmailResult {
        delivered: outcome.is_ok(),
        to: to_email.to_owned(),
        reason: outcome.err().map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update() -> EmailUpdate {
        EmailUpdate {
            host: " smtp.example.com ".into(),
            port: 587,
            security: "starttls".into(),
            username: Some("  ".into()),
            from: "Site <no-reply@example.com>".into(),
            password: PasswordChange::Keep,
        }
    }

    fn field(err: AdminError) -> (&'static str, &'static str) {
        match err {
            AdminError::Validation { field, code } => (field, code),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn accepts_and_cleans_valid_settings() {
        let cfg =
            check_email(&update(), Some("pw".into()), false).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(cfg.host, "smtp.example.com");
        assert_eq!(cfg.username, None, "blank user name means none");
        assert_eq!(cfg.password.as_deref(), Some("pw"));
    }

    #[test]
    fn rejects_bad_fields() {
        let mut u = update();
        u.host = "bad host".into();
        assert_eq!(
            field(
                check_email(&u, None, true)
                    .err()
                    .unwrap_or(AdminError::NotFound)
            ),
            ("host", "invalid")
        );
        let mut u = update();
        u.port = 0;
        assert_eq!(
            field(
                check_email(&u, None, true)
                    .err()
                    .unwrap_or(AdminError::NotFound)
            ),
            ("port", "invalid")
        );
        let mut u = update();
        u.security = "ssl".into();
        assert_eq!(
            field(
                check_email(&u, None, true)
                    .err()
                    .unwrap_or(AdminError::NotFound)
            ),
            ("security", "invalid")
        );
        let mut u = update();
        u.from = "not an address".into();
        assert_eq!(
            field(
                check_email(&u, None, true)
                    .err()
                    .unwrap_or(AdminError::NotFound)
            ),
            ("from", "invalid")
        );
        let mut u = update();
        u.password = PasswordChange::Set(String::new());
        assert_eq!(
            field(
                check_email(&u, None, true)
                    .err()
                    .unwrap_or(AdminError::NotFound)
            ),
            ("password", "invalid")
        );
    }

    #[test]
    fn plain_smtp_only_where_allowed() {
        let mut u = update();
        u.security = "none".into();
        assert!(check_email(&u, None, true).is_ok());
        assert_eq!(
            field(
                check_email(&u, None, false)
                    .err()
                    .unwrap_or(AdminError::NotFound)
            ),
            ("security", "insecure")
        );
    }

    #[test]
    fn site_names_are_trimmed_and_limited() {
        assert_eq!(clean_site_name("  Acme  ").ok().as_deref(), Some("Acme"));
        assert!(clean_site_name("   ").is_err());
        assert!(clean_site_name(&"x".repeat(SITE_NAME_MAX + 1)).is_err());
        assert!(clean_site_name("a\nb").is_err());
    }
}
