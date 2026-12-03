//! A mail sender that follows the SMTP settings saved in the Admin Portal.
//!
//! It checks the saved settings at most every [`REFRESH`] and rebuilds the
//! SMTP connection only when they changed, so a change in the portal takes
//! effect within seconds, without a restart.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use infrastructure::crypto::SecretBox;
use infrastructure::health::{CheckError, DependencyCheck};
use infrastructure::mail::{MailError, MailSender, OutgoingMail, SmtpConfig, SmtpMailSender};
use sqlx::PgPool;
use time::OffsetDateTime;

use crate::{smtp_config, stored_email};

/// How long a loaded configuration is used before checking for changes.
pub const REFRESH: Duration = Duration::from_secs(15);

struct Cached {
    checked: Instant,
    /// `updated_at` of the saved settings; `None` for the environment.
    stamp: Option<OffsetDateTime>,
    sender: SmtpMailSender,
}

/// `MailSender` over the SMTP server currently configured.
pub struct DynamicMailer {
    pool: PgPool,
    secrets: SecretBox,
    fallback: SmtpConfig,
    cached: Mutex<Option<Cached>>,
}

impl DynamicMailer {
    /// `fallback` is used while no settings are saved.
    #[must_use]
    pub fn new(pool: PgPool, secrets: SecretBox, fallback: SmtpConfig) -> Self {
        Self {
            pool,
            secrets,
            fallback,
            cached: Mutex::new(None),
        }
    }

    fn cached_sender(&self, fresh_only: bool) -> Option<(Option<OffsetDateTime>, SmtpMailSender)> {
        let guard = self.cached.lock().ok()?;
        let c = guard.as_ref()?;
        if fresh_only && c.checked.elapsed() >= REFRESH {
            return None;
        }
        Some((c.stamp, c.sender.clone()))
    }

    fn store(&self, stamp: Option<OffsetDateTime>, sender: SmtpMailSender) {
        if let Ok(mut guard) = self.cached.lock() {
            *guard = Some(Cached {
                checked: Instant::now(),
                stamp,
                sender,
            });
        }
    }

    /// The sender for the current settings.
    ///
    /// # Errors
    /// `Config` when the saved settings can't be read or used. If the
    /// database can't be reached, the last working sender is kept.
    pub async fn sender(&self) -> Result<SmtpMailSender, MailError> {
        if let Some((_, sender)) = self.cached_sender(true) {
            return Ok(sender);
        }
        let previous = self.cached_sender(false);
        let stored = match stored_email(&self.pool).await {
            Ok(stored) => stored,
            Err(err) => {
                tracing::warn!(error = %err, "could not read the email settings");
                return match previous {
                    Some((_, sender)) => Ok(sender),
                    None => Err(MailError::Config),
                };
            }
        };
        let stamp = stored.as_ref().map(|s| s.updated_at);
        if let Some((old_stamp, sender)) = previous
            && old_stamp == stamp
        {
            self.store(stamp, sender.clone());
            return Ok(sender);
        }
        let config = match &stored {
            Some(s) => smtp_config(s, &self.secrets).map_err(|err| {
                tracing::warn!(error = %err, "the saved email settings can't be used");
                MailError::Config
            })?,
            None => self.fallback.clone(),
        };
        let sender = SmtpMailSender::new(&config)?;
        self.store(stamp, sender.clone());
        Ok(sender)
    }
}

#[async_trait]
impl MailSender for DynamicMailer {
    async fn send(&self, mail: OutgoingMail) -> Result<(), MailError> {
        self.sender().await?.send(mail).await
    }
}

/// Readiness check against the SMTP server currently configured.
pub struct DynamicSmtpCheck {
    mailer: std::sync::Arc<DynamicMailer>,
}

impl DynamicSmtpCheck {
    #[must_use]
    pub fn new(mailer: std::sync::Arc<DynamicMailer>) -> Self {
        Self { mailer }
    }
}

#[async_trait]
impl DependencyCheck for DynamicSmtpCheck {
    fn name(&self) -> &'static str {
        "smtp"
    }

    async fn check(&self) -> Result<(), CheckError> {
        let sender = self
            .mailer
            .sender()
            .await
            .map_err(|_| CheckError("SMTP settings unusable".into()))?;
        if sender.test_connection().await {
            Ok(())
        } else {
            Err(CheckError("SMTP server unreachable".into()))
        }
    }
}
