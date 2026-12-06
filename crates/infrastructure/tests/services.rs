//! Integration tests against real PostgreSQL, Redis, SeaweedFS and Mailpit.
//!
//! They are `#[ignore]`d so `cargo test` works without Docker. Run them with
//! the Compose services up:
//!
//! ```text
//! pnpm infra:up
//! cargo test -p infrastructure --test services -- --ignored
//! ```
//!
//! Settings come from the environment, falling back to the repository's `.env`.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use bytes::Bytes;
use infrastructure::DependencyCheck;
use infrastructure::cache::RedisCheck;
use infrastructure::db::{self, MIGRATOR, PostgresCheck};
use infrastructure::mail::{
    MailSender, OutgoingMail, SmtpCheck, SmtpConfig, SmtpMailSender, SmtpSecurity,
};
use infrastructure::storage::{
    MAX_PRESIGN_TTL, ObjectKey, ObjectStore, S3Config, S3ObjectStore, StorageError,
};
use uuid::Uuid;

fn dotenv() -> &'static HashMap<String, String> {
    static VARS: OnceLock<HashMap<String, String>> = OnceLock::new();
    VARS.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.env");
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
    })
}

fn var(key: &str) -> String {
    std::env::var(key)
        .ok()
        .or_else(|| dotenv().get(key).cloned())
        .unwrap_or_else(|| panic!("{key} must be set (see .env.example)"))
}

fn s3_config() -> S3Config {
    S3Config {
        endpoint: var("S3_ENDPOINT"),
        region: var("S3_REGION"),
        bucket: var("S3_BUCKET"),
        access_key_id: var("S3_ACCESS_KEY_ID"),
        secret_access_key: var("S3_SECRET_ACCESS_KEY"),
        allow_http: true,
    }
}

fn smtp_config() -> SmtpConfig {
    SmtpConfig {
        host: var("SMTP_HOST"),
        port: var("SMTP_PORT").parse().unwrap_or(1025),
        security: SmtpSecurity::None,
        username: None,
        password: None,
        from: var("MAIL_FROM"),
    }
}

/// Replaces the database name in a PostgreSQL URL.
fn with_database(url: &str, name: &str) -> String {
    match url.rsplit_once('/') {
        Some((base, _)) => format!("{base}/{name}"),
        None => panic!("DATABASE_URL has no database name"),
    }
}

// ---------- PostgreSQL ----------

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn migrations_apply_to_an_empty_database_and_rerun_as_a_no_op() {
    let admin = db::connect_lazy(&var("DATABASE_URL"), 2).unwrap_or_else(|e| panic!("{e}"));
    // Audited dynamic SQL: the name is built only from a generated UUID in
    // hex, so it can't carry injected SQL. CREATE DATABASE can't take a bind
    // parameter.
    let name = format!("dhabok_migtest_{}", Uuid::now_v7().simple());
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .execute(&admin)
        .await
        .unwrap_or_else(|e| panic!("create db: {e}"));

    let pool = db::connect_lazy(&with_database(&var("DATABASE_URL"), &name), 2)
        .unwrap_or_else(|e| panic!("{e}"));
    let outcome = async {
        db::run_migrations_serialized(&admin, &pool).await?;
        db::run_migrations(&pool).await?; // second run must be a no-op
        let applied: i64 =
            sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE success")
                .fetch_one(&pool)
                .await?;
        let citext: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'citext')",
        )
        .fetch_one(&pool)
        .await?;
        Ok::<_, Box<dyn std::error::Error>>((applied, citext))
    }
    .await;
    pool.close().await;
    let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
        "DROP DATABASE IF EXISTS {name} WITH (FORCE)"
    )))
    .execute(&admin)
    .await;

    let (applied, citext) = outcome.unwrap_or_else(|e| panic!("migration run: {e}"));
    assert_eq!(
        applied,
        i64::try_from(MIGRATOR.iter().count()).unwrap_or(-1)
    );
    assert!(citext, "citext extension installed");
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn postgres_check_reports_up() {
    let pool = db::connect_lazy(&var("DATABASE_URL"), 2).unwrap_or_else(|e| panic!("{e}"));
    assert!(PostgresCheck::new(pool).check().await.is_ok());
}

