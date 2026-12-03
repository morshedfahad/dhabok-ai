//! Provider-neutral outgoing email over SMTP (ADR-006). Mailpit captures mail
//! locally. Templates and queued sending arrive in Phase 2.

use std::fmt;

use async_trait::async_trait;
use lettre::message::{Mailbox, MultiPart, SinglePart, header::ContentType};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

use crate::health::{CheckError, DependencyCheck};

/// Errors from sending mail. Messages never contain credentials.
#[derive(Debug, thiserror::Error)]
pub enum MailError {
    #[error("invalid address")]
    InvalidAddress,
    #[error("could not build the message")]
    Build,
    #[error("SMTP delivery failed")]
    Transport(#[source] lettre::transport::smtp::Error),
    #[error("invalid SMTP configuration")]
    Config,
}

/// One outgoing email.
#[derive(Clone, Debug)]
pub struct OutgoingMail {
    pub to: String,
    pub subject: String,
    pub text_body: String,
    pub html_body: Option<String>,
}

/// The mail interface the application depends on.
#[async_trait]
pub trait MailSender: Send + Sync {
    async fn send(&self, mail: OutgoingMail) -> Result<(), MailError>;
}

/// How the SMTP connection is secured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmtpSecurity {
    /// Plain connection. Only for a local mail catcher such as Mailpit.
    None,
    StartTls,
    Tls,
}

impl SmtpSecurity {
    /// The setting's name: `none`, `starttls` or `tls`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::StartTls => "starttls",
            Self::Tls => "tls",
        }
    }

    /// Reads a setting name from [`SmtpSecurity::as_str`].
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "starttls" => Some(Self::StartTls),
            "tls" => Some(Self::Tls),
            _ => None,
        }
    }
}

/// SMTP settings.
#[derive(Clone)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    pub username: Option<String>,
    pub password: Option<String>,
    pub from: String,
}

impl fmt::Debug for SmtpConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SmtpConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .field("username", &self.username.as_ref().map(|_| "[redacted]"))
            .field("password", &self.password.as_ref().map(|_| "[redacted]"))
            .field("from", &self.from)
            .finish()
    }
}

/// `MailSender` over SMTP.
#[derive(Clone)]
pub struct SmtpMailSender {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl SmtpMailSender {
    /// # Errors
    /// Returns an error if the host or sender address is invalid.
    pub fn new(config: &SmtpConfig) -> Result<Self, MailError> {
        let builder = match config.security {
            SmtpSecurity::None => {
                AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&config.host)
            }
            SmtpSecurity::StartTls => {
                AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&config.host)
                    .map_err(|_| MailError::Config)?
            }
            SmtpSecurity::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(&config.host)
                .map_err(|_| MailError::Config)?,
        };
        let mut builder = builder.port(config.port);
        if let (Some(user), Some(pass)) = (&config.username, &config.password) {
            builder = builder.credentials(Credentials::new(user.clone(), pass.clone()));
        }
        let from = config
            .from
            .parse::<Mailbox>()
            .map_err(|_| MailError::InvalidAddress)?;
        Ok(Self {
            transport: builder.build(),
            from,
        })
    }

    /// Opens a connection and says hello. `false` when the server can't be
    /// reached or refuses the connection.
    pub async fn test_connection(&self) -> bool {
        matches!(self.transport.test_connection().await, Ok(true))
    }
}

#[async_trait]
impl MailSender for SmtpMailSender {
    async fn send(&self, mail: OutgoingMail) -> Result<(), MailError> {
        let to = mail
            .to
            .parse::<Mailbox>()
            .map_err(|_| MailError::InvalidAddress)?;
        let builder = Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject(mail.subject);
        let message = match mail.html_body {
            Some(html) => {
                builder.multipart(MultiPart::alternative_plain_html(mail.text_body, html))
            }
            None => builder.singlepart(
                SinglePart::builder()
                    .header(ContentType::TEXT_PLAIN)
                    .body(mail.text_body),
            ),
        }
        .map_err(|_| MailError::Build)?;
        self.transport
            .send(message)
            .await
            .map(|_| ())
            .map_err(MailError::Transport)
    }
}

/// Readiness check: opens an SMTP connection and says hello.
pub struct SmtpCheck {
    sender: SmtpMailSender,
}

impl SmtpCheck {
    #[must_use]
    pub fn new(sender: SmtpMailSender) -> Self {
        Self { sender }
    }
}

#[async_trait]
impl DependencyCheck for SmtpCheck {
    fn name(&self) -> &'static str {
        "smtp"
    }

    async fn check(&self) -> Result<(), CheckError> {
        if self.sender.test_connection().await {
            Ok(())
        } else {
            Err(CheckError("SMTP server unreachable".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_hides_credentials() {
        let cfg = SmtpConfig {
            host: "localhost".into(),
            port: 1025,
            security: SmtpSecurity::None,
            username: Some("user-secret".into()),
            password: Some("pass-secret".into()),
            from: "Dhabok AI <no-reply@localhost>".into(),
        };
        let out = format!("{cfg:?}");
        assert!(!out.contains("user-secret") && !out.contains("pass-secret"));
    }

    #[test]
    fn security_names_round_trip() {
        for s in [
            SmtpSecurity::None,
            SmtpSecurity::StartTls,
            SmtpSecurity::Tls,
        ] {
            assert_eq!(SmtpSecurity::parse(s.as_str()), Some(s));
        }
        assert_eq!(SmtpSecurity::parse("ssl"), None);
    }

    #[test]
    fn invalid_sender_is_rejected() {
        let cfg = SmtpConfig {
            host: "localhost".into(),
            port: 1025,
            security: SmtpSecurity::None,
            username: None,
            password: None,
            from: "not an address".into(),
        };
        assert!(matches!(
            SmtpMailSender::new(&cfg),
            Err(MailError::InvalidAddress)
        ));
    }
}
