//! Account flows against a real PostgreSQL database. Each test gets its own
//! freshly migrated database, which is dropped afterwards.
//!
//! ```text
//! pnpm infra:up
//! cargo test -p identity --test flows -- --ignored
//! ```

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;
use identity::IdentityError;
use identity::accounts::{Accounts, AccountsConfig, SignUp};
use identity::email;
use identity::password::OfflineList;
use identity::security::ClientInfo;
use identity::session;
use infrastructure::mail::{MailError, MailSender, OutgoingMail};
use sqlx::PgPool;
use uuid::Uuid;

// ---------- harness ----------

fn dotenv() -> &'static HashMap<String, String> {
    static VARS: OnceLock<HashMap<String, String>> = OnceLock::new();
    VARS.get_or_init(|| {
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.env"))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
    })
}

fn database_url() -> String {
    std::env::var("DATABASE_URL")
        .ok()
        .or_else(|| dotenv().get("DATABASE_URL").cloned())
        .unwrap_or_else(|| panic!("DATABASE_URL must be set"))
}

struct TestDb {
    admin: PgPool,
    name: String,
    pool: PgPool,
}

impl TestDb {
    async fn new() -> Self {
        let url = database_url();
        let admin = infrastructure::db::connect_lazy(&url, 2).unwrap_or_else(|e| panic!("{e}"));
        let name = format!("dhabok_idtest_{}", Uuid::now_v7().simple());
        // Audited: the name is a generated UUID in hex.
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
            .execute(&admin)
            .await
            .unwrap_or_else(|e| panic!("create db: {e}"));
        let base = url.rsplit_once('/').map(|(b, _)| b).unwrap_or_default();
        let owner = infrastructure::db::connect_lazy(&format!("{base}/{name}"), 2)
            .unwrap_or_else(|e| panic!("{e}"));
        infrastructure::db::run_migrations_serialized(&admin, &owner)
            .await
            .unwrap_or_else(|e| panic!("migrate: {e}"));
        owner.close().await;
        // The services run as the restricted application role, as in production.
        let pool = infrastructure::db::connect_app_lazy(&format!("{base}/{name}"), 5)
            .unwrap_or_else(|e| panic!("{e}"));
        Self { admin, name, pool }
    }

    async fn drop(self) {
        self.pool.close().await;
        let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP DATABASE IF EXISTS {} WITH (FORCE)",
            self.name
        )))
        .execute(&self.admin)
        .await;
    }
}

/// Captures sent mail instead of delivering it.
#[derive(Default, Clone)]
struct Outbox(Arc<Mutex<Vec<OutgoingMail>>>);

#[async_trait]
impl MailSender for Outbox {
    async fn send(&self, mail: OutgoingMail) -> Result<(), MailError> {
        if let Ok(mut v) = self.0.lock() {
            v.push(mail);
        }
        Ok(())
    }
}

impl Outbox {
    fn take(&self) -> Vec<OutgoingMail> {
        self.0
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default()
    }
}

fn accounts(pool: &PgPool) -> Accounts {
    Accounts::new(
        pool.clone(),
        Arc::new(OfflineList),
        AccountsConfig::new("http://localhost:6080"),
    )
}

fn signup(email: &str) -> SignUp {
    SignUp {
        email: email.into(),
        password: "a calm river runs at dawn".into(),
        display_name: "Rahim Uddin".into(),
        locale: Some("en".into()),
        invitation_token: None,
    }
}

/// Runs the outbox worker once and returns the delivered mail.
async fn deliver(pool: &PgPool, mailer: &Outbox) -> Vec<OutgoingMail> {
    email::process_due(pool, mailer, 50)
        .await
        .unwrap_or_else(|e| panic!("worker: {e}"));
    mailer.take()
}

