//! Account flows: sign-up, email verification, sign-in, password reset.
//!
//! Enumeration safety (threat AUTH-2): sign-up, resend and forgot-password
//! always succeed from the caller's point of view, and do the same expensive
//! work (password hashing) whether or not the account exists. What differs is
//! only which email gets queued.

use std::time::Duration;

use serde_json::json;
use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use crate::email::{self, templates};
use crate::error::{FieldError, IdentityError};
use crate::password::{self, SharedBreachChecker};
use crate::security::{self, ClientInfo, actions};
use crate::session::{self, CurrentUser, IssuedSession, SessionPolicy};
use crate::token;

/// Settings for the account flows.
#[derive(Clone, Debug)]
pub struct AccountsConfig {
    /// Public URL of the web app, used to build links in emails.
    pub app_base_url: String,
    pub verify_ttl: Duration,
    pub reset_ttl: Duration,
    pub sessions: SessionPolicy,
}

impl AccountsConfig {
    #[must_use]
    pub fn new(app_base_url: impl Into<String>) -> Self {
        Self {
            app_base_url: app_base_url.into().trim_end_matches('/').to_owned(),
            verify_ttl: Duration::from_secs(24 * 3600),
            reset_ttl: Duration::from_secs(30 * 60),
            sessions: SessionPolicy::default(),
        }
    }
}

/// Sign-up input.
#[derive(Clone, Debug)]
pub struct SignUp {
    pub email: String,
    pub password: String,
    pub display_name: String,
    /// A language that is turned on; `None` for the default language.
    pub locale: Option<String>,
    /// The invitation token from the link the person followed, if any.
    /// Required when sign-up is invitation-only.
    pub invitation_token: Option<String>,
}

/// Someone Google vouched for, from the ID token.
#[derive(Clone, Debug)]
pub struct GoogleSignIn {
    /// Google's stable account ID.
    pub subject: String,
    /// Verified by Google.
    pub email: String,
    /// May be empty.
    pub name: String,
    /// A language that is turned on, for a new account.
    pub locale: Option<String>,
    /// The invitation token from the link the person followed, if any.
    pub invitation_token: Option<String>,
}

/// The account service.
#[derive(Clone)]
pub struct Accounts {
    pool: PgPool,
    breach: SharedBreachChecker,
    config: AccountsConfig,
}

/// Normalizes and validates an email address. Deliberately simple: the real
/// check is that the user can receive mail at it.
fn normalize_email(raw: &str) -> Option<String> {
    let email = raw.trim();
    let (local, domain) = email.split_once('@')?;
    let ok = email.len() <= 254
        && !local.is_empty()
        && local.len() <= 64
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !email.chars().any(|c| c.is_whitespace() || c.is_control())
        && email.matches('@').count() == 1;
    ok.then(|| email.to_owned())
}

fn validate_display_name(raw: &str) -> Option<String> {
    let name = raw.trim();
    let len = name.chars().count();
    ((1..=100).contains(&len) && !name.chars().any(char::is_control)).then(|| name.to_owned())
}

impl Accounts {
    #[must_use]
    pub fn new(pool: PgPool, breach: SharedBreachChecker, config: AccountsConfig) -> Self {
        Self {
            pool,
            breach,
            config,
        }
    }

    #[must_use]
    pub fn config(&self) -> &AccountsConfig {
        &self.config
    }

    fn link(&self, path: &str, token: &str) -> String {
        format!("{}{path}?token={token}", self.config.app_base_url)
    }