#[tokio::test]
#[ignore = "needs nothing listening on port 1"]
async fn postgres_check_reports_down_without_leaking_the_url() {
    let pool = db::connect_lazy("postgres://user:pw-secret@127.0.0.1:1/none", 1)
        .unwrap_or_else(|e| panic!("{e}"));
    let err = PostgresCheck::new(pool)
        .check()
        .await
        .err()
        .map(|e| e.to_string());
    let msg = err.unwrap_or_default();
    assert!(!msg.is_empty());
    assert!(!msg.contains("pw-secret"));
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn role_logins_are_checked_on_every_connection() {
    let owner_url = var("DATABASE_URL");
    let owner = db::connect_lazy(&owner_url, 2).unwrap_or_else(|e| panic!("{e}"));

    // A plain login role passes the check.
    let role: &'static str = format!("dhabok_login_check_{}", Uuid::now_v7().simple()).leak();
    let password = Uuid::now_v7().simple().to_string();
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE ROLE {role} LOGIN PASSWORD '{password}'"
    )))
    .execute(&owner)
    .await
    .unwrap_or_else(|e| panic!("create role: {e}"));
    let (scheme, rest) = owner_url.split_once("://").unwrap_or_else(|| panic!("url"));
    let (_, host) = rest.split_once('@').unwrap_or_else(|| panic!("url"));
    let limited_url = format!("{scheme}://{role}:{password}@{host}");
    let limited = db::connect_login_lazy(&limited_url, 1, role).unwrap_or_else(|e| panic!("{e}"));
    let ok = sqlx::query_scalar::<_, String>("SELECT current_user::text")
        .fetch_one(&limited)
        .await;
    limited.close().await;

    // The owner login posing as the app role is refused: it could switch back.
    let posing =
        db::connect_login_lazy(&owner_url, 1, db::APP_ROLE).unwrap_or_else(|e| panic!("{e}"));
    let refused = sqlx::query("SELECT 1").execute(&posing).await;

    // So is a login that is a member of the owner (a superuser here).
    let owner_name: String = sqlx::query_scalar("SELECT session_user::text")
        .fetch_one(&owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "GRANT \"{owner_name}\" TO {role}"
    )))
    .execute(&owner)
    .await
    .unwrap_or_else(|e| panic!("grant: {e}"));
    let member = db::connect_login_lazy(&limited_url, 1, role).unwrap_or_else(|e| panic!("{e}"));
    let escalating = sqlx::query("SELECT 1").execute(&member).await;
    member.close().await;

    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP ROLE {role}")))
        .execute(&owner)
        .await
        .unwrap_or_else(|e| panic!("drop role: {e}"));

    assert_eq!(ok.unwrap_or_else(|e| panic!("limited login: {e}")), role);
    assert!(refused.is_err(), "the owner login must be refused");
    assert!(
        escalating.is_err(),
        "a login that can become the owner must be refused"
    );
}

// ---------- Redis ----------

#[tokio::test]
#[ignore = "needs Redis (pnpm infra:up)"]
async fn redis_check_reports_up() {
    let check = RedisCheck::new(&var("REDIS_URL")).unwrap_or_else(|e| panic!("{e}"));
    assert!(check.check().await.is_ok());
}

// ---------- Object storage ----------

#[tokio::test]
#[ignore = "needs SeaweedFS (pnpm infra:up)"]
async fn objects_round_trip_through_the_s3_api() {
    let store = S3ObjectStore::new(&s3_config()).unwrap_or_else(|e| panic!("{e}"));
    let key = ObjectKey::workspace(Uuid::now_v7(), Uuid::now_v7(), "test", Uuid::now_v7())
        .unwrap_or_else(|e| panic!("{e}"));

    store
        .put(&key, Bytes::from_static(b"hello dhabok"), "text/plain")
        .await
        .unwrap_or_else(|e| panic!("put: {e:?}"));
    let info = store
        .head(&key)
        .await
        .unwrap_or_else(|e| panic!("head: {e:?}"));
    assert_eq!(info.map(|i| i.size), Some(12));
    let body = store
        .get(&key)
        .await
        .unwrap_or_else(|e| panic!("get: {e:?}"));
    assert_eq!(body, Bytes::from_static(b"hello dhabok"));

    store
        .delete(&key)
        .await
        .unwrap_or_else(|e| panic!("delete: {e:?}"));
    assert!(matches!(store.head(&key).await, Ok(None)));
    assert!(matches!(store.get(&key).await, Err(StorageError::NotFound)));
    // Deleting a missing object is not an error.
    assert!(store.delete(&key).await.is_ok());
}