/// Pulls the `token=` value out of a link in a mail body.
fn token_in(mail: &OutgoingMail) -> String {
    let body = &mail.text_body;
    let start = body
        .find("token=")
        .map(|i| i + 6)
        .unwrap_or_else(|| panic!("no token in {body}"));
    body[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

// ---------- tests ----------

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn sign_up_verify_sign_in_and_sign_out() {
    let db = TestDb::new().await;
    let svc = accounts(&db.pool);
    let mail = Outbox::default();

    svc.sign_up(signup("rahim@example.com"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let sent = deliver(&db.pool, &mail).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, "rahim@example.com");
    assert!(sent[0].subject.contains("Confirm your email"));
    assert!(
        sent[0]
            .text_body
            .contains("http://localhost:6080/verify-email?token=")
    );

    // Unverified accounts can't sign in, but only after a correct password.
    let early = svc
        .sign_in(
            "rahim@example.com",
            "a calm river runs at dawn".into(),
            &ClientInfo::default(),
        )
        .await;
    assert!(matches!(early, Err(IdentityError::EmailNotVerified)));

    let token = token_in(&sent[0]);
    let user = svc
        .verify_email(&token, &ClientInfo::default())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(user.email_verified);
    // The token works once.
    assert!(matches!(
        svc.verify_email(&token, &ClientInfo::default()).await,
        Err(IdentityError::InvalidToken)
    ));

    let (issued, user) = svc
        .sign_in(
            "RAHIM@example.com",
            "a calm river runs at dawn".into(),
            &ClientInfo {
                user_agent: Some("test-agent".into()),
                ..ClientInfo::default()
            },
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(user.email, "rahim@example.com");
    let current = session::authenticate(&db.pool, &issued.token, svc.config().sessions)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(current.user.id, user.id);
    assert!(current.csrf_matches(&issued.csrf_token));
    assert!(!current.csrf_matches(&identity::token::generate().plain));

    // Signing out revokes the session immediately.
    svc.sign_out(issued.session_id, user.id, &ClientInfo::default())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(
        session::authenticate(&db.pool, &issued.token, svc.config().sessions).await,
        Err(IdentityError::Unauthenticated)
    ));
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn wrong_password_and_unknown_email_look_the_same() {
    let db = TestDb::new().await;
    let svc = accounts(&db.pool);
    let mail = Outbox::default();
    svc.sign_up(signup("karim@example.com"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let token = token_in(&deliver(&db.pool, &mail).await[0]);
    svc.verify_email(&token, &ClientInfo::default())
        .await
        .unwrap_or_else(|e| panic!("{e}"));

    let wrong = svc
        .sign_in(
            "karim@example.com",
            "not the password at all".into(),
            &ClientInfo::default(),
        )
        .await;
    let unknown = svc
        .sign_in(
            "nobody@example.com",
            "a calm river runs at dawn".into(),
            &ClientInfo::default(),
        )
        .await;
    assert!(matches!(wrong, Err(IdentityError::InvalidCredentials)));
    assert!(matches!(unknown, Err(IdentityError::InvalidCredentials)));
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn signing_up_twice_does_not_reveal_the_account() {
    let db = TestDb::new().await;
    let svc = accounts(&db.pool);
    let mail = Outbox::default();
    svc.sign_up(signup("salma@example.com"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    deliver(&db.pool, &mail).await;

    // Same response; the owner gets an "account exists" mail instead.
    let again = svc.sign_up(signup("Salma@Example.com")).await;
    assert!(again.is_ok());
    let sent = deliver(&db.pool, &mail).await;
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].subject.contains("already have"),
        "{}",
        sent[0].subject
    );
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&db.pool)
        .await
        .unwrap_or(-1);
    assert_eq!(users, 1);
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn weak_passwords_are_rejected_at_sign_up() {
    let db = TestDb::new().await;
    let svc = accounts(&db.pool);
    for (pw, code) in [
        ("short", "too_short"),
        ("123456789012", "breached"),
        ("salma-secret-pass", "too_personal"),
    ] {
        let mut input = signup("salma@example.com");
        input.password = pw.into();
        match svc.sign_up(input).await {
            Err(IdentityError::Validation(v)) => assert_eq!(v[0].code, code, "{pw}"),
            other => panic!("{pw}: {other:?}"),
        }
    }
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn password_reset_revokes_every_session() {
    let db = TestDb::new().await;
    let svc = accounts(&db.pool);
    let mail = Outbox::default();
    svc.sign_up(signup("nadia@example.com"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    svc.verify_email(
        &token_in(&deliver(&db.pool, &mail).await[0]),
        &ClientInfo::default(),
    )
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    let (s1, _) = svc
        .sign_in(
            "nadia@example.com",
            "a calm river runs at dawn".into(),
            &ClientInfo::default(),
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (s2, _) = svc
        .sign_in(
            "nadia@example.com",
            "a calm river runs at dawn".into(),
            &ClientInfo::default(),
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));

    // Unknown emails get the same response and no mail.
    svc.forgot_password("ghost@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(deliver(&db.pool, &mail).await.is_empty());

    svc.forgot_password("nadia@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let reset_mail = deliver(&db.pool, &mail).await;
    assert_eq!(reset_mail.len(), 1);
    let token = token_in(&reset_mail[0]);

    // A weak new password is rejected without burning the token.
    assert!(matches!(
        svc.reset_password(&token, "123456789012".into(), &ClientInfo::default())
            .await,
        Err(IdentityError::Validation(_))
    ));
    svc.reset_password(
        &token,
        "the tide brings new shells".into(),
        &ClientInfo::default(),
    )
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(
        svc.reset_password(
            &token,
            "another fine passphrase".into(),
            &ClientInfo::default()
        )
        .await,
        Err(IdentityError::InvalidToken)
    ));

    for s in [&s1, &s2] {
        assert!(matches!(
            session::authenticate(&db.pool, &s.token, svc.config().sessions).await,
            Err(IdentityError::Unauthenticated)
        ));
    }
    let notice = deliver(&db.pool, &mail).await;
    assert!(notice[0].subject.contains("password was changed"));

    assert!(
        svc.sign_in(
            "nadia@example.com",
            "a calm river runs at dawn".into(),
            &ClientInfo::default()
        )
        .await
        .is_err()
    );
    assert!(
        svc.sign_in(
            "nadia@example.com",
            "the tide brings new shells".into(),
            &ClientInfo::default()
        )
        .await
        .is_ok()
    );
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn expired_tokens_and_sessions_are_refused() {
    let db = TestDb::new().await;
    let svc = accounts(&db.pool);
    let mail = Outbox::default();
    svc.sign_up(signup("tania@example.com"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let token = token_in(&deliver(&db.pool, &mail).await[0]);
    sqlx::query("UPDATE auth_tokens SET expires_at = now() - interval '1 second'")
        .execute(&db.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(
        svc.verify_email(&token, &ClientInfo::default()).await,
        Err(IdentityError::InvalidToken)
    ));

    // A fresh token after resending works.
    svc.resend_verification("tania@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    svc.verify_email(
        &token_in(&deliver(&db.pool, &mail).await[0]),
        &ClientInfo::default(),
    )
    .await
    .unwrap_or_else(|e| panic!("{e}"));

    let (s, _) = svc
        .sign_in(
            "tania@example.com",
            "a calm river runs at dawn".into(),
            &ClientInfo::default(),
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    sqlx::query("UPDATE sessions SET idle_expires_at = now() - interval '1 second'")
        .execute(&db.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(
        session::authenticate(&db.pool, &s.token, svc.config().sessions).await,
        Err(IdentityError::Unauthenticated)
    ));
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn emails_are_bangla_for_bangla_users_and_escape_names() {
    let db = TestDb::new().await;
    let svc = accounts(&db.pool);
    let mail = Outbox::default();
    let mut input = signup("rupa@example.com");
    input.locale = Some("bn-BD".into());
    input.display_name = "রূপা <b>".into();
    svc.sign_up(input).await.unwrap_or_else(|e| panic!("{e}"));
    let sent = deliver(&db.pool, &mail).await;
    assert!(
        sent[0].subject.contains("ইমেইল নিশ্চিত করুন"),
        "{}",
        sent[0].subject
    );
    let html = sent[0].html_body.clone().unwrap_or_default();
    assert!(html.contains("রূপা &lt;b&gt;"), "{html}");
    assert!(!html.contains("রূপা <b>"));
    // The payload with the single-use link is cleared after sending.
    let payload: serde_json::Value = sqlx::query_scalar("SELECT payload FROM system_email_outbox")
        .fetch_one(&db.pool)
        .await
        .unwrap_or_default();
    assert_eq!(payload, serde_json::json!({}));
    db.drop().await;
}

/// Mail server failures are retried with backoff, then marked failed.
#[derive(Default, Clone)]
struct BrokenMailer;

#[async_trait]
impl MailSender for BrokenMailer {
    async fn send(&self, _: OutgoingMail) -> Result<(), MailError> {
        Err(MailError::Build)
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn failed_sends_are_retried_then_given_up() {
    let db = TestDb::new().await;
    let svc = accounts(&db.pool);
    svc.sign_up(signup("omar@example.com"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    sqlx::query("UPDATE system_email_outbox SET max_attempts = 2")
        .execute(&db.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));

    let first = email::process_due(&db.pool, &BrokenMailer, 10)
        .await
        .unwrap_or_default();
    assert_eq!(first.retried, 1);
    // Not due yet: backoff pushed it into the future.
    let none = email::process_due(&db.pool, &BrokenMailer, 10)
        .await
        .unwrap_or_default();
    assert_eq!(none, email::PassReport::default());

    sqlx::query("UPDATE system_email_outbox SET next_attempt_at = now()")
        .execute(&db.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let second = email::process_due(&db.pool, &BrokenMailer, 10)
        .await
        .unwrap_or_default();
    assert_eq!(second.failed, 1);
    let status: String = sqlx::query_scalar("SELECT status FROM system_email_outbox")
        .fetch_one(&db.pool)
        .await
        .unwrap_or_default();
    assert_eq!(status, "failed");
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn retention_removes_only_long_expired_rows() {
    let db = TestDb::new().await;
    let svc = accounts(&db.pool);
    let mail = Outbox::default();
    svc.sign_up(signup("old@example.com"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let token = token_in(&deliver(&db.pool, &mail).await[0]);
    svc.verify_email(&token, &ClientInfo::default())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (fresh, _) = svc
        .sign_in(
            "old@example.com",
            "a calm river runs at dawn".into(),
            &ClientInfo::default(),
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (old, _) = svc
        .sign_in(
            "old@example.com",
            "a calm river runs at dawn".into(),
            &ClientInfo::default(),
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    // Age one session, the used token and the sent email past their retention.
    for sql in [
        "UPDATE sessions SET expires_at = now() - interval '31 days', idle_expires_at = now() - interval '31 days' WHERE id = $1",
    ] {
        sqlx::query(sql)
            .bind(old.session_id)
            .execute(&db.pool)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    }
    sqlx::query("UPDATE auth_tokens SET used_at = now() - interval '8 days'")
        .execute(&db.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    sqlx::query("UPDATE system_email_outbox SET created_at = now() - interval '31 days'")
        .execute(&db.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));

    let purged = identity::retention::purge_expired(&db.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        purged,
        identity::retention::Purged {
            sessions: 1,
            tokens: 1,
            emails: 1
        }
    );
    // The live session is untouched.
    assert!(
        session::authenticate(&db.pool, &fresh.token, svc.config().sessions)
            .await
            .is_ok()
    );
    // A second run finds nothing.
    let again = identity::retention::purge_expired(&db.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(again, identity::retention::Purged::default());
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn active_sessions_extend_their_idle_timeout_at_most_once_a_minute() {
    let db = TestDb::new().await;
    let svc = accounts(&db.pool);
    let mail = Outbox::default();
    svc.sign_up(signup("idle@example.com"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let token = token_in(&deliver(&db.pool, &mail).await[0]);
    svc.verify_email(&token, &ClientInfo::default())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (s, _) = svc
        .sign_in(
            "idle@example.com",
            "a calm river runs at dawn".into(),
            &ClientInfo::default(),
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let idle = |pool: PgPool| async move {
        sqlx::query_scalar::<_, bool>(
            "SELECT idle_expires_at > now() + interval '6 days' FROM sessions",
        )
        .fetch_one(&pool)
        .await
        .unwrap_or(false)
    };

    // Recently seen: a request doesn't write.
    sqlx::query("UPDATE sessions SET idle_expires_at = now() + interval '1 hour'")
        .execute(&db.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    session::authenticate(&db.pool, &s.token, svc.config().sessions)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        !idle(db.pool.clone()).await,
        "no write within a minute of the last one"
    );

    // Seen over a minute ago: the idle expiry slides forward.
    sqlx::query("UPDATE sessions SET last_seen_at = now() - interval '2 minutes'")
        .execute(&db.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    session::authenticate(&db.pool, &s.token, svc.config().sessions)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(idle(db.pool.clone()).await, "idle expiry extended");
    db.drop().await;
}