    /// Registers an account and queues a verification email. If the email is
    /// already registered, queues an "account exists" email instead and still
    /// returns `Ok`, so the response is identical.
    ///
    /// # Errors
    /// Validation errors for bad input; database errors.
    pub async fn sign_up(&self, input: SignUp) -> Result<(), IdentityError> {
        let mut problems = Vec::new();
        let email = normalize_email(&input.email);
        if email.is_none() {
            problems.push(FieldError {
                field: "email",
                code: "invalid",
            });
        }
        let display_name = validate_display_name(&input.display_name);
        if display_name.is_none() {
            problems.push(FieldError {
                field: "display_name",
                code: "invalid",
            });
        }
        let locale = match &input.locale {
            Some(code) => settings::language_enabled(&self.pool, code)
                .await
                .map_err(settings_error)?
                .then(|| code.clone()),
            None => settings::enabled_languages(&self.pool)
                .await
                .map_err(settings_error)?
                .into_iter()
                .find(|l| l.is_default)
                .map(|l| l.code),
        };
        if locale.is_none() {
            problems.push(FieldError {
                field: "locale",
                code: "invalid",
            });
        }
        let (Some(email), Some(display_name), Some(locale)) = (email, display_name, locale) else {
            return Err(IdentityError::Validation(problems));
        };
        if !problems.is_empty() {
            return Err(IdentityError::Validation(problems));
        }
        // Invitation-only: checked before anything reveals whether the email
        // has an account, so the answer is the same for everyone uninvited.
        let mode = settings::sign_up(&self.pool)
            .await
            .map_err(settings_error)?
            .mode;
        if mode == settings::SignUpMode::InviteOnly
            && !self
                .has_pending_invitation(&email, input.invitation_token.as_deref())
                .await?
        {
            return Err(IdentityError::SignUpClosed);
        }
        password::validate_new(&input.password, &email, &display_name, self.breach.as_ref())
            .await?;

        // Hash before looking the email up, so both paths cost the same.
        let password_hash = password::hash(input.password).await?;

        let mut tx = self.pool.begin().await?;
        if let Some(existing) = find_user_by_email(&mut tx, &email).await? {
            self.queue_account_exists(&mut tx, &existing).await?;
            tx.commit().await?;
            return Ok(());
        }

        let user_id = Uuid::now_v7();
        let inserted = sqlx::query(
            "INSERT INTO users (id, email, display_name, locale) VALUES ($1, $2, $3, $4)
             ON CONFLICT (email) DO NOTHING",
        )
        .bind(user_id)
        .bind(&email)
        .bind(&display_name)
        .bind(&locale)
        .execute(&mut *tx)
        .await?;
        if inserted.rows_affected() == 0 {
            // A concurrent sign-up won the race: treat it as "account exists".
            if let Some(existing) = find_user_by_email(&mut tx, &email).await? {
                self.queue_account_exists(&mut tx, &existing).await?;
            }
            tx.commit().await?;
            return Ok(());
        }
        sqlx::query(
            "INSERT INTO user_identities (id, user_id, provider, provider_subject, password_hash)
             VALUES ($1, $2, 'password', $2::text, $3)",
        )
        .bind(Uuid::now_v7())
        .bind(user_id)
        .bind(&password_hash)
        .execute(&mut *tx)
        .await?;

        self.queue_verification(&mut tx, user_id, &email, &display_name, &locale)
            .await?;
        tx.commit().await?;
        tracing::info!(user_id = %user_id, "account created");
        Ok(())
    }