#[tokio::test]
#[ignore = "needs SeaweedFS (pnpm infra:up)"]
async fn presigned_urls_allow_upload_and_download_without_credentials() {
    let store = S3ObjectStore::new(&s3_config()).unwrap_or_else(|e| panic!("{e}"));
    let key = ObjectKey::platform("test", Uuid::now_v7()).unwrap_or_else(|e| panic!("{e}"));
    let ttl = Duration::from_secs(60);
    let http = reqwest::Client::new();

    let put_url = store
        .presign_put(&key, ttl)
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    let put = http.put(&put_url).body("via presigned url").send().await;
    assert!(put.is_ok_and(|r| r.status().is_success()), "presigned PUT");

    let get_url = store
        .presign_get(&key, ttl)
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    let body = match http.get(&get_url).send().await {
        Ok(r) => r.text().await.unwrap_or_default(),
        Err(e) => panic!("presigned GET: {e}"),
    };
    assert_eq!(body, "via presigned url");

    // A URL without a signature is refused: the bucket is private.
    let unsigned = get_url.split('?').next().unwrap_or_default();
    let status = http.get(unsigned).send().await.map(|r| r.status().as_u16());
    assert!(
        matches!(status, Ok(s) if s == 403 || s == 401),
        "got {status:?}"
    );

    let _ = store.delete(&key).await;
}

#[tokio::test]
#[ignore = "needs SeaweedFS (pnpm infra:up)"]
async fn presigned_url_lifetime_is_capped() {
    let store = S3ObjectStore::new(&s3_config()).unwrap_or_else(|e| panic!("{e}"));
    let key = ObjectKey::platform("test", Uuid::now_v7()).unwrap_or_else(|e| panic!("{e}"));
    let too_long = MAX_PRESIGN_TTL + Duration::from_secs(1);
    assert!(matches!(
        store.presign_get(&key, too_long).await,
        Err(StorageError::TtlTooLong)
    ));
}

#[tokio::test]
#[ignore = "needs SeaweedFS (pnpm infra:up)"]
async fn storage_check_reports_up() {
    let store = S3ObjectStore::new(&s3_config()).unwrap_or_else(|e| panic!("{e}"));
    let check = infrastructure::storage::StorageCheck::new(store);
    assert!(check.check().await.is_ok());
}

// ---------- Mail ----------

#[tokio::test]
#[ignore = "needs Mailpit (pnpm infra:up)"]
async fn mail_is_delivered_to_mailpit() {
    let sender = SmtpMailSender::new(&smtp_config()).unwrap_or_else(|e| panic!("{e}"));
    assert!(SmtpCheck::new(sender.clone()).check().await.is_ok());

    let subject = format!("Phase 1 test {}", Uuid::now_v7());
    sender
        .send(OutgoingMail {
            to: "tester@dhabok.local".into(),
            subject: subject.clone(),
            text_body: "Hello from Dhabok AI.".into(),
            html_body: Some("<p>Hello from <strong>Dhabok AI</strong>.</p>".into()),
        })
        .await
        .unwrap_or_else(|e| panic!("send: {e:?}"));

    // Mailpit's API lists captured messages.
    let ui_port = std::env::var("DHABOK_MAILPIT_UI_PORT")
        .ok()
        .or_else(|| dotenv().get("DHABOK_MAILPIT_UI_PORT").cloned())
        .unwrap_or_else(|| "8025".into());
    let url = format!(
        "http://{}:{ui_port}/api/v1/search?query=subject:%22{subject}%22",
        var("SMTP_HOST")
    );
    let found = match reqwest::get(&url).await {
        Ok(r) => r.json::<serde_json::Value>().await.ok(),
        Err(e) => panic!("mailpit api: {e}"),
    };
    let count = found.as_ref().and_then(|v| v["messages_count"].as_u64());
    assert_eq!(count, Some(1), "mailpit response: {found:?}");
}

// ---------- Rate limiting ----------

#[tokio::test]
#[ignore = "needs Redis (pnpm infra:up)"]
async fn redis_rate_limiter_counts_per_key_and_window() {
    use infrastructure::ratelimit::{RateLimiter as _, RedisRateLimiter};
    let limiter = RedisRateLimiter::new(&var("REDIS_URL")).unwrap_or_else(|e| panic!("{e}"));
    let key = format!("test:{}", Uuid::now_v7());
    let window = Duration::from_secs(60);
    for i in 0..3 {
        let d = limiter
            .hit(&key, 3, window)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(d.allowed, "hit {i}");
    }
    let blocked = limiter
        .hit(&key, 3, window)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(!blocked.allowed);
    assert!(blocked.retry_after <= window);
    let other = limiter
        .hit(&format!("{key}:other"), 3, window)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(other.allowed);
}

#[tokio::test]
#[ignore = "needs nothing listening on port 1"]
async fn redis_rate_limiter_reports_an_unreachable_server() {
    use infrastructure::ratelimit::{RateLimiter as _, RedisRateLimiter};
    let limiter = RedisRateLimiter::new("redis://127.0.0.1:1").unwrap_or_else(|e| panic!("{e}"));
    assert!(limiter.hit("k", 1, Duration::from_secs(60)).await.is_err());
}