    /// Whether `token` is a pending, unexpired invitation for `email`.
    /// Row-level security shows the app only the invitation whose token hash
    /// is set for the transaction, as when an invitation is accepted.
    async fn has_pending_invitation(
        &self,
        email: &str,
        token: Option<&str>,
    ) -> Result<bool, IdentityError> {
        let Some(token) = token.filter(|t| token::looks_valid(t)) else {
            return Ok(false);
        };
        let hash = token::hash(token);
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT set_config('app.invitation_token_hash', encode($1, 'hex'), true)")
            .bind(&hash)
            .execute(&mut *tx)
            .await?;
        let found: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM invitations
                             WHERE token_hash = $1 AND email = $2::citext
                               AND accepted_at IS NULL AND revoked_at IS NULL
                               AND expires_at > now())",
        )
        .bind(&hash)
        .bind(email)
        .fetch_one(&mut *tx)
        .await?;
        tx.rollback().await?;
        Ok(found)
    }

    async fn queue_account_exists(
        &self,
        conn: &mut PgConnection,
        user: &CurrentUser,
    ) -> Result<(), IdentityError> {
        let link = format!("{}/forgot-password", self.config.app_base_url);
        email::enqueue_system(
            conn,
            Some(user.id),
            templates::ACCOUNT_EXISTS,
            &user.locale,
            &user.email,
            json!({ "display_name": user.display_name, "link": link }),
        )
        .await?;
        Ok(())
    }

    async fn queue_verification(
        &self,
        conn: &mut PgConnection,
        user_id: Uuid,
        email_addr: &str,
        display_name: &str,
        locale: &str,
    ) -> Result<(), IdentityError> {
        let token = self
            .issue_token(conn, user_id, "verify_email", self.config.verify_ttl)
            .await?;
        email::enqueue_system(
            conn,
            Some(user_id),
            templates::VERIFY_EMAIL,
            locale,
            email_addr,
            json!({
                "display_name": display_name,
                "link": self.link("/verify-email", &token),
                "expires_minutes": (self.config.verify_ttl.as_secs() / 60).to_string(),
            }),
        )
        .await?;
        Ok(())
    }

    /// Invalidates earlier unused tokens of the same purpose, then issues a new one.
    async fn issue_token(
        &self,
        conn: &mut PgConnection,
        user_id: Uuid,
        purpose: &str,
        ttl: Duration,
    ) -> Result<String, IdentityError> {
        sqlx::query(
            "UPDATE auth_tokens SET used_at = now()
              WHERE user_id = $1 AND purpose = $2 AND used_at IS NULL",
        )
        .bind(user_id)
        .bind(purpose)
        .execute(&mut *conn)
        .await?;
        let token = token::generate();
        sqlx::query(
            "INSERT INTO auth_tokens (id, user_id, purpose, token_hash, expires_at)
             VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5))",
        )
        .bind(Uuid::now_v7())
        .bind(user_id)
        .bind(purpose)
        .bind(&token.hash)
        .bind(ttl.as_secs_f64())
        .execute(&mut *conn)
        .await?;
        Ok(token.plain)
    }

    /// Consumes a token atomically: it works exactly once, before it expires.
    async fn consume_token(
        conn: &mut PgConnection,
        plain: &str,
        purpose: &str,
    ) -> Result<Uuid, IdentityError> {
        if !token::looks_valid(plain) {
            return Err(IdentityError::InvalidToken);
        }
        sqlx::query_scalar(
            "UPDATE auth_tokens SET used_at = now()
              WHERE token_hash = $1 AND purpose = $2 AND used_at IS NULL AND expires_at > now()
             RETURNING user_id",
        )
        .bind(token::hash(plain))
        .bind(purpose)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(IdentityError::InvalidToken)
    }

    /// Marks the email verified.
    ///
    /// # Errors
    /// `InvalidToken` for unknown, used or expired tokens.
    pub async fn verify_email(
        &self,
        plain: &str,
        client: &ClientInfo,
    ) -> Result<CurrentUser, IdentityError> {
        let mut tx = self.pool.begin().await?;
        let user_id = Self::consume_token(&mut tx, plain, "verify_email").await?;
        sqlx::query(
            "UPDATE users SET email_verified_at = COALESCE(email_verified_at, now()), updated_at = now()
              WHERE id = $1",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        security::record(
            &self.pool,
            Some(user_id),
            actions::EMAIL_VERIFIED,
            true,
            client,
        )
        .await;
        session::load_user(&self.pool, user_id)
            .await?
            .ok_or(IdentityError::InvalidToken)
    }

    /// Sends a fresh verification email if the account exists and isn't
    /// verified. Always returns `Ok` for a well-formed email.
    ///
    /// # Errors
    /// Validation error for a malformed email; database errors.
    pub async fn resend_verification(&self, raw_email: &str) -> Result<(), IdentityError> {
        let email = normalize_email(raw_email).ok_or(IdentityError::field("email", "invalid"))?;
        let mut tx = self.pool.begin().await?;
        if let Some(user) = find_user_by_email(&mut tx, &email).await?
            && !user.email_verified
        {
            self.queue_verification(
                &mut tx,
                user.id,
                &user.email,
                &user.display_name,
                &user.locale,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Signs in with email and password.
    ///
    /// # Errors
    /// `InvalidCredentials` for a wrong email or password or a disabled
    /// account (indistinguishable), `EmailNotVerified` after a correct
    /// password on an unverified account.
    pub async fn sign_in(
        &self,
        raw_email: &str,
        password_input: String,
        client: &ClientInfo,
    ) -> Result<(IssuedSession, CurrentUser), IdentityError> {
        let email = normalize_email(raw_email);
        let row = match &email {
            Some(email) => {
                sqlx::query(
                    "SELECT u.id, u.status, i.password_hash
                   FROM users u
                   LEFT JOIN user_identities i ON i.user_id = u.id AND i.provider = 'password'
                  WHERE u.email = $1::citext",
                )
                .bind(email)
                .fetch_optional(&self.pool)
                .await?
            }
            None => None,
        };
        let (user_id, active, stored) = match &row {
            Some(r) => (
                Some(r.try_get::<Uuid, _>("id")?),
                r.try_get::<String, _>("status")? == "active",
                r.try_get::<Option<String>, _>("password_hash")?,
            ),
            None => (None, false, None),
        };
        let password_ok = password::verify(password_input, stored).await;
        let Some(user_id) = user_id.filter(|_| password_ok && active) else {
            security::record(&self.pool, user_id, actions::SIGN_IN, false, client).await;
            return Err(IdentityError::InvalidCredentials);
        };
        let user = session::load_user(&self.pool, user_id)
            .await?
            .ok_or(IdentityError::InvalidCredentials)?;
        if !user.email_verified {
            return Err(IdentityError::EmailNotVerified);
        }
        let mut conn = self.pool.acquire().await?;
        let issued = session::create(
            &mut conn,
            user_id,
            client.ip,
            client.user_agent.as_deref(),
            self.config.sessions,
        )
        .await?;
        security::record(&self.pool, Some(user_id), actions::SIGN_IN, true, client).await;
        tracing::info!(user_id = %user_id, session_id = %issued.session_id, "signed in");
        Ok((issued, user))
    }

    /// Signs in with Google. Finds the account by its Google identity, else
    /// by the verified email (linking Google to it), else creates one, unless
    /// sign-up is invitation-only and there is no invitation.
    ///
    /// Linking to an account whose email was never verified also drops its
    /// password and signs out its sessions: whoever set them never proved
    /// they own the address, and Google just did.
    ///
    /// # Errors
    /// `InvalidCredentials` for a disabled account or an unusable email;
    /// `SignUpClosed`; database errors.
    pub async fn sign_in_google(
        &self,
        input: GoogleSignIn,
        client: &ClientInfo,
    ) -> Result<(IssuedSession, CurrentUser), IdentityError> {
        let email = normalize_email(&input.email).ok_or(IdentityError::InvalidCredentials)?;
        let mut tx = self.pool.begin().await?;
        let by_subject: Option<Uuid> = sqlx::query_scalar(
            "SELECT user_id FROM user_identities WHERE provider = 'google' AND provider_subject = $1",
        )
        .bind(&input.subject)
        .fetch_optional(&mut *tx)
        .await?;
        let mut linked = false;
        let user_id = if let Some(id) = by_subject {
            id
        } else if let Some(existing) = find_user_by_email(&mut tx, &email).await? {
            if !existing.email_verified {
                sqlx::query(
                    "DELETE FROM user_identities WHERE user_id = $1 AND provider = 'password'",
                )
                .bind(existing.id)
                .execute(&mut *tx)
                .await?;
                session::revoke_all(&mut tx, existing.id, None).await?;
            }
            sqlx::query(
                "INSERT INTO user_identities (id, user_id, provider, provider_subject)
                 VALUES ($1, $2, 'google', $3)
                 ON CONFLICT (user_id, provider)
                 DO UPDATE SET provider_subject = EXCLUDED.provider_subject, updated_at = now()",
            )
            .bind(Uuid::now_v7())
            .bind(existing.id)
            .bind(&input.subject)
            .execute(&mut *tx)
            .await?;
            linked = true;
            existing.id
        } else {
            self.create_google_account(&mut tx, &email, &input).await?
        };
        // Google vouches for the address.
        sqlx::query(
            "UPDATE users SET email_verified_at = COALESCE(email_verified_at, now()), updated_at = now()
              WHERE id = $1",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if linked {
            security::record(
                &self.pool,
                Some(user_id),
                actions::GOOGLE_LINKED,
                true,
                client,
            )
            .await;
        }

        let active: bool = sqlx::query_scalar("SELECT status = 'active' FROM users WHERE id = $1")
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?
            .unwrap_or(false);
        if !active {
            security::record(
                &self.pool,
                Some(user_id),
                actions::GOOGLE_SIGN_IN,
                false,
                client,
            )
            .await;
            return Err(IdentityError::InvalidCredentials);
        }
        let user = session::load_user(&self.pool, user_id)
            .await?
            .ok_or(IdentityError::InvalidCredentials)?;
        let mut conn = self.pool.acquire().await?;
        let issued = session::create(
            &mut conn,
            user_id,
            client.ip,
            client.user_agent.as_deref(),
            self.config.sessions,
        )
        .await?;
        security::record(
            &self.pool,
            Some(user_id),
            actions::GOOGLE_SIGN_IN,
            true,
            client,
        )
        .await;
        tracing::info!(user_id = %user_id, session_id = %issued.session_id, "signed in with Google");
        Ok((issued, user))
    }

    async fn create_google_account(
        &self,
        tx: &mut PgConnection,
        email: &str,
        input: &GoogleSignIn,
    ) -> Result<Uuid, IdentityError> {
        let mode = settings::sign_up(&self.pool)
            .await
            .map_err(settings_error)?
            .mode;
        if mode == settings::SignUpMode::InviteOnly
            && !self
                .has_pending_invitation(email, input.invitation_token.as_deref())
                .await?
        {
            return Err(IdentityError::SignUpClosed);
        }
        let languages = settings::enabled_languages(&self.pool)
            .await
            .map_err(settings_error)?;
        let locale = languages
            .iter()
            .find(|l| input.locale.as_deref() == Some(l.code.as_str()))
            .or_else(|| languages.iter().find(|l| l.is_default))
            .or_else(|| languages.first())
            .map_or_else(|| "en".to_owned(), |l| l.code.clone());
        let display_name = validate_display_name(&input.name)
            .or_else(|| validate_display_name(email.split('@').next().unwrap_or_default()))
            .unwrap_or_else(|| "User".to_owned());
        let user_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO users (id, email, display_name, locale, email_verified_at)
             VALUES ($1, $2, $3, $4, now())",
        )
        .bind(user_id)
        .bind(email)
        .bind(&display_name)
        .bind(&locale)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO user_identities (id, user_id, provider, provider_subject)
             VALUES ($1, $2, 'google', $3)",
        )
        .bind(Uuid::now_v7())
        .bind(user_id)
        .bind(&input.subject)
        .execute(&mut *tx)
        .await?;
        tracing::info!(user_id = %user_id, "account created with Google");
        Ok(user_id)
    }

    /// Queues a reset email if the account exists. Always `Ok` for a
    /// well-formed email.
    ///
    /// # Errors
    /// Validation error for a malformed email; database errors.
    pub async fn forgot_password(&self, raw_email: &str) -> Result<(), IdentityError> {
        let email = normalize_email(raw_email).ok_or(IdentityError::field("email", "invalid"))?;
        let mut tx = self.pool.begin().await?;
        if let Some(user) = find_user_by_email(&mut tx, &email).await? {
            let token = self
                .issue_token(&mut tx, user.id, "reset_password", self.config.reset_ttl)
                .await?;
            email::enqueue_system(
                &mut tx,
                Some(user.id),
                templates::RESET_PASSWORD,
                &user.locale,
                &user.email,
                json!({
                    "display_name": user.display_name,
                    "link": self.link("/reset-password", &token),
                    "expires_minutes": (self.config.reset_ttl.as_secs() / 60).to_string(),
                }),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Sets a new password with a reset token, signs out every session and
    /// sends a "password changed" notice. Proves inbox control, so it also
    /// marks the email verified.
    ///
    /// # Errors
    /// `InvalidToken`, or a validation error for a weak password.
    pub async fn reset_password(
        &self,
        plain: &str,
        new_password: String,
        client: &ClientInfo,
    ) -> Result<(), IdentityError> {
        if !token::looks_valid(plain) {
            return Err(IdentityError::InvalidToken);
        }
        // Peek (without consuming) to validate the password against the user's
        // details first, so a weak password doesn't burn the token.
        let user_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT user_id FROM auth_tokens
              WHERE token_hash = $1 AND purpose = 'reset_password' AND used_at IS NULL AND expires_at > now()",
        )
        .bind(token::hash(plain))
        .fetch_optional(&self.pool)
        .await?;
        let user_id = user_id.ok_or(IdentityError::InvalidToken)?;
        let user = session::load_user(&self.pool, user_id)
            .await?
            .ok_or(IdentityError::InvalidToken)?;
        password::validate_new(
            &new_password,
            &user.email,
            &user.display_name,
            self.breach.as_ref(),
        )
        .await?;
        let password_hash = password::hash(new_password).await?;

        let mut tx = self.pool.begin().await?;
        let consumed = Self::consume_token(&mut tx, plain, "reset_password").await?;
        if consumed != user_id {
            return Err(IdentityError::InvalidToken);
        }
        sqlx::query(
            "INSERT INTO user_identities (id, user_id, provider, provider_subject, password_hash)
             VALUES ($1, $2, 'password', $2::text, $3)
             ON CONFLICT (user_id, provider)
             DO UPDATE SET password_hash = EXCLUDED.password_hash, updated_at = now()",
        )
        .bind(Uuid::now_v7())
        .bind(user_id)
        .bind(&password_hash)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE users SET email_verified_at = COALESCE(email_verified_at, now()), updated_at = now()
              WHERE id = $1",
        )
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
        let revoked = session::revoke_all(&mut tx, user_id, None).await?;
        email::enqueue_system(
            &mut tx,
            Some(user_id),
            templates::PASSWORD_CHANGED,
            &user.locale,
            &user.email,
            json!({
                "display_name": user.display_name,
                "link": format!("{}/forgot-password", self.config.app_base_url),
            }),
        )
        .await?;
        tx.commit().await?;
        security::record(
            &self.pool,
            Some(user_id),
            actions::PASSWORD_RESET,
            true,
            client,
        )
        .await;
        tracing::info!(user_id = %user_id, revoked_sessions = revoked, "password reset");
        Ok(())
    }

    /// Signs out one session.
    ///
    /// # Errors
    /// Returns a database error.
    pub async fn sign_out(
        &self,
        session_id: Uuid,
        user_id: Uuid,
        client: &ClientInfo,
    ) -> Result<(), IdentityError> {
        session::revoke(&self.pool, session_id).await?;
        security::record(&self.pool, Some(user_id), actions::SIGN_OUT, true, client).await;
        Ok(())
    }
}

async fn find_user_by_email(
    conn: &mut PgConnection,
    email: &str,
) -> Result<Option<CurrentUser>, sqlx::Error> {
    let row = sqlx::query(
        "SELECT id, email::text AS email, display_name, locale, email_verified_at IS NOT NULL AS verified
           FROM users WHERE email = $1::citext",
    )
    .bind(email)
    .fetch_optional(conn)
    .await?;
    row.map(|r| {
        Ok(CurrentUser {
            id: r.try_get("id")?,
            email: r.try_get("email")?,
            display_name: r.try_get("display_name")?,
            locale: r.try_get("locale")?,
            email_verified: r.try_get("verified")?,
        })
    })
    .transpose()
}

fn settings_error(err: settings::SettingsError) -> IdentityError {
    match err {
        settings::SettingsError::Database(e) => IdentityError::Database(e),
        other => {
            tracing::error!(error = %other, "platform settings unreadable");
            IdentityError::Database(sqlx::Error::Protocol(other.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_normalization() {
        assert_eq!(
            normalize_email("  Rahim@Example.com "),
            Some("Rahim@Example.com".into())
        );
        for bad in [
            "",
            "no-at",
            "a@b",
            "a@@b.com",
            "a b@c.com",
            "@c.com",
            "a@.com",
            "a@c.com.",
            "a@c_d.com",
        ] {
            assert_eq!(normalize_email(bad), None, "{bad}");
        }
    }

    #[test]
    fn display_name_rules() {
        assert_eq!(
            validate_display_name("  রহিম উদ্দিন "),
            Some("রহিম উদ্দিন".into())
        );
        assert_eq!(validate_display_name("   "), None);
        assert_eq!(validate_display_name(&"x".repeat(101)), None);
        assert_eq!(validate_display_name("bad\u{0007}name"), None);
    }
}
