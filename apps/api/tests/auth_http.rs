//! Authentication over HTTP against a real, freshly migrated PostgreSQL
//! database: cookies, CSRF, origin checks, enumeration safety and rate limits.
//!
//! ```text
//! pnpm infra:up
//! cargo test -p dhabok-api --test auth_http -- --ignored
//! ```

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use dhabok_api::app;
use dhabok_api::auth::{AuthState, CookieSettings};
use dhabok_api::config::HttpSettings;
use dhabok_api::state::AppState;
use http_body_util::BodyExt as _;
use identity::accounts::{Accounts, AccountsConfig};
use identity::password::OfflineList;
use infrastructure::mail::{MailError, MailSender, OutgoingMail};
use infrastructure::ratelimit::MemoryRateLimiter;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt as _;
use uuid::Uuid;

const ORIGIN: &str = "http://localhost:6080";

// ---------- harness ----------

fn database_url() -> String {
    static VARS: OnceLock<HashMap<String, String>> = OnceLock::new();
    let vars = VARS.get_or_init(|| {
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.env"))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
    });
    std::env::var("DATABASE_URL")
        .ok()
        .or_else(|| vars.get("DATABASE_URL").cloned())
        .unwrap_or_else(|| panic!("DATABASE_URL must be set"))
}

struct Harness {
    admin: PgPool,
    name: String,
    /// Database owner: test setup and the command-line bootstrap only.
    owner: PgPool,
    pool: PgPool,
    /// The admin module's role, `dhabok_admin`.
    admin_pool: PgPool,
    app: Router,
    mail: Capture,
    /// The fake Stripe and SSLCommerz.
    pay_base: String,
    /// The fake Google.
    google_base: String,
    /// The fake DSE site and Finnhub.
    markets_base: String,
    social_base: String,
}

#[derive(Default, Clone)]
struct Capture(Arc<Mutex<Vec<OutgoingMail>>>);

#[async_trait]
impl MailSender for Capture {
    async fn send(&self, mail: OutgoingMail) -> Result<(), MailError> {
        if let Ok(mut v) = self.0.lock() {
            v.push(mail);
        }
        Ok(())
    }
}

impl Harness {
    async fn new() -> Self {
        let url = database_url();
        let admin = infrastructure::db::connect_lazy(&url, 2).unwrap_or_else(|e| panic!("{e}"));
        let name = format!("dhabok_apitest_{}", Uuid::now_v7().simple());
        // Audited: generated UUID in hex.
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
            .execute(&admin)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let base = url.rsplit_once('/').map(|(b, _)| b).unwrap_or_default();
        let owner = infrastructure::db::connect_lazy(&format!("{base}/{name}"), 2)
            .unwrap_or_else(|e| panic!("{e}"));
        infrastructure::db::run_migrations_serialized(&admin, &owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        // Serve as the restricted application role, as in production.
        let pool = infrastructure::db::connect_app_lazy(&format!("{base}/{name}"), 5)
            .unwrap_or_else(|e| panic!("{e}"));
        let admin_pool = infrastructure::db::connect_admin_lazy(&format!("{base}/{name}"), 3)
            .unwrap_or_else(|e| panic!("{e}"));
        let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
            .unwrap_or_else(|e| panic!("{e}"));

        let pay_base = fake_payments().await;
        let google_base = fake_google().await;
        let browser_base = fake_browser().await;
        let fake_markets_base = fake_markets().await;
        let social_base = fake_meta().await;
        let auth = AuthState {
            accounts: Accounts::new(
                pool.clone(),
                Arc::new(OfflineList),
                AccountsConfig::new(ORIGIN),
            ),
            pool: pool.clone(),
            admin_pool: admin_pool.clone(),
            mfa: identity::mfa::Mfa::new(pool.clone(), secrets.clone()),
            secrets,
            email_policy: admin::settings::EmailPolicy {
                fallback: infrastructure::mail::SmtpConfig {
                    host: "127.0.0.1".to_owned(),
                    // Nothing listens here, so a test email fails quickly.
                    port: 9,
                    security: infrastructure::mail::SmtpSecurity::None,
                    username: None,
                    password: None,
                    from: "Dhabok AI <no-reply@localhost>".to_owned(),
                },
                allow_insecure: true,
            },
            ai_http: ai::azure::http_client(Duration::from_secs(10))
                .unwrap_or_else(|e| panic!("{e}")),
            ai_endpoints: ai::endpoint::EndpointPolicy::AllowLocalForTests,
            google: google_endpoints(&google_base),
            markets: markets::Endpoints {
                dse: fake_markets_base.clone(),
                finnhub: fake_markets_base.clone(),
            },
            social: social::Endpoints::at(&social_base),
            browser: Some(ai::browser::BrowserWorker {
                url: browser_base.clone(),
                token: "browser-token-for-tests-0001".to_owned(),
            }),
            limiter: Arc::new(MemoryRateLimiter::default()),
            storage: Arc::new(infrastructure::storage::MemoryObjectStore::default()),
            pay_http: payments::http_client().unwrap_or_else(|e| panic!("{e}")),
            pay_hosts: payments::Hosts::local(&pay_base),
            store_test_base: Some(pay_base.clone()),
            public_url: ORIGIN.to_owned(),
            cookies: CookieSettings { secure: false },
            allowed_origins: vec![ORIGIN.to_owned()],
            trust_forwarded_for: false,
        };
        let state = AppState::new(vec![], Duration::from_millis(200)).with_auth(auth);
        let http = HttpSettings {
            bind_addr: ([127, 0, 0, 1], 0).into(),
            trust_incoming_request_id: false,
            request_timeout: Duration::from_secs(10),
            max_body_bytes: 64 * 1024,
            hsts: false,
        };
        Self {
            admin,
            name,
            owner,
            pool,
            admin_pool,
            app: app::build(state, &http),
            mail: Capture::default(),
            pay_base,
            google_base,
            markets_base: fake_markets_base,
            social_base,
        }
    }

    async fn drop(self) {
        self.pool.close().await;
        self.admin_pool.close().await;
        self.owner.close().await;
        let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP DATABASE IF EXISTS {} WITH (FORCE)",
            self.name
        )))
        .execute(&self.admin)
        .await;
    }

    async fn send(&self, req: Request<Body>) -> (StatusCode, HeaderMap, Value) {
        let res = self.app.clone().oneshot(req).await.ok();
        let Some(res) = res else {
            panic!("request failed")
        };
        let (parts, body) = res.into_parts();
        let bytes = body
            .collect()
            .await
            .map(|b| b.to_bytes())
            .unwrap_or_default();
        (
            parts.status,
            parts.headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// Like `send`, for a streamed reply: the status and the whole body as text.
    async fn send_text(&self, req: Request<Body>) -> (StatusCode, HeaderMap, String) {
        let res = self.app.clone().oneshot(req).await.ok();
        let Some(res) = res else {
            panic!("request failed")
        };
        let (parts, body) = res.into_parts();
        let bytes = body
            .collect()
            .await
            .map(|b| b.to_bytes())
            .unwrap_or_default();
        (
            parts.status,
            parts.headers,
            String::from_utf8_lossy(&bytes).into_owned(),
        )
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, HeaderMap, Value) {
        self.send(post(path, &body, &[("origin", ORIGIN)])).await
    }

    /// Runs the outbox once and returns the last token link sent.
    async fn last_token(&self) -> String {
        self.token_in(|_| true).await
    }

    /// Like `last_token`, for the last email sent to `to`. Use it when other
    /// emails may still be waiting: the outbox sends due emails in no set order.
    async fn last_token_to(&self, to: &str) -> String {
        self.token_in(|m| m.to == to).await
    }

    async fn token_in(&self, pick: impl Fn(&OutgoingMail) -> bool) -> String {
        identity::email::process_due(&self.pool, &self.mail, 50)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let mails = self.mail.0.lock().map(|v| v.clone()).unwrap_or_default();
        let body = mails
            .iter()
            .rev()
            .find(|m| pick(m))
            .map(|m| m.text_body.clone())
            .unwrap_or_default();
        let start = body
            .find("token=")
            .map(|i| i + 6)
            .unwrap_or_else(|| panic!("no token in {body}"));
        body[start..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect()
    }

    /// Signs up, verifies and signs in. Returns (session cookie, csrf token).
    async fn signed_in(&self, email: &str) -> (String, String) {
        let (s, _, _) = self.post("/api/v1/auth/sign-up", sign_up_body(email)).await;
        assert_eq!(s, StatusCode::ACCEPTED);
        let token = self.last_token().await;
        let (s, _, _) = self
            .post("/api/v1/auth/verify-email", json!({ "token": token }))
            .await;
        assert_eq!(s, StatusCode::OK);
        let (s, headers, body) = self
            .post(
                "/api/v1/auth/sign-in",
                json!({ "email": email, "password": PASSWORD }),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{body}");
        let session =
            cookie_value(&headers, "dhabok_session").unwrap_or_else(|| panic!("no session cookie"));
        let csrf = body["csrf_token"].as_str().unwrap_or_default().to_owned();
        (session, csrf)
    }
}

const PASSWORD: &str = "a calm river runs at dawn";

fn sign_up_body(email: &str) -> Value {
    json!({ "email": email, "password": PASSWORD, "display_name": "Rahim Uddin", "locale": "en" })
}

fn post(path: &str, body: &Value, headers: &[(&str, &str)]) -> Request<Body> {
    let mut req = Request::post(path).header(header::CONTENT_TYPE, "application/json");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    req.body(Body::from(body.to_string())).unwrap_or_default()
}

fn set_cookies(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(str::to_owned))
        .collect()
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    set_cookies(headers).iter().find_map(|c| {
        c.strip_prefix(&format!("{name}="))
            .map(|rest| rest.split(';').next().unwrap_or_default().to_owned())
    })
}

fn without_request_id(mut body: Value) -> Value {
    if let Some(err) = body.get_mut("error") {
        err["request_id"] = Value::Null;
    }
    body
}

// ---------- tests ----------

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn full_cookie_session_flow_with_csrf() {
    let h = Harness::new().await;
    let (session, csrf) = h.signed_in("rahim@example.com").await;

    // Cookie attributes.
    let (_, headers, _) = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "rahim@example.com", "password": PASSWORD }),
        )
        .await;
    let cookies = set_cookies(&headers);
    let session_cookie = cookies
        .iter()
        .find(|c| c.starts_with("dhabok_session="))
        .cloned()
        .unwrap_or_default();
    let csrf_cookie = cookies
        .iter()
        .find(|c| c.starts_with("dhabok_csrf="))
        .cloned()
        .unwrap_or_default();
    assert!(
        session_cookie.contains("HttpOnly") && session_cookie.contains("SameSite=Lax"),
        "{session_cookie}"
    );
    assert!(
        !csrf_cookie.contains("HttpOnly"),
        "the web app must be able to read the CSRF cookie"
    );

    // The session works.
    let get_session = |cookie: &str| {
        Request::get("/api/v1/auth/session")
            .header(header::COOKIE, format!("dhabok_session={cookie}"))
            .body(Body::empty())
            .unwrap_or_default()
    };
    let (s, _, body) = h.send(get_session(&session)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["user"]["email"], "rahim@example.com");
    assert!(body.get("csrf_token").is_none());

    // Sign-out without the CSRF header is refused.
    let cookie = format!("dhabok_session={session}");
    let (s, _, body) = h
        .send(post(
            "/api/v1/auth/sign-out",
            &json!({}),
            &[("origin", ORIGIN), ("cookie", &cookie)],
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "forbidden");

    // With a wrong token too.
    let wrong = identity::token::generate().plain;
    let (s, _, _) = h
        .send(post(
            "/api/v1/auth/sign-out",
            &json!({}),
            &[
                ("origin", ORIGIN),
                ("cookie", &cookie),
                ("x-csrf-token", &wrong),
            ],
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // With the right token it signs out and clears cookies.
    let (s, headers, _) = h
        .send(post(
            "/api/v1/auth/sign-out",
            &json!({}),
            &[
                ("origin", ORIGIN),
                ("cookie", &cookie),
                ("x-csrf-token", &csrf),
            ],
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(
        set_cookies(&headers)
            .iter()
            .any(|c| c.starts_with("dhabok_session=;") && c.contains("Max-Age=0"))
    );

    // The revoked session stops working at once.
    let (s, _, body) = h.send(get_session(&session)).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"]["code"], "unauthenticated");
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn state_changing_requests_need_an_allowed_origin() {
    let h = Harness::new().await;
    let body = sign_up_body("origin@example.com");
    let (s, _, _) = h.send(post("/api/v1/auth/sign-up", &body, &[])).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "no Origin");
    let (s, _, _) = h
        .send(post(
            "/api/v1/auth/sign-up",
            &body,
            &[("origin", "https://evil.example")],
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "foreign Origin");
    let (s, _, _) = h
        .send(post(
            "/api/v1/auth/sign-up",
            &body,
            &[("sec-fetch-site", "same-origin")],
        ))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "same-origin fetch without Origin");
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn responses_do_not_reveal_whether_an_account_exists() {
    let h = Harness::new().await;
    h.signed_in("known@example.com").await;

    // Sign-up: existing and new emails get the same answer.
    let (s1, _, b1) = h
        .post("/api/v1/auth/sign-up", sign_up_body("known@example.com"))
        .await;
    let (s2, _, b2) = h
        .post("/api/v1/auth/sign-up", sign_up_body("fresh@example.com"))
        .await;
    assert_eq!((s1, b1.clone()), (s2, b2), "sign-up");

    // Forgot password.
    let (s1, _, b1) = h
        .post(
            "/api/v1/auth/password/forgot",
            json!({ "email": "known@example.com" }),
        )
        .await;
    let (s2, _, b2) = h
        .post(
            "/api/v1/auth/password/forgot",
            json!({ "email": "ghost@example.com" }),
        )
        .await;
    assert_eq!((s1, b1), (s2, b2), "forgot password");

    // Sign-in: wrong password and unknown email are indistinguishable.
    let (s1, _, b1) = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "known@example.com", "password": "definitely not it" }),
        )
        .await;
    let (s2, _, b2) = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "ghost@example.com", "password": PASSWORD }),
        )
        .await;
    assert_eq!(s1, StatusCode::UNAUTHORIZED);
    assert_eq!(
        (s1, without_request_id(b1)),
        (s2, without_request_id(b2)),
        "sign-in"
    );
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn sign_in_is_rate_limited_per_email() {
    let h = Harness::new().await;
    let attempt = json!({ "email": "target@example.com", "password": "wrong password guess" });
    for i in 0..10 {
        let (s, _, _) = h.post("/api/v1/auth/sign-in", attempt.clone()).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "attempt {i}");
    }
    let (s, headers, body) = h.post("/api/v1/auth/sign-in", attempt).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["error"]["code"], "rate_limited");
    assert!(headers.contains_key(header::RETRY_AFTER));
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn validation_errors_name_the_fields() {
    let h = Harness::new().await;
    let (s, _, body) = h
        .post(
            "/api/v1/auth/sign-up",
            json!({ "email": "not-an-email", "password": "short", "display_name": " " }),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "validation_failed");
    let fields: Vec<&str> = body["error"]["details"]["fields"]
        .as_array()
        .map(|a| a.iter().filter_map(|f| f["field"].as_str()).collect())
        .unwrap_or_default();
    assert!(
        fields.contains(&"email") && fields.contains(&"display_name"),
        "{body}"
    );

    // Malformed JSON still gets the envelope.
    let req = Request::post("/api/v1/auth/sign-in")
        .header(header::CONTENT_TYPE, "application/json")
        .header("origin", ORIGIN)
        .body(Body::from("{not json"))
        .unwrap_or_default();
    let (s, _, body) = h.send(req).await;
    assert!(s.is_client_error());
    assert!(body["error"]["code"].is_string(), "{body}");
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn reset_by_link_signs_out_and_new_password_works() {
    let h = Harness::new().await;
    let (session, _) = h.signed_in("reset@example.com").await;
    let (s, _, _) = h
        .post(
            "/api/v1/auth/password/forgot",
            json!({ "email": "reset@example.com" }),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let token = h.last_token().await;
    let (s, _, body) = h
        .post(
            "/api/v1/auth/password/reset",
            json!({ "token": token, "new_password": "the tide brings new shells" }),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");

    let req = Request::get("/api/v1/auth/session")
        .header(header::COOKIE, format!("dhabok_session={session}"))
        .body(Body::empty())
        .unwrap_or_default();
    assert_eq!(h.send(req).await.0, StatusCode::UNAUTHORIZED);
    let (s, _, _) = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "reset@example.com", "password": "the tide brings new shells" }),
        )
        .await;
    assert_eq!(s, StatusCode::OK);

    // A used link is refused with the generic "invalid link" error.
    let (s, _, body) = h
        .post(
            "/api/v1/auth/password/reset",
            json!({ "token": token, "new_password": "yet another passphrase" }),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_token");
    h.drop().await;
}

// ---------- tenancy over HTTP ----------

fn authed(
    method: &str,
    path: &str,
    body: Option<Value>,
    session: &str,
    csrf: Option<&str>,
) -> Request<Body> {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("origin", ORIGIN)
        .header(header::COOKIE, format!("dhabok_session={session}"))
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = csrf {
        req = req.header("x-csrf-token", token);
    }
    req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .unwrap_or_default()
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn tenants_over_http_need_csrf_and_stay_isolated() {
    let h = Harness::new().await;
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (bob, bob_csrf) = h.signed_in("bob@example.com").await;

    // Creating a tenant without the CSRF header is refused.
    let (s, _, _) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Acme" })),
            &alice,
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let (s, _, tenant) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Acme" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{tenant}");
    let tenant_id = tenant["id"].as_str().unwrap_or_default().to_owned();
    let (_, _, bob_tenant) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Bengal" })),
            &bob,
            Some(&bob_csrf),
        ))
        .await;

    // Alice sees her workspace; Bob gets 404 for everything of Alice's.
    let (s, _, ws) = h
        .send(authed(
            "GET",
            &format!("/api/v1/tenants/{tenant_id}/workspaces"),
            None,
            &alice,
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK);
    let ws_id = ws[0]["id"].as_str().unwrap_or_default().to_owned();
    for path in [
        format!("/api/v1/tenants/{tenant_id}"),
        format!("/api/v1/tenants/{tenant_id}/workspaces"),
        format!("/api/v1/tenants/{tenant_id}/workspaces/{ws_id}"),
        format!("/api/v1/tenants/{tenant_id}/members"),
        format!("/api/v1/tenants/{tenant_id}/audit-events"),
        format!("/api/v1/tenants/{tenant_id}/workspaces/{ws_id}/teams"),
        format!(
            "/api/v1/tenants/{}/workspaces/{ws_id}",
            bob_tenant["id"].as_str().unwrap_or_default()
        ),
    ] {
        let (s, _, body) = h.send(authed("GET", &path, None, &bob, None)).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{path}: {body}");
        assert_eq!(body["error"]["code"], "not_found");
    }
    // Bob's list of tenants doesn't include Alice's.
    let (_, _, mine) = h
        .send(authed("GET", "/api/v1/tenants", None, &bob, None))
        .await;
    assert_eq!(mine.as_array().map(Vec::len), Some(1));

    // A malformed ID gets the error envelope, not a crash.
    let (s, _, body) = h
        .send(authed(
            "GET",
            "/api/v1/tenants/not-a-uuid",
            None,
            &alice,
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(body["error"]["code"].is_string());

    // Audit events carry the request ID of the change.
    let (_, _, log) = h
        .send(authed(
            "GET",
            &format!("/api/v1/tenants/{tenant_id}/audit-events"),
            None,
            &alice,
            None,
        ))
        .await;
    assert_eq!(log[0]["action"], "tenant.created");
    assert!(log[0]["request_id"].is_string());
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn security_events_record_sign_in_outcomes() {
    let h = Harness::new().await;
    h.signed_in("events@example.com").await;
    let _ = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "events@example.com", "password": "wrong guess here" }),
        )
        .await;
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT action, outcome FROM security_events ORDER BY created_at")
            .fetch_all(&h.pool)
            .await
            .unwrap_or_default();
    assert!(
        rows.contains(&("auth.email_verified".into(), "success".into())),
        "{rows:?}"
    );
    assert!(rows.contains(&("auth.sign_in".into(), "success".into())));
    assert!(rows.contains(&("auth.sign_in".into(), "failure".into())));
    h.drop().await;
}

// ---------- two-step verification and the admin module ----------

fn get(path: &str, session: &str) -> Request<Body> {
    authed("GET", path, None, session, None)
}

/// The 6-digit code `offset` steps from now for a base32 secret.
fn totp(secret_b32: &str, offset: i64) -> String {
    let secret = identity::mfa::base32_decode(secret_b32).unwrap_or_default();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let step = identity::mfa::step_at(now).saturating_add_signed(offset);
    format!("{:06}", identity::mfa::code_at(&secret, step))
}

impl Harness {
    async fn sign_in_again(&self, email: &str) -> (String, String) {
        let (s, headers, body) = self
            .post(
                "/api/v1/auth/sign-in",
                json!({ "email": email, "password": PASSWORD }),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{body}");
        let session =
            cookie_value(&headers, "dhabok_session").unwrap_or_else(|| panic!("no session cookie"));
        (
            session,
            body["csrf_token"].as_str().unwrap_or_default().to_owned(),
        )
    }

    /// Enrolls the signed-in user; returns (secret, recovery codes).
    async fn enroll(&self, session: &str, csrf: &str) -> (String, Vec<String>) {
        let (s, _, e) = self
            .send(authed(
                "POST",
                "/api/v1/auth/mfa/enroll",
                None,
                session,
                Some(csrf),
            ))
            .await;
        assert_eq!(s, StatusCode::OK, "{e}");
        let secret = e["secret"].as_str().unwrap_or_default().to_owned();
        let (s, _, codes) = self
            .send(authed(
                "POST",
                "/api/v1/auth/mfa/enroll/confirm",
                Some(json!({ "code": totp(&secret, 0) })),
                session,
                Some(csrf),
            ))
            .await;
        assert_eq!(s, StatusCode::OK, "{codes}");
        let codes = codes["recovery_codes"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|c| c.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        (secret, codes)
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn mfa_enrollment_codes_and_recovery_codes_over_http() {
    let h = Harness::new().await;
    let email = "mfa@example.com";
    let (session, csrf) = h.signed_in(email).await;

    let (s, _, status) = h.send(get("/api/v1/auth/mfa", &session)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(status["enrolled"], false);

    // Confirming before starting is a conflict; a wrong code is refused.
    let confirm = |code: &str| {
        authed(
            "POST",
            "/api/v1/auth/mfa/enroll/confirm",
            Some(json!({ "code": code })),
            &session,
            Some(&csrf),
        )
    };
    assert_eq!(h.send(confirm("123456")).await.0, StatusCode::CONFLICT);
    let (s, _, e) = h
        .send(authed(
            "POST",
            "/api/v1/auth/mfa/enroll",
            None,
            &session,
            Some(&csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::OK);
    let secret = e["secret"].as_str().unwrap_or_default().to_owned();
    assert!(
        e["otpauth_uri"]
            .as_str()
            .unwrap_or_default()
            .starts_with("otpauth://totp/Dhabok%20AI:mfa@example.com?secret=")
    );
    let wrong = if totp(&secret, 0) == "000000" {
        "111111"
    } else {
        "000000"
    };
    let (s, _, body) = h.send(confirm(wrong)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_mfa_code");

    // The secret is stored sealed, never in clear.
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT secret_sealed FROM user_mfa_totp")
        .fetch_one(&h.owner)
        .await
        .unwrap_or_default();
    let plain = identity::mfa::base32_decode(&secret).unwrap_or_default();
    assert!(!sealed.windows(plain.len()).any(|w| w == plain.as_slice()));

    // Kept to replay below: recomputing it could give the next step's code.
    let used = totp(&secret, 0);
    let (s, _, codes) = h.send(confirm(&used)).await;
    assert_eq!(s, StatusCode::OK, "{codes}");
    let codes: Vec<String> = codes["recovery_codes"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| c.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(codes.len(), 10);
    let (_, _, status) = h.send(get("/api/v1/auth/mfa", &session)).await;
    assert_eq!(status["enrolled"], true);
    assert_eq!(status["session_verified"], true);
    // A second enrollment is refused.
    let (s, _, _) = h
        .send(authed(
            "POST",
            "/api/v1/auth/mfa/enroll",
            None,
            &session,
            Some(&csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);

    // A new sign-in starts unverified. The code already used is refused
    // (replay); the next step's code works once.
    let (second, second_csrf) = h.sign_in_again(email).await;
    let (_, _, status) = h.send(get("/api/v1/auth/mfa", &second)).await;
    assert_eq!(status["session_verified"], false);
    let verify = |s: &str, c: &str, code: &str| {
        authed(
            "POST",
            "/api/v1/auth/mfa/verify",
            Some(json!({ "code": code })),
            s,
            Some(c),
        )
    };
    assert_eq!(
        h.send(verify(&second, &second_csrf, &used)).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        h.send(verify(&second, &second_csrf, &totp(&secret, 1)))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let (_, _, status) = h.send(get("/api/v1/auth/mfa", &second)).await;
    assert_eq!(status["session_verified"], true);

    // A recovery code works once, in any letter case.
    let (third, third_csrf) = h.sign_in_again(email).await;
    let code = codes[0].to_uppercase();
    assert_eq!(
        h.send(verify(&third, &third_csrf, &code)).await.0,
        StatusCode::NO_CONTENT
    );
    let (fourth, fourth_csrf) = h.sign_in_again(email).await;
    assert_eq!(
        h.send(verify(&fourth, &fourth_csrf, &code)).await.0,
        StatusCode::BAD_REQUEST
    );
    let (_, _, status) = h.send(get("/api/v1/auth/mfa", &fourth)).await;
    assert_eq!(status["recovery_codes_left"], 9);

    // Every outcome is in the security log.
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action || ':' || outcome FROM security_events WHERE action LIKE 'mfa.%' ORDER BY created_at",
    )
    .fetch_all(&h.owner)
    .await
    .unwrap_or_default();
    for expected in [
        "mfa.enroll_started:success",
        "mfa.failed:failure",
        "mfa.enrolled:success",
        "mfa.verified:success",
        "mfa.recovery_code_used:success",
    ] {
        assert!(
            actions.iter().any(|a| a == expected),
            "missing {expected} in {actions:?}"
        );
    }
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn admin_needs_a_staff_role_and_two_step_verification() {
    let h = Harness::new().await;
    let (owner, owner_csrf) = h.signed_in("owner@example.com").await;
    let (member, member_csrf) = h.signed_in("member@example.com").await;

    // Not signed in: 401. Signed in without a staff role: 403 forbidden.
    let (s, _, _) = h
        .send(
            Request::get("/api/v1/admin/me")
                .body(Body::empty())
                .unwrap_or_default(),
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, body) = h.send(get("/api/v1/admin/me", &member)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "forbidden");

    // The first owner comes from the command line, for a verified account only.
    use admin::bootstrap::{OwnerGrant, grant_platform_owner};
    assert!(matches!(
        grant_platform_owner(&h.owner, "nobody@example.com").await,
        Err(admin::AdminError::NotFound)
    ));
    let granted = grant_platform_owner(&h.owner, "OWNER@example.com").await;
    assert!(matches!(granted, Ok(OwnerGrant::Granted(_))), "{granted:?}");
    assert!(matches!(
        grant_platform_owner(&h.owner, "owner@example.com").await,
        Ok(OwnerGrant::AlreadyOwner(_))
    ));

    // Staff without two-step verification: 403 mfa_required, telling the app
    // whether to show setup or the code prompt.
    let (s, _, body) = h.send(get("/api/v1/admin/me", &owner)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "mfa_required");
    assert_eq!(body["error"]["details"]["enrolled"], false);
    h.enroll(&owner, &owner_csrf).await;

    let (s, _, me) = h.send(get("/api/v1/admin/me", &owner)).await;
    assert_eq!(s, StatusCode::OK, "{me}");
    assert_eq!(me["roles"], json!(["platform_owner"]));
    assert!(
        me["permissions"]
            .as_array()
            .is_some_and(|p| p.len() == 18 && p.contains(&json!("admin.monitoring.manage")))
    );

    // Users: search, details.
    let (s, _, users) = h.send(get("/api/v1/admin/users?q=member%40", &owner)).await;
    assert_eq!(s, StatusCode::OK, "{users}");
    assert_eq!(users["total"], 1);
    let member_id = users["items"][0]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let (s, _, detail) = h
        .send(get(&format!("/api/v1/admin/users/{member_id}"), &owner))
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(detail["active_sessions"], 1);
    let (_, _, all) = h.send(get("/api/v1/admin/users", &owner)).await;
    assert_eq!(all["total"], 2);

    // The member creates an organization; staff see it across tenants.
    let (s, _, tenant) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Rivers School" })),
            &member,
            Some(&member_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let tenant_id = tenant["id"].as_str().unwrap_or_default().to_owned();
    let (_, _, tenants) = h.send(get("/api/v1/admin/tenants?q=rivers", &owner)).await;
    assert_eq!(tenants["total"], 1);
    assert_eq!(tenants["items"][0]["member_count"], 1);

    // Suspending hides it from its members; reactivating brings it back.
    let status = |path: String, value: &str| {
        authed(
            "POST",
            &path,
            Some(json!({ "status": value })),
            &owner,
            Some(&owner_csrf),
        )
    };
    let tenant_status = format!("/api/v1/admin/tenants/{tenant_id}/status");
    assert_eq!(
        h.send(status(tenant_status.clone(), "suspended")).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        h.send(get(&format!("/api/v1/tenants/{tenant_id}"), &member))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.send(status(tenant_status.clone(), "active")).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        h.send(get(&format!("/api/v1/tenants/{tenant_id}"), &member))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        h.send(status(tenant_status, "deleted")).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // Without the CSRF header, a change is refused.
    let (s, _, _) = h
        .send(authed(
            "POST",
            &format!("/api/v1/admin/users/{member_id}/status"),
            Some(json!({ "status": "disabled" })),
            &owner,
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // Staff can't disable themselves.
    let owner_id = me["user"]["id"].as_str().unwrap_or_default().to_owned();
    let (s, _, _) = h
        .send(status(
            format!("/api/v1/admin/users/{owner_id}/status"),
            "disabled",
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    // Disabling an account signs it out at once.
    let (s, _, _) = h
        .send(status(
            format!("/api/v1/admin/users/{member_id}/status"),
            "disabled",
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(
        h.send(get("/api/v1/auth/session", &member)).await.0,
        StatusCode::UNAUTHORIZED
    );

    // Roles come from the database; the customer list has no platform roles.
    let (_, _, roles) = h.send(get("/api/v1/admin/roles", &owner)).await;
    assert_eq!(roles[0]["key"], "billing_admin");
    let (s, _, assignable) = h.send(get("/api/v1/roles", &owner)).await;
    assert_eq!(s, StatusCode::OK);
    let keys: Vec<&str> = assignable
        .as_array()
        .map(|a| a.iter().filter_map(|r| r["key"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(keys.first(), Some(&"tenant_owner"));
    assert!(keys.contains(&"member") && keys.contains(&"builder"));
    assert!(!keys.iter().any(|k| k.starts_with("platform")));

    // Every change is in the platform audit log, newest first, with the actor.
    let (_, _, events) = h.send(get("/api/v1/admin/audit-events", &owner)).await;
    let actions: Vec<&str> = events
        .as_array()
        .map(|a| a.iter().filter_map(|e| e["action"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(
        actions,
        [
            "admin.user.status_changed",
            "admin.tenant.status_changed",
            "admin.tenant.status_changed",
            "admin.staff_role.granted"
        ]
    );
    assert_eq!(events[0]["actor_email"], "owner@example.com");
    assert_eq!(events[0]["details"]["sessions_revoked"], 1);
    assert_eq!(events[3]["actor_label"], "cli");
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn database_roles_keep_admin_and_app_apart() {
    let h = Harness::new().await;
    let fails = |pool: &PgPool, sql: &'static str| {
        let pool = pool.clone();
        async move { sqlx::query(sql).fetch_all(&pool).await.is_err() }
    };
    // The admin role can't read secrets or tokens, or change other columns.
    assert!(fails(&h.admin_pool, "SELECT secret_sealed FROM user_mfa_totp").await);
    assert!(fails(&h.admin_pool, "SELECT code_hash FROM mfa_recovery_codes").await);
    assert!(fails(&h.admin_pool, "SELECT token_hash FROM sessions").await);
    assert!(fails(&h.admin_pool, "SELECT password_hash FROM user_identities").await);
    assert!(fails(&h.admin_pool, "UPDATE users SET email = 'x@example.com'").await);
    assert!(fails(&h.admin_pool, "DELETE FROM tenants").await);
    assert!(fails(&h.admin_pool, "SELECT * FROM teams").await);
    assert!(
        !fails(
            &h.admin_pool,
            "SELECT user_id, confirmed_at FROM user_mfa_totp"
        )
        .await
    );
    // The audit log is append-only, even for the owner connection.
    sqlx::query(
        "INSERT INTO platform_audit_events (id, actor_label, action) VALUES ($1, 'cli', 'test')",
    )
    .bind(Uuid::now_v7())
    .execute(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(fails(&h.owner, "DELETE FROM platform_audit_events").await);
    assert!(fails(&h.owner, "UPDATE platform_audit_events SET action = 'x'").await);
    assert!(
        fails(
            &h.admin_pool,
            "UPDATE platform_audit_events SET action = 'x'"
        )
        .await
    );
    // The customer app's queries can't see staff records.
    assert!(fails(&h.pool, "SELECT * FROM platform_audit_events").await);
    // Note: both pools log in as the database owner and then `SET ROLE`, so
    // the roles guard against mistakes in our own queries, not against
    // injected SQL (which could `RESET ROLE`). Production should log in as
    // separate LOGIN users per role; see the go-live checklist.
    // Row-level security is unchanged for the app: no tenant context, no rows.
    sqlx::query("INSERT INTO users (id, email, display_name) VALUES ($1, 'x@example.com', 'X')")
        .bind(Uuid::now_v7())
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM tenants")
        .fetch_one(&h.pool)
        .await
        .unwrap_or(-1);
    assert_eq!(n, 0);
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn admin_settings_and_email_templates() {
    let h = Harness::new().await;
    let (owner, csrf) = h.signed_in("owner@example.com").await;
    let (member, member_csrf) = h.signed_in("member@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&owner, &csrf).await;
    let send = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &owner, Some(&csrf))
    };

    // Customers can't read or change settings.
    assert_eq!(
        h.send(get("/api/v1/admin/settings", &member)).await.0,
        StatusCode::FORBIDDEN
    );
    let (s, _, _) = h
        .send(authed(
            "PUT",
            "/api/v1/admin/settings/site",
            Some(json!({ "name": "Evil" })),
            &member,
            Some(&member_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Defaults: the site name, and email from the server's environment.
    let (s, _, settings) = h.send(get("/api/v1/admin/settings", &owner)).await;
    assert_eq!(s, StatusCode::OK, "{settings}");
    assert_eq!(settings["site"]["name"], "Dhabok AI");
    assert_eq!(settings["email"]["source"], "environment");
    assert_eq!(settings["email"]["password_set"], false);

    // Rename the site: emails and authenticator apps follow.
    let (s, _, body) = h
        .send(send(
            "PUT",
            "/api/v1/admin/settings/site",
            Some(json!({ "name": "  " })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["details"]["fields"][0]["field"], "name");
    let (s, _, _) = h
        .send(send(
            "PUT",
            "/api/v1/admin/settings/site",
            Some(json!({ "name": "Acme Agents" })),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    h.post(
        "/api/v1/auth/password/forgot",
        json!({ "email": "member@example.com" }),
    )
    .await;
    h.last_token().await;
    let subject = h
        .mail
        .0
        .lock()
        .map(|m| m.last().map(|m| m.subject.clone()).unwrap_or_default())
        .unwrap_or_default();
    assert_eq!(subject, "Reset your Acme Agents password");
    let (_, _, enrollment) = h
        .send(authed(
            "POST",
            "/api/v1/auth/mfa/enroll",
            None,
            &member,
            Some(&member_csrf),
        ))
        .await;
    assert!(
        enrollment["otpauth_uri"]
            .as_str()
            .is_some_and(|u| u.contains("issuer=Acme%20Agents")),
        "{enrollment}"
    );

    // Email settings: checked, the password sealed and never returned.
    let email = |password: Option<&str>, security: &str| {
        json!({
            "host": "smtp.example.com", "port": 587, "security": security,
            "username": "mailer", "password": password,
            "from": "Acme <no-reply@example.com>"
        })
    };
    let (s, _, body) = h
        .send(send(
            "PUT",
            "/api/v1/admin/settings/email",
            Some(json!({ "host": "smtp.example.com", "port": 587, "security": "starttls", "from": "nope" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["details"]["fields"][0]["field"], "from");
    let (s, _, _) = h
        .send(send(
            "PUT",
            "/api/v1/admin/settings/email",
            Some(email(Some("hunter2-smtp"), "starttls")),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, settings) = h.send(get("/api/v1/admin/settings", &owner)).await;
    assert_eq!(settings["email"]["source"], "admin");
    assert_eq!(settings["email"]["password_set"], true);
    assert!(!settings.to_string().contains("hunter2"));
    let sealed: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT secret_sealed FROM platform_settings WHERE key = 'email'")
            .fetch_one(&h.owner)
            .await
            .unwrap_or_default();
    let sealed = sealed.unwrap_or_default();
    assert!(!sealed.is_empty() && !sealed.windows(7).any(|w| w == b"hunter2"));
    // Saving again without a password keeps it; the customer app can read
    // the settings (the email worker needs them) but not change them.
    h.send(send(
        "PUT",
        "/api/v1/admin/settings/email",
        Some(email(None, "tls")),
    ))
    .await;
    let (_, _, settings) = h.send(get("/api/v1/admin/settings", &owner)).await;
    assert_eq!(settings["email"]["security"], "tls");
    assert_eq!(settings["email"]["password_set"], true);
    assert!(
        sqlx::query("UPDATE platform_settings SET value = '{}'")
            .execute(&h.pool)
            .await
            .is_err()
    );
    let stored = settings::stored_email(&h.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(stored.is_some());

    // A test email goes only to the staff member; failures are a result.
    let (s, _, reset) = h
        .send(send("DELETE", "/api/v1/admin/settings/email", None))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{reset}");
    let (s, _, result) = h
        .send(send("POST", "/api/v1/admin/settings/email/test", None))
        .await;
    assert_eq!(s, StatusCode::OK, "{result}");
    assert_eq!(result["to"], "owner@example.com");
    assert_eq!(result["delivered"], false);
    assert_eq!(result["reason"], "send_failed");

    // Templates: newest versions use {{site_name}} (migration 008).
    let (s, _, list) = h.send(get("/api/v1/admin/email-templates", &owner)).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list.as_array().map(Vec::len), Some(16));
    let path = "/api/v1/admin/email-templates/verify_email/en";
    let (_, _, detail) = h.send(get(path, &owner)).await;
    let latest = detail["versions"][0]["version"]
        .as_i64()
        .unwrap_or_default();
    assert_eq!(latest, 2);
    assert!(
        detail["versions"][0]["subject"]
            .as_str()
            .is_some_and(|s| s.contains("{{site_name}}"))
    );
    assert_eq!(
        h.send(get("/api/v1/admin/email-templates/nope/en", &owner))
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // Preview renders sample values and escapes them in HTML only.
    let draft = json!({
        "subject": "Welcome to {{site_name}}",
        "body_text": "Hi {{display_name}}, confirm: {{link}}",
        "body_html": "<p>Hi {{display_name}}</p><a href=\"{{link}}\">Confirm</a>"
    });
    let (s, _, preview) = h
        .send(send(
            "POST",
            &format!("{path}/preview"),
            Some(draft.clone()),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{preview}");
    assert_eq!(preview["subject"], "Welcome to Acme Agents");
    let (s, _, body) = h
        .send(send(
            "POST",
            &format!("{path}/preview"),
            Some(json!({ "subject": "x", "body_text": "no link", "body_html": "{{link}}" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["details"]["fields"][0],
        json!({ "field": "body_text", "code": "missing_link" })
    );

    // Publish: based on the newest version only; new emails use it at once.
    let mut publish = draft.clone();
    publish["based_on"] = json!(1);
    let (s, _, body) = h.send(send("POST", path, Some(publish.clone()))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(body["error"]["details"]["reason"], "template_changed");
    publish["based_on"] = json!(latest);
    let (s, _, body) = h.send(send("POST", path, Some(publish))).await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    assert_eq!(body["version"], 3);
    h.signed_in("newcomer@example.com").await;
    let subject = h
        .mail
        .0
        .lock()
        .map(|m| {
            m.iter()
                .rev()
                .find(|m| m.to == "newcomer@example.com")
                .map(|m| m.subject.clone())
                .unwrap_or_default()
        })
        .unwrap_or_default();
    assert_eq!(subject, "Welcome to Acme Agents");
    // Published versions never change.
    assert!(
        sqlx::query("UPDATE email_templates SET subject = 'x'")
            .execute(&h.owner)
            .await
            .is_err()
    );

    // Every change is audited, without the password.
    let (_, _, events) = h.send(get("/api/v1/admin/audit-events", &owner)).await;
    let actions: Vec<&str> = events
        .as_array()
        .map(|a| a.iter().filter_map(|e| e["action"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(
        actions[..6],
        [
            "email_template.published",
            "settings.email.tested",
            "settings.email.reset",
            "settings.email.updated",
            "settings.email.updated",
            "settings.site.updated",
        ]
    );
    assert!(!events.to_string().contains("hunter2"));
    assert_eq!(events[3]["details"]["password"], "kept");
    assert_eq!(events[4]["details"]["password"], "changed");
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn languages_and_invitation_only_sign_up() {
    let h = Harness::new().await;
    let (owner, csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&owner, &csrf).await;
    let send = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &owner, Some(&csrf))
    };
    let site = || async {
        let req = Request::get("/api/v1/site")
            .body(Body::empty())
            .unwrap_or_default();
        h.send(req).await
    };

    // Public site configuration: no sign-in needed.
    let (s, headers, body) = site().await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["name"], "Dhabok AI");
    assert_eq!(body["default_language"], "en");
    assert_eq!(body["sign_up"], "open");
    assert_eq!(
        body["languages"],
        json!([{ "code": "en", "native_name": "English" }, { "code": "bn-BD", "native_name": "বাংলা" }])
    );
    assert!(headers.contains_key(header::CACHE_CONTROL));

    // Turning Bangla off: no longer offered or accepted for new accounts and
    // organizations. The default language can't be turned off.
    let (_, _, languages) = h.send(get("/api/v1/admin/languages", &owner)).await;
    assert_eq!(languages[0]["account_count"], 1);
    let off = json!({ "enabled": false });
    let (s, _, _) = h
        .send(send(
            "PUT",
            "/api/v1/admin/languages/bn-BD",
            Some(off.clone()),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, body) = h
        .send(send("PUT", "/api/v1/admin/languages/en", Some(off)))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(body["error"]["details"]["reason"], "default_language");
    assert_eq!(
        h.send(send(
            "PUT",
            "/api/v1/admin/languages/xx",
            Some(json!({ "enabled": true }))
        ))
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (_, _, body) = site().await;
    assert_eq!(body["languages"].as_array().map(Vec::len), Some(1));
    let mut sign_up = sign_up_body("bangla@example.com");
    sign_up["locale"] = json!("bn-BD");
    let (s, _, body) = h.post("/api/v1/auth/sign-up", sign_up).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["details"]["fields"][0]["field"], "locale");
    let (s, _, _) = h
        .send(send(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Padma", "default_locale": "bn-BD" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // Making Bangla the default turns it back on; new accounts get it.
    let (s, _, _) = h
        .send(send(
            "PUT",
            "/api/v1/admin/languages/bn-BD",
            Some(json!({ "enabled": true, "default": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, body) = site().await;
    assert_eq!(body["default_language"], "bn-BD");
    let mut no_locale = sign_up_body("default@example.com");
    no_locale.as_object_mut().map(|o| o.remove("locale"));
    let (s, _, _) = h.post("/api/v1/auth/sign-up", no_locale).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let locale: String =
        sqlx::query_scalar("SELECT locale FROM users WHERE email = 'default@example.com'")
            .fetch_one(&h.owner)
            .await
            .unwrap_or_default();
    assert_eq!(locale, "bn-BD");
    h.send(send(
        "PUT",
        "/api/v1/admin/languages/en",
        Some(json!({ "enabled": true, "default": true })),
    ))
    .await;
    let defaults: Vec<String> = sqlx::query_scalar("SELECT code FROM locales WHERE is_default")
        .fetch_all(&h.owner)
        .await
        .unwrap_or_default();
    assert_eq!(defaults, ["en"]);

    // Invitation-only: no invitation, no account, whether or not the email
    // is registered; the invited address with its token works.
    let (s, _, _) = h
        .send(send(
            "PUT",
            "/api/v1/admin/settings/sign-up",
            Some(json!({ "mode": "nobody" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _, _) = h
        .send(send(
            "PUT",
            "/api/v1/admin/settings/sign-up",
            Some(json!({ "mode": "invite_only" })),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(site().await.2["sign_up"], "invite_only");
    for email in ["stranger@example.com", "owner@example.com"] {
        let (s, _, body) = h.post("/api/v1/auth/sign-up", sign_up_body(email)).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{email}");
        assert_eq!(body["error"]["code"], "sign_up_closed");
    }
    let (_, _, tenant) = h
        .send(send(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Meghna" })),
        ))
        .await;
    let tenant_id = tenant["id"].as_str().unwrap_or_default().to_owned();
    let (s, _, body) = h
        .send(send(
            "POST",
            &format!("/api/v1/tenants/{tenant_id}/invitations"),
            Some(json!({ "email": "invited@example.com", "role": "member" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    let token = h.last_token_to("invited@example.com").await;
    let mut wrong_email = sign_up_body("someone-else@example.com");
    wrong_email["invitation_token"] = json!(token);
    let (s, _, _) = h.post("/api/v1/auth/sign-up", wrong_email).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let mut invited = sign_up_body("invited@example.com");
    invited["invitation_token"] = json!(token);
    let (s, _, body) = h.post("/api/v1/auth/sign-up", invited).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{body}");

    // Both kinds of change are audited.
    let (_, _, events) = h.send(get("/api/v1/admin/audit-events", &owner)).await;
    let actions: Vec<&str> = events
        .as_array()
        .map(|a| a.iter().filter_map(|e| e["action"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(
        actions[..4],
        [
            "settings.sign_up.updated",
            "settings.language.updated",
            "settings.language.updated",
            "settings.language.updated",
        ]
    );
    h.drop().await;
}

fn upload(path: &str, content_type: &str, data: &[u8], session: &str, csrf: &str) -> Request<Body> {
    Request::builder()
        .method("PUT")
        .uri(path)
        .header("origin", ORIGIN)
        .header(header::COOKIE, format!("dhabok_session={session}"))
        .header("x-csrf-token", csrf)
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(data.to_vec()))
        .unwrap_or_default()
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn branding_colours_and_logos() {
    let h = Harness::new().await;
    let (owner, csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&owner, &csrf).await;
    let site = || async {
        h.send(
            Request::get("/api/v1/site")
                .body(Body::empty())
                .unwrap_or_default(),
        )
        .await
        .2
    };

    // Nothing set: built-in look.
    let body = site().await;
    assert_eq!(body["brand"], json!({ "light": null, "dark": null }));
    assert_eq!(body["logo"], json!({ "light": null, "dark": null }));
    assert_eq!(
        body["surfaces"],
        json!({
            "light": { "background": "#ffffff", "card": "#fdfcf3" },
            "dark": { "background": "#142636", "card": "#0e1b26" }
        })
    );
    assert_eq!(
        body["icon"],
        json!({ "tile": "#234e70", "tile_dark": "#3a73a0", "accent": "#fbf8be", "image": null })
    );
    assert_eq!(body["share_image"], Value::Null);
    let (s, _, view) = h.send(get("/api/v1/admin/branding", &owner)).await;
    assert_eq!(s, StatusCode::OK, "{view}");
    assert_eq!(view["logo_light"], Value::Null);
    assert_eq!(view["built_in"]["icon_tile"], "#234e70");
    assert_eq!(view["colors"]["icon_tile"], Value::Null);

    // Colours must be readable; a good pair is saved and published.
    let colors = |light: &str, dark: &str| {
        authed(
            "PUT",
            "/api/v1/admin/branding/colors",
            Some(json!({ "primary_light": light, "primary_dark": dark })),
            &owner,
            Some(&csrf),
        )
    };
    let (s, _, body) = h.send(colors("#ffd400", "")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["details"]["fields"][0]["field"],
        "primary_light"
    );
    assert_eq!(
        body["error"]["details"]["fields"][0]["code"],
        "low_contrast"
    );
    let (s, _, body) = h.send(colors("#0B7A4B", "#6FD49A")).await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let body = site().await;
    assert_eq!(
        body["brand"],
        json!({
            "light": { "primary": "#0b7a4b", "primary_fg": "#ffffff" },
            "dark": { "primary": "#6fd49a", "primary_fg": "#0b1020" }
        })
    );

    // Backgrounds and icon colours: an unreadable one is refused by name;
    // good ones are published and kept apart from the button colours.
    let all = |extra: Value| {
        let mut body = json!({ "primary_light": "#0b7a4b", "primary_dark": "#6fd49a" });
        if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
            b.extend(e.clone());
        }
        authed(
            "PUT",
            "/api/v1/admin/branding/colors",
            Some(body),
            &owner,
            Some(&csrf),
        )
    };
    let (s, _, body) = h.send(all(json!({ "icon_accent": "#3a73a0" }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["details"]["fields"][0]["field"],
        "icon_accent"
    );
    let (s, _, body) = h
        .send(all(json!({
            "background_light": "#F7F7F2",
            "card_dark": "#1A2B3C",
            "icon_tile": "#1E3A8A",
            "icon_accent": "#FDE68A"
        })))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let body = site().await;
    assert_eq!(body["surfaces"]["light"]["background"], "#f7f7f2");
    assert_eq!(body["surfaces"]["dark"]["card"], "#1a2b3c");
    assert_eq!(body["icon"]["tile"], "#1e3a8a");
    assert_eq!(body["icon"]["tile_dark"], "#3a73a0");
    assert_eq!(body["icon"]["accent"], "#fde68a");
    assert_eq!(body["brand"]["light"]["primary"], "#0b7a4b");

    // The app icon takes PNG or SVG; the share image PNG or JPEG.
    let icon = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8"/></svg>"#;
    let (s, _, body) = h
        .send(upload(
            "/api/v1/admin/branding/logo/icon",
            "image/svg+xml",
            icon,
            &owner,
            &csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let (s, _, _) = h
        .send(upload(
            "/api/v1/admin/branding/logo/share",
            "image/svg+xml",
            icon,
            &owner,
            &csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let jpeg = b"\xff\xd8\xff\xe0\0\x10JFIF\0";
    let (s, _, body) = h
        .send(upload(
            "/api/v1/admin/branding/logo/share",
            "image/jpeg",
            jpeg,
            &owner,
            &csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let body = site().await;
    assert!(
        body["icon"]["image"]
            .as_str()
            .is_some_and(|u| u.starts_with("/api/v1/site/logo/icon?v=")),
        "{body}"
    );
    assert!(
        body["share_image"]
            .as_str()
            .is_some_and(|u| u.starts_with("/api/v1/site/logo/share?v=")),
        "{body}"
    );
    for which in ["icon", "share"] {
        let path = format!("/api/v1/admin/branding/logo/{which}");
        assert_eq!(
            h.send(authed("DELETE", &path, None, &owner, Some(&csrf)))
                .await
                .0,
            StatusCode::NO_CONTENT
        );
    }
    assert_eq!(site().await["icon"]["image"], Value::Null);

    // Logos: an SVG with a script is refused; a clean one is served with a
    // sandbox policy and a cache-friendly versioned address.
    let path = "/api/v1/admin/branding/logo/light";
    let bad = br#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"/>"#;
    let (s, _, body) = h
        .send(upload(path, "image/svg+xml", bad, &owner, &csrf))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["details"]["fields"][0]["field"], "logo");
    assert_eq!(body["error"]["details"]["fields"][0]["code"], "unsafe_svg");
    let good = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8"/></svg>"#;
    let (s, _, body) = h.send(upload(path, "image/png", good, &owner, &csrf)).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["details"]["fields"][0]["field"], "logo");
    assert_eq!(
        body["error"]["details"]["fields"][0]["code"],
        "unsupported_type"
    );
    let (s, _, body) = h
        .send(upload(path, "image/svg+xml", good, &owner, &csrf))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let url = site().await["logo"]["light"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(url.starts_with("/api/v1/site/logo/light?v="), "{url}");
    let res = h
        .app
        .clone()
        .oneshot(Request::get(&url).body(Body::empty()).unwrap_or_default())
        .await
        .ok();
    let Some(res) = res else {
        panic!("request failed")
    };
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CONTENT_TYPE], "image/svg+xml");
    assert!(
        res.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .is_ok_and(|v| v.contains("sandbox"))
    );
    let etag = res.headers()[header::ETAG].clone();
    let bytes = res
        .into_body()
        .collect()
        .await
        .map(|b| b.to_bytes())
        .unwrap_or_default();
    assert_eq!(&bytes[..], &good[..]);
    let (s, _, _) = h
        .send(
            Request::get(&url)
                .header(header::IF_NONE_MATCH, etag)
                .body(Body::empty())
                .unwrap_or_default(),
        )
        .await;
    assert_eq!(s, StatusCode::NOT_MODIFIED);

    // Removing it brings back the site name; a second removal is a 404.
    let remove = || authed("DELETE", path, None, &owner, Some(&csrf));
    assert_eq!(h.send(remove()).await.0, StatusCode::NO_CONTENT);
    assert_eq!(h.send(remove()).await.0, StatusCode::NOT_FOUND);
    assert_eq!(site().await["logo"]["light"], Value::Null);
    let (s, _, _) = h
        .send(
            Request::get("/api/v1/site/logo/light")
                .body(Body::empty())
                .unwrap_or_default(),
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Customers can't change branding.
    let (customer, customer_csrf) = h.signed_in("customer@example.com").await;
    let (s, _, _) = h
        .send(upload(
            path,
            "image/svg+xml",
            good,
            &customer,
            &customer_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let (_, _, events) = h.send(get("/api/v1/admin/audit-events", &owner)).await;
    let actions: Vec<&str> = events
        .as_array()
        .map(|a| a.iter().filter_map(|e| e["action"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(
        actions[..2],
        [
            "settings.branding.logo_removed",
            "settings.branding.logo_uploaded",
        ]
    );
    assert_eq!(
        actions
            .iter()
            .filter(|a| **a == "settings.branding.colors_updated")
            .count(),
        2
    );
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn modules_bundles_and_entitlements() {
    let h = Harness::new().await;
    // Pretend this version ships two modules.
    sqlx::query("UPDATE modules SET shipped = true WHERE key IN ('agents', 'knowledge')")
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let new_org = |name: &'static str| {
        authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": name })),
            &alice,
            Some(&alice_csrf),
        )
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();

    // Before any bundle: the catalogue shows what ships, nothing enabled.
    let (s, _, first) = h.send(new_org("First")).await;
    assert_eq!(s, StatusCode::CREATED);
    let first = id(&first);
    let (s, _, body) = h
        .send(get(&format!("/api/v1/tenants/{first}/modules"), &alice))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["bundles"], json!([]));
    let keys: Vec<&str> = body["modules"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["key"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(
        keys,
        [
            "agents",
            "knowledge",
            "workflows",
            "tools",
            "monitoring",
            "workforce",
            "markets",
            "social",
            "shop"
        ]
    );
    assert_eq!(body["modules"][0]["enabled"], false);
    assert_eq!(body["modules"][0]["name"]["bn-BD"], "এজেন্ট");
    let (_, _, nav) = h
        .send(get(&format!("/api/v1/tenants/{first}/navigation"), &alice))
        .await;
    assert_eq!(
        nav,
        json!([{ "key": "workspaces" }, { "key": "members" }, { "key": "modules" }, { "key": "credits" }, { "key": "audit" }])
    );

    // Bundles are checked.
    let bundle = |key: &str, name: Value, modules: Value| json!({ "key": key, "name": name, "modules": modules, "is_default": true });
    let field = |body: &Value| {
        (
            body["error"]["details"]["fields"][0]["field"].clone(),
            body["error"]["details"]["fields"][0]["code"].clone(),
        )
    };
    let (s, _, body) = h
        .send(admin(
            "POST",
            "/api/v1/admin/bundles",
            Some(bundle("Bad Key", json!({ "en": "x" }), json!([]))),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(field(&body), (json!("key"), json!("invalid")));
    let (_, _, body) = h
        .send(admin(
            "POST",
            "/api/v1/admin/bundles",
            Some(bundle("starter", json!({ "bn-BD": "স্টার্টার" }), json!([]))),
        ))
        .await;
    assert_eq!(
        field(&body),
        (json!("name"), json!("missing_default_language"))
    );
    let (_, _, body) = h
        .send(admin(
            "POST",
            "/api/v1/admin/bundles",
            Some(bundle(
                "starter",
                json!({ "en": "Starter" }),
                json!(["nope"]),
            )),
        ))
        .await;
    assert_eq!(field(&body), (json!("modules"), json!("invalid")));
    let (s, _, starter) = h
        .send(admin(
            "POST",
            "/api/v1/admin/bundles",
            Some(bundle(
                "starter",
                json!({ "en": "Starter", "bn-BD": "স্টার্টার" }),
                json!(["agents"]),
            )),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{starter}");
    assert_eq!(starter["modules"], json!(["agents"]));
    let starter_id = id(&starter);
    let (s, _, _) = h
        .send(admin(
            "POST",
            "/api/v1/admin/bundles",
            Some(bundle("starter", json!({ "en": "Again" }), json!([]))),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);

    // A new organization gets the default bundle; the menu and the server
    // check follow.
    let (_, _, second) = h.send(new_org("Second")).await;
    let second = id(&second);
    let (_, _, body) = h
        .send(get(&format!("/api/v1/tenants/{second}/modules"), &alice))
        .await;
    assert_eq!(body["bundles"][0]["key"], "starter");
    assert_eq!(body["modules"][0]["enabled"], true);
    assert_eq!(body["modules"][0]["bundles"][0]["key"], "starter");
    assert_eq!(body["modules"][1]["enabled"], false);
    let (_, _, nav) = h
        .send(get(&format!("/api/v1/tenants/{second}/navigation"), &alice))
        .await;
    assert_eq!(nav[1]["key"], "module:agents");
    let alice_id: Uuid =
        sqlx::query_scalar("SELECT id FROM users WHERE email = 'alice@example.com'")
            .fetch_one(&h.owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    let second_id: Uuid = second.parse().unwrap_or_default();
    let check = |module: &'static str| {
        let pool = h.pool.clone();
        async move {
            let mut tx = tenancy::context::scoped(&pool, alice_id, Some(second_id))
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            tenancy::modules::require_module(&mut tx, second_id, module)
                .await
                .is_ok()
        }
    };
    assert!(check(tenancy::modules::keys::AGENTS).await);
    assert!(!check(tenancy::modules::keys::KNOWLEDGE).await);

    // Customers can't give themselves bundles, even with the database role.
    let mut tx = tenancy::context::scoped(&h.pool, alice_id, Some(second_id))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let forged = sqlx::query(
        "INSERT INTO tenant_modules (tenant_id, module_key, source) VALUES ($1, 'knowledge', 'staff')",
    )
    .bind(second_id)
    .execute(&mut *tx)
    .await;
    assert!(forged.is_err());
    drop(tx);

    // Staff give a single module, and a bundle, to the first organization.
    let path = |rest: &str| format!("/api/v1/admin/tenants/{first}/{rest}");
    assert_eq!(
        h.send(admin("PUT", &path("modules/knowledge"), None))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        h.send(admin("PUT", &path(&format!("bundles/{starter_id}")), None))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let (_, _, view) = h.send(get(&path("modules"), &staff)).await;
    assert_eq!(view["enabled"], json!(["agents", "knowledge"]));
    assert_eq!(view["tenant"]["name"], "First");
    assert_eq!(view["bundles"][0]["source"], "staff");
    assert_eq!(
        h.send(admin("DELETE", &path("modules/knowledge"), None))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        h.send(admin("DELETE", &path("modules/knowledge"), None))
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // Switching a module off removes it everywhere until it is switched on.
    let switch = |available: bool| {
        admin(
            "PUT",
            "/api/v1/admin/modules/agents",
            Some(json!({
                "name": { "en": "Doots", "bn-BD": "দূত" },
                "description": { "en": "Agents." },
                "available": available,
                "sort_order": 1
            })),
        )
    };
    assert_eq!(h.send(switch(false)).await.0, StatusCode::NO_CONTENT);
    assert!(!check(tenancy::modules::keys::AGENTS).await);
    let (_, _, modules) = h.send(get("/api/v1/admin/modules", &staff)).await;
    assert_eq!(modules[0]["available"], false);
    assert_eq!(modules[0]["tenant_count"], 2);
    assert_eq!(modules[2]["shipped"], true);
    assert_eq!(modules[3]["shipped"], true);
    assert_eq!(modules[4]["shipped"], true);
    assert_eq!(h.send(switch(true)).await.0, StatusCode::NO_CONTENT);
    assert!(check(tenancy::modules::keys::AGENTS).await);

    // Archived bundles stay with the organizations that have them, but can't
    // be given again.
    let (s, _, body) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/bundles/{starter_id}"),
            Some(json!({
                "name": { "en": "Starter" }, "modules": ["agents", "knowledge"],
                "status": "archived", "is_default": false
            })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["tenant_count"], 2);
    assert!(check(tenancy::modules::keys::KNOWLEDGE).await);
    let (_, _, third) = h.send(new_org("Third")).await;
    let third = id(&third);
    let (s, _, body) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{third}/bundles/{starter_id}"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(body["error"]["details"]["reason"], "bundle_archived");

    // Outsiders and customers get nothing.
    let (bob, _) = h.signed_in("bob@example.com").await;
    assert_eq!(
        h.send(get(&format!("/api/v1/tenants/{second}/modules"), &bob))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.send(get("/api/v1/admin/bundles", &alice)).await.0,
        StatusCode::FORBIDDEN
    );

    let (_, _, events) = h.send(get("/api/v1/admin/audit-events", &staff)).await;
    let mut actions: Vec<&str> = events
        .as_array()
        .map(|a| a.iter().filter_map(|e| e["action"].as_str()).collect())
        .unwrap_or_default();
    actions.dedup();
    assert_eq!(
        actions[..6],
        [
            "bundle.updated",
            "module.updated",
            "tenant.module_removed",
            "tenant.bundle_granted",
            "tenant.module_granted",
            "bundle.created",
        ]
    );
    h.drop().await;
}

/// The stand-in provider's key: obviously fake, low entropy.
const FAKE_AZURE_KEY: &str = "fakefakefakefake";

/// A stand-in for Azure OpenAI's v1 chat completions: checks the key and
/// answers with fixed usage. Deployment `missing` answers 404.
/// The planner's answer: a plan for the goal in the user message. The goal
/// decides: "BUSY" makes every model but `backup` busy; "BADPLAN" names an
/// unknown capability the first time and is fixed when told; "NOPLAN" never
/// is. The plan uses the agent called Researcher, asks for a "Fact checker"
/// offering what Researcher offers (the factory reuses Researcher) and a
/// new "Copywriter".
fn fake_plan(body: &Value) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let prompt = messages
        .get(1)
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default()
        .to_owned();
    if prompt.contains("BUSY") && body["model"] != "backup" {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            axum::Json(json!({ "error": { "code": "429" } })),
        )
            .into_response();
    }
    let retry = messages.len() > 2;
    let researcher = prompt
        .lines()
        .find(|l| l.contains("| Researcher |"))
        .and_then(|l| l.trim_start_matches("- ").split(" | ").next())
        .unwrap_or("00000000-0000-0000-0000-000000000000")
        .to_owned();
    let bad = prompt.contains("NOPLAN") || (prompt.contains("BADPLAN") && !retry);
    let write_caps = if bad {
        json!(["no.such"])
    } else {
        json!(["content.write"])
    };
    let plan = json!({
        "version": 1, "understanding": "Launch the course", "requirements": ["A landing page"],
        "tasks": [
            { "key": "research", "title": "Research the market", "instruction": "Find what students need.",
              "agent": { "use": researcher }, "capabilities": ["research.web"], "estimated_credits": 1 },
            { "key": "check", "title": "Check the facts", "instruction": "Check the findings.",
              "agent": { "create": { "name": "Fact checker", "role": "Researcher", "capabilities": ["research.web"] } },
              "depends_on": ["research"], "estimated_credits": 1 },
            { "key": "write", "title": "Write the page", "instruction": "Write the landing page.",
              "agent": { "create": { "name": "Copywriter", "role": "Copywriter", "goal": "Clear pages",
                                     "capabilities": write_caps } },
              "depends_on": ["research", "check"], "estimated_credits": 2 }
        ],
        "deliverables": ["Landing page"], "risks": []
    });
    axum::Json(json!({
        "choices": [{ "message": { "role": "assistant", "content": format!("```json\n{plan}\n```") }, "finish_reason": "stop" }],
        "usage": { "prompt_tokens": 300, "completion_tokens": 200 }
    }))
    .into_response()
}

async fn fake_azure() -> String {
    use axum::routing::post as axum_post;
    async fn chat(
        headers: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        use axum::response::IntoResponse as _;
        if headers.get("api-key").and_then(|v| v.to_str().ok()) != Some(FAKE_AZURE_KEY) {
            return (
                StatusCode::UNAUTHORIZED,
                axum::Json(json!({ "error": { "code": "401" } })),
            )
                .into_response();
        }
        if body["model"] == "missing" {
            return (
                StatusCode::NOT_FOUND,
                axum::Json(json!({ "error": { "code": "DeploymentNotFound" } })),
            )
                .into_response();
        }
        assert!(body.get("temperature").is_none());
        if body["stream"] == true {
            // Agents: the instructions first, then the conversation. The reply
            // repeats the last message and counts the messages it was sent.
            assert_eq!(body["messages"][0]["role"], "system");
            assert_eq!(body["stream_options"]["include_usage"], true);
            let messages = body["messages"].as_array().map_or(0, Vec::len);
            let last = body["messages"][messages - 1]["content"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            let piece = |text: &str| {
                format!(
                    "data: {}\n\n",
                    json!({ "choices": [{ "delta": { "content": text } }] })
                )
            };
            let sse = [
                piece("You said: "),
                piece(&format!("{last} ({messages} messages)")),
                format!(
                    "data: {}\n\n",
                    json!({ "choices": [{ "delta": {}, "finish_reason": "stop" }] })
                ),
                format!(
                    "data: {}\n\n",
                    json!({ "choices": [], "usage": { "prompt_tokens": 100, "completion_tokens": 20 } })
                ),
                "data: [DONE]\n\n".to_owned(),
            ]
            .concat();
            return ([("content-type", "text/event-stream")], sse).into_response();
        }
        if body["messages"][0]["content"]
            .as_str()
            .is_some_and(|c| c.contains("Master AI CEO"))
        {
            return fake_plan(&body);
        }
        if body["max_completion_tokens"] != 1024 {
            // Workflow steps: the last message decides. "BUSY" makes the
            // provider busy; otherwise the reply echoes it, upper-cased.
            // With tools: "WEATHER" asks for the first tool (city Dhaka);
            // a tool's result is answered with "Tool said: …".
            let messages = body["messages"].as_array().cloned().unwrap_or_default();
            let last_message = messages.last().cloned().unwrap_or_default();
            if last_message["role"] == "tool" {
                return axum::Json(json!({
                    "choices": [{ "message": { "role": "assistant", "content": format!("Tool said: {}", last_message["content"].as_str().unwrap_or_default()) }, "finish_reason": "stop" }],
                    "usage": { "prompt_tokens": 50, "completion_tokens": 10 }
                }))
                .into_response();
            }
            if let Some(tool) = body["tools"][0]["function"]["name"].as_str()
                && last_message["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("WEATHER"))
            {
                assert_eq!(body["tools"][0]["type"], "function");
                return axum::Json(json!({
                    "choices": [{ "message": { "role": "assistant", "content": null, "tool_calls": [{
                        "id": "call_1", "type": "function",
                        "function": { "name": tool, "arguments": if tool == "browser_read" {
                            "{\"url\": \"https://docs.example.com/start\"}"
                        } else if tool == "browser_act" {
                            assert_eq!(body["tools"][0]["function"]["parameters"]["properties"]["steps"]["type"], "array");
                            "{\"url\": \"https://docs.example.com/join\", \"steps\": [{\"action\": \"fill\", \"target\": \"Email\", \"value\": \"a@example.com\"}, {\"action\": \"click\", \"target\": \"Join\"}]}"
                        } else {
                            "{\"city\": \"Dhaka\"}"
                        } }
                    }] }, "finish_reason": "tool_calls" }],
                    "usage": { "prompt_tokens": 50, "completion_tokens": 10 }
                }))
                .into_response();
            }
            let last = messages
                .last()
                .and_then(|m| m["content"].as_str())
                .unwrap_or_default()
                .to_owned();
            if last.contains("BUSY") {
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    axum::Json(json!({ "error": { "code": "429" } })),
                )
                    .into_response();
            }
            return axum::Json(json!({
                "choices": [{ "message": { "role": "assistant", "content": format!("<{}>", last.to_uppercase()) }, "finish_reason": "stop" }],
                "usage": { "prompt_tokens": 100, "completion_tokens": 20 }
            }))
            .into_response();
        }
        axum::Json(json!({
            "choices": [{ "message": { "role": "assistant", "content": "Hello! হ্যালো!" }, "finish_reason": "stop" }],
            "usage": { "prompt_tokens": 1000, "completion_tokens": 2000, "total_tokens": 3000 }
        }))
        .into_response()
    }
    /// Vectors that stand for meaning: refunds and money back point one way,
    /// opening hours another, so a question can match without sharing words.
    async fn embeddings(
        headers: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        use axum::response::IntoResponse as _;
        if headers.get("api-key").and_then(|v| v.to_str().ok()) != Some(FAKE_AZURE_KEY) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        assert_eq!(body["dimensions"], 1536);
        assert_eq!(body["model"], "text-embedding-3-small");
        let inputs = body["input"].as_array().cloned().unwrap_or_default();
        let data: Vec<Value> = inputs
            .iter()
            .enumerate()
            .map(|(index, text)| {
                let t = text.as_str().unwrap_or_default().to_lowercase();
                let mut v = vec![0.0_f32; 1536];
                if ["refund", "money back", "ফেরত"]
                    .iter()
                    .any(|w| t.contains(w))
                {
                    v[0] = 1.0;
                }
                if ["open", "hours"].iter().any(|w| t.contains(w)) {
                    v[1] = 1.0;
                }
                v[2] = 0.1;
                json!({ "index": index, "embedding": v })
            })
            .collect();
        axum::Json(json!({ "data": data, "usage": { "prompt_tokens": 10 * inputs.len() } }))
            .into_response()
    }
    let app = axum::Router::new()
        .route("/openai/v1/chat/completions", axum_post(chat))
        .route("/openai/v1/embeddings", axum_post(embeddings));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn ai_providers_models_and_usage() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };

    // The agent module was renamed from doots.
    let (_, _, modules) = h.send(admin("GET", "/api/v1/admin/modules", None)).await;
    assert_eq!(modules[0]["key"], "agents", "{modules}");
    assert_eq!(modules[0]["name"]["en"], "Agents");

    // Endpoints must be the provider's own HTTPS addresses.
    for bad in [
        "https://evil.example",
        "http://10.0.0.1:80",
        "http://localhost:1",
    ] {
        let (s, _, body) = h
            .send(admin(
                "POST",
                "/api/v1/admin/ai/providers",
                Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": bad, "api_key": FAKE_AZURE_KEY })),
            ))
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {body}");
        assert_eq!(body["error"]["details"]["fields"][0]["field"], "endpoint");
    }
    let (s, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": "wrong-key-0000" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{provider}");
    assert!(provider.get("api_key").is_none());
    assert_eq!(provider["key_set"], true);
    let provider_id = provider["id"].as_str().unwrap_or_default().to_owned();
    // The key is stored sealed, never in clear.
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT key_sealed FROM ai_providers")
        .fetch_one(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(!sealed.windows(4).any(|w| w == b"wron"));

    let model = |deployment: &str, default: bool| {
        json!({
            "provider_id": provider_id, "deployment": deployment, "name": "GPT-5 mini",
            "enabled": true, "is_default": default, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })
    };
    let (s, _, m1) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(model("gpt-5-mini", true)),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{m1}");
    assert_eq!(m1["is_default"], true);
    assert_eq!(m1["input_price"], "0.25");
    let m1_id = m1["id"].as_str().unwrap_or_default().to_owned();
    let (s, _, _) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(model("gpt-5-mini", false)),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (s, _, m2) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(model("missing", true)),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{m2}");
    let m2_id = m2["id"].as_str().unwrap_or_default().to_owned();
    // Only one default.
    let (_, _, list) = h.send(admin("GET", "/api/v1/admin/ai/models", None)).await;
    let defaults: Vec<&Value> = list
        .as_array()
        .map(|a| a.iter().filter(|m| m["is_default"] == true).collect())
        .unwrap_or_default();
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0]["id"], m2_id.as_str());

    // Wrong key: the test says so and is still recorded.
    let test = format!("/api/v1/admin/ai/models/{m1_id}/test");
    let (s, _, r) = h.send(admin("POST", &test, None)).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["ok"], false);
    assert_eq!(r["error"], "key_rejected");

    // A new key; a new endpoint without the key is refused.
    let (s, _, body) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/ai/providers/{provider_id}"),
            Some(json!({ "name": "Azure", "endpoint": "http://127.0.0.1:1", "enabled": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["error"]["details"]["fields"][0]["code"],
        "required_for_new_endpoint"
    );
    let (s, _, _) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/ai/providers/{provider_id}"),
            Some(json!({ "name": "Azure", "endpoint": endpoint, "enabled": true, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);

    let (_, _, r) = h.send(admin("POST", &test, None)).await;
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["reply"], "Hello! হ্যালো!");
    assert_eq!(r["input_tokens"], 1000);
    assert_eq!(r["output_tokens"], 2000);
    // 1000 × $0.25/M + 2000 × $2/M = $0.00425
    assert_eq!(r["cost_usd"], "0.00425000");
    let (_, _, r) = h
        .send(admin(
            "POST",
            &format!("/api/v1/admin/ai/models/{m2_id}/test"),
            None,
        ))
        .await;
    assert_eq!(r["error"], "deployment_not_found", "{r}");

    let (_, _, m1) = h
        .send(admin(
            "GET",
            &format!("/api/v1/admin/ai/models/{m1_id}"),
            None,
        ))
        .await;
    assert_eq!(m1["usage"]["calls"], 2, "{m1}");
    assert_eq!(m1["usage"]["errors"], 1);
    assert_eq!(m1["usage"]["cost_usd"], "0.00425");

    // A model can't be the default while switched off.
    let mut off = model("gpt-5-mini", true);
    off["enabled"] = json!(false);
    let (s, _, body) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/ai/models/{m1_id}"),
            Some(off),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // Usage can't be changed, even by the admin role.
    let tampered = sqlx::query("UPDATE ai_usage SET cost_usd = 0")
        .execute(&h.admin_pool)
        .await;
    assert!(tampered.is_err());

    // Customers can't reach these routes.
    let (member, _) = h.signed_in("member@example.com").await;
    let (s, _, _) = h.send(get("/api/v1/admin/ai/models", &member)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let (_, _, audit) = h
        .send(admin(
            "GET",
            "/api/v1/admin/audit-events?action=ai_model.tested",
            None,
        ))
        .await;
    assert!(audit.to_string().contains("ai_model.tested"), "{audit}");
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn agents_versions_and_templates() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();

    // Agents ship with this version.
    let (_, _, modules) = h.send(admin("GET", "/api/v1/admin/modules", None)).await;
    assert_eq!(modules[0]["key"], "agents");
    assert_eq!(modules[0]["shipped"], true, "{modules}");

    // A provider with a default model, another model, and a switched-off one.
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    let provider_id = id(&provider);
    let mut models = Vec::new();
    for (deployment, name, enabled, default) in [
        ("gpt-5-mini", "GPT-5 mini", true, true),
        ("gpt-5", "GPT-5", true, false),
        ("old", "Old model", false, false),
    ] {
        let (s, _, m) = h
            .send(admin(
                "POST",
                "/api/v1/admin/ai/models",
                Some(json!({
                    "provider_id": provider_id, "deployment": deployment, "name": name,
                    "enabled": enabled, "is_default": default, "input_price": "0", "output_price": "0",
                    "max_output_tokens": 4000,
                })),
            ))
            .await;
        assert_eq!(s, StatusCode::CREATED, "{m}");
        models.push(id(&m));
    }
    let (mini, big, old) = (&models[0], &models[1], &models[2]);

    // Templates: a published one and a draft. Names need the default language.
    let template = |name: Value, published: bool, model: Option<&String>| {
        json!({
            "name": name, "description": { "en": "Answers questions from parents." },
            "instructions": "You help parents. Be brief.", "model_id": model,
            "published": published, "sort_order": 1,
        })
    };
    let (s, _, body) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/agent-templates",
            Some(template(json!({ "bn-BD": "সহায়ক" }), true, None)),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["details"]["fields"][0]["code"],
        "missing_default_language"
    );
    let (s, _, body) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/agent-templates",
            Some(template(json!({ "en": "Helper" }), true, Some(old))),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["details"]["fields"][0]["field"], "model_id");
    let (s, _, published) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/agent-templates",
            Some(template(
                json!({ "en": "Parent helper", "bn-BD": "অভিভাবক সহায়ক" }),
                true,
                None,
            )),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{published}");
    let template_id = id(&published);
    let (_, _, draft) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/agent-templates",
            Some(template(json!({ "en": "Draft" }), false, Some(big))),
        ))
        .await;
    let draft_id = id(&draft);

    // An organization without the module can't use agents.
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let agents_path = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents");
    let (s, _, body) = h.send(get(&agents_path, &alice)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "module_not_enabled");
    let (s, _, _) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/agents"),
            None,
        ))
        .await;
    assert!(s.is_success(), "{s}");

    // Options: switched-on models, default first; published templates only.
    let (s, _, options) = h
        .send(get(
            &format!("/api/v1/tenants/{tenant}/agent-options"),
            &alice,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{options}");
    let ids: Vec<&str> = options["models"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["id"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(ids, [mini.as_str(), big.as_str()]);
    assert_eq!(options["templates"].as_array().map(Vec::len), Some(1));
    assert_eq!(options["templates"][0]["name"]["bn-BD"], "অভিভাবক সহায়ক");

    // Create from the template, on the default model.
    let new_agent = |name: &str, model: Option<&String>, template: Option<&String>| {
        json!({
            "name": name, "description": "For parents", "instructions": "You help parents. Be brief.",
            "model_id": model, "template_id": template,
        })
    };
    let (s, _, agent) = h
        .send(as_alice(
            "POST",
            &agents_path,
            Some(new_agent(" Parent helper ", None, Some(&template_id))),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{agent}");
    assert_eq!(agent["name"], "Parent helper");
    assert_eq!(agent["version"], 1);
    assert_eq!(agent["model_id"], Value::Null);
    assert_eq!(agent["model_name"], "GPT-5 mini");
    assert_eq!(agent["can_manage"], true);
    let agent_id = id(&agent);
    let agent_path = format!("{agents_path}/{agent_id}");

    for (body, status, what) in [
        (
            new_agent("Parent helper", None, None),
            StatusCode::CONFLICT,
            "agent_exists",
        ),
        (
            new_agent("Other", Some(old), None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "model_id",
        ),
        (
            new_agent("Other", None, Some(&draft_id)),
            StatusCode::UNPROCESSABLE_ENTITY,
            "template_id",
        ),
        (
            json!({ "name": "Other", "instructions": "  " }),
            StatusCode::UNPROCESSABLE_ENTITY,
            "instructions",
        ),
    ] {
        let (s, _, r) = h.send(as_alice("POST", &agents_path, Some(body))).await;
        assert_eq!(s, status, "{what}: {r}");
        let got = r["error"]["details"]["reason"]
            .as_str()
            .or_else(|| r["error"]["details"]["fields"][0]["field"].as_str());
        assert_eq!(got, Some(what));
    }

    // A new name alone keeps the version; new instructions or model add one.
    let update = |name: &str, instructions: &str, model: Option<&String>, base: i64| json!({ "name": name, "description": "", "instructions": instructions, "model_id": model, "base_version": base });
    let (s, _, a) = h
        .send(as_alice(
            "PUT",
            &agent_path,
            Some(update("Helper", "You help parents. Be brief.", None, 1)),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{a}");
    assert_eq!(
        (a["name"].as_str(), a["version"].as_i64()),
        (Some("Helper"), Some(1))
    );
    let (_, _, a) = h
        .send(as_alice(
            "PUT",
            &agent_path,
            Some(update("Helper", "Answer in Bangla.", Some(big), 1)),
        ))
        .await;
    assert_eq!(a["version"], 2, "{a}");
    assert_eq!(a["model_name"], "GPT-5");
    // Someone else saved in between.
    let (s, _, r) = h
        .send(as_alice(
            "PUT",
            &agent_path,
            Some(update("Helper", "Stale edit", None, 1)),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(r["error"]["details"]["reason"], "version_changed");

    // History, newest first; restoring adds a version.
    let (_, _, versions) = h.send(get(&format!("{agent_path}/versions"), &alice)).await;
    assert_eq!(versions.as_array().map(Vec::len), Some(2), "{versions}");
    assert_eq!(versions[0]["version"], 2);
    assert_eq!(versions[1]["model_name"], "GPT-5 mini");
    assert_eq!(versions[1]["created_by_name"], "Rahim Uddin");
    let (s, _, a) = h
        .send(as_alice(
            "POST",
            &format!("{agent_path}/versions/1/restore"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{a}");
    assert_eq!(a["version"], 3);
    assert_eq!(a["instructions"], "You help parents. Be brief.");
    assert_eq!(a["model_id"], Value::Null);
    let (s, _, r) = h
        .send(as_alice(
            "POST",
            &format!("{agent_path}/versions/3/restore"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(r["error"]["details"]["reason"], "already_current");
    let (_, _, versions) = h.send(get(&format!("{agent_path}/versions"), &alice)).await;
    assert_eq!(versions[0]["restored_from"], 1);

    // Versions can't be changed, even by the database owner.
    let changed = sqlx::query("UPDATE agent_versions SET instructions = 'x'")
        .execute(&h.owner)
        .await;
    assert!(changed.is_err());

    // A switched-off model shows as unavailable; restoring onto it is refused.
    sqlx::query("UPDATE ai_models SET enabled = false WHERE id = $1::uuid")
        .bind(big)
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (s, _, r) = h
        .send(as_alice(
            "POST",
            &format!("{agent_path}/versions/2/restore"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(r["error"]["details"]["reason"], "model_unavailable");

    // A member reads but can't change; outsiders see nothing.
    let (bob, bob_csrf) = h.signed_in("bob@example.com").await;
    sqlx::query(
        "WITH m AS (INSERT INTO memberships (id, tenant_id, user_id)
                    SELECT gen_random_uuid(), $1::uuid, id FROM users WHERE email = 'bob@example.com'
                    RETURNING id, tenant_id)
         INSERT INTO role_bindings (id, tenant_id, membership_id, role_key)
         SELECT gen_random_uuid(), tenant_id, id, 'member' FROM m",
    )
    .bind(&tenant)
    .execute(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    let (s, _, list) = h.send(get(&agents_path, &bob)).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list["can_manage"], false);
    assert_eq!(list["agents"][0]["name"], "Helper");
    let (s, _, _) = h
        .send(authed(
            "PUT",
            &agent_path,
            Some(update("Mine", "x", None, 3)),
            &bob,
            Some(&bob_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (carol, _) = h.signed_in("carol@example.com").await;
    assert_eq!(
        h.send(get(&agent_path, &carol)).await.0,
        StatusCode::NOT_FOUND
    );

    // Staff see how many agents came from each template; changes are audited.
    let (_, _, templates) = h
        .send(admin("GET", "/api/v1/admin/ai/agent-templates", None))
        .await;
    assert_eq!(templates[0]["agent_count"], 1, "{templates}");
    let (s, _, _) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/ai/agent-templates/{draft_id}"),
            Some(template(json!({ "en": "Draft" }), true, None)),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(
        h.send(get("/api/v1/admin/ai/agent-templates", &alice))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (_, _, events) = h
        .send(get(
            &format!("/api/v1/tenants/{tenant}/audit-events"),
            &alice,
        ))
        .await;
    let actions: Vec<&str> = events
        .as_array()
        .map(|a| a.iter().filter_map(|e| e["action"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(
        actions[..4],
        [
            "agent.version_restored",
            "agent.updated",
            "agent.updated",
            "agent.created"
        ]
    );
    let (_, _, events) = h.send(get("/api/v1/admin/audit-events", &staff)).await;
    assert_eq!(events[0]["action"], "agent_template.updated");
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn chatting_with_an_agent_streams_and_stays_private() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();

    // An organization with the module and an agent, but no model yet.
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    h.send(admin(
        "PUT",
        &format!("/api/v1/admin/tenants/{tenant}/modules/agents"),
        None,
    ))
    .await;
    let (_, _, agent) = h
        .send(as_alice(
            "POST",
            &format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents"),
            Some(json!({ "name": "Helper", "instructions": "Be brief." })),
        ))
        .await;
    let agent_path = format!(
        "/api/v1/tenants/{tenant}/workspaces/{ws}/agents/{}",
        id(&agent)
    );
    let chat = |who: &str, csrf: &str, body: Value| {
        authed(
            "POST",
            &format!("{agent_path}/chat"),
            Some(body),
            who,
            Some(csrf),
        )
    };
    let events = |text: &str| -> Vec<(String, Value)> {
        text.split("\n\n")
            .filter_map(|block| {
                let name = block.lines().find_map(|l| l.strip_prefix("event: "))?;
                let data = block.lines().find_map(|l| l.strip_prefix("data: "))?;
                Some((
                    name.to_owned(),
                    serde_json::from_str(data).unwrap_or(Value::Null),
                ))
            })
            .collect()
    };

    // No model: the message is kept and the reply says why it failed.
    let (s, headers, text) = h
        .send_text(chat(&alice, &alice_csrf, json!({ "message": "Hello?" })))
        .await;
    assert_eq!(s, StatusCode::OK, "{text}");
    assert_eq!(
        headers.get("content-type").and_then(|v| v.to_str().ok()),
        Some("text/event-stream")
    );
    let ev = events(&text);
    assert_eq!(ev[0].0, "start", "{text}");
    let first_conversation = ev[0].1["conversation_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(ev.last().map(|e| e.0.as_str()), Some("error"));
    assert_eq!(
        ev.last().map(|e| e.1["code"].clone()),
        Some(json!("no_model"))
    );

    // A provider and a default model.
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    let (_, _, model) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(json!({
                "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "GPT-5 mini",
                "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
                "max_output_tokens": 4000,
            })),
        ))
        .await;
    let model_id = id(&model);

    // A new conversation: the reply streams in pieces and is stored.
    let (s, _, text) = h
        .send_text(chat(
            &alice,
            &alice_csrf,
            json!({ "message": "  What is 2+2?  " }),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{text}");
    let ev = events(&text);
    let names: Vec<&str> = ev.iter().map(|e| e.0.as_str()).collect();
    assert_eq!(names, ["start", "delta", "delta", "done"], "{text}");
    assert_eq!(ev[0].1["message"]["content"], "What is 2+2?");
    assert_eq!(ev[1].1["text"], "You said: ");
    let conversation = ev[0].1["conversation_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_ne!(conversation, first_conversation);
    assert_eq!(
        ev[3].1["message"]["content"],
        "You said: What is 2+2? (2 messages)"
    );
    assert_eq!(ev[3].1["message"]["agent_version"], 1);

    // Continuing it sends the history: instructions, question, reply, new question.
    let (_, _, text) = h
        .send_text(chat(
            &alice,
            &alice_csrf,
            json!({ "conversation_id": conversation, "message": "And 3+3?" }),
        ))
        .await;
    let ev = events(&text);
    assert_eq!(
        ev.last().map(|e| e.1["message"]["content"].clone()),
        Some(json!("You said: And 3+3? (4 messages)")),
        "{text}"
    );

    // The conversation list and its messages.
    let (_, _, list) = h
        .send(get(&format!("{agent_path}/conversations"), &alice))
        .await;
    assert_eq!(list.as_array().map(Vec::len), Some(2), "{list}");
    assert_eq!(list[0]["id"], conversation.as_str());
    assert_eq!(list[0]["title"], "What is 2+2?");
    let (_, _, detail) = h
        .send(get(
            &format!("{agent_path}/conversations/{conversation}"),
            &alice,
        ))
        .await;
    let roles: Vec<&str> = detail["messages"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["role"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(roles, ["user", "assistant", "user", "assistant"]);

    // Usage is recorded for the organization, with cost.
    let (calls, cost): (i64, String) = sqlx::query_as(
        "SELECT count(*), sum(cost_usd)::text FROM ai_usage
          WHERE purpose = 'agent' AND tenant_id = $1::uuid AND model_id = $2::uuid AND status = 'ok'",
    )
    .bind(&tenant)
    .bind(&model_id)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(calls, 2);
    // Each call: 100 × 0.25 + 20 × 2 = 65 per million.
    assert_eq!(cost, "0.00013000");

    // Messages can't be changed, even by the database owner.
    assert!(
        sqlx::query("UPDATE agent_messages SET content = 'x'")
            .execute(&h.owner)
            .await
            .is_err()
    );

    // Empty messages are refused before anything is stored.
    let (s, _, body) = h
        .send(chat(&alice, &alice_csrf, json!({ "message": "   " })))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["details"]["fields"][0]["field"], "message");

    // Another member can chat, but can't see or continue Alice's conversation.
    let (bob, bob_csrf) = h.signed_in("bob@example.com").await;
    let (carol, carol_csrf) = h.signed_in("carol@example.com").await;
    for (email, role) in [
        ("bob@example.com", "member"),
        ("carol@example.com", "auditor"),
    ] {
        sqlx::query(
            "WITH m AS (INSERT INTO memberships (id, tenant_id, user_id)
                        SELECT gen_random_uuid(), $1::uuid, id FROM users WHERE email = $2
                        RETURNING id, tenant_id)
             INSERT INTO role_bindings (id, tenant_id, membership_id, role_key)
             SELECT gen_random_uuid(), tenant_id, id, $3 FROM m",
        )
        .bind(&tenant)
        .bind(email)
        .bind(role)
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    }
    let (_, _, list) = h
        .send(get(&format!("{agent_path}/conversations"), &bob))
        .await;
    assert_eq!(list, json!([]));
    assert_eq!(
        h.send(get(
            &format!("{agent_path}/conversations/{conversation}"),
            &bob
        ))
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (s, _, _) = h
        .send(chat(
            &bob,
            &bob_csrf,
            json!({ "conversation_id": conversation, "message": "Hi" }),
        ))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, text) = h
        .send_text(chat(&bob, &bob_csrf, json!({ "message": "Hi" })))
        .await;
    assert_eq!(s, StatusCode::OK, "{text}");
    // Auditors look at agents but don't chat.
    let (s, _, _) = h
        .send(chat(&carol, &carol_csrf, json!({ "message": "Hi" })))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // Outsiders see nothing.
    let (dave, dave_csrf) = h.signed_in("dave@example.com").await;
    let (s, _, _) = h
        .send(chat(&dave, &dave_csrf, json!({ "message": "Hi" })))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn credits_pay_for_agent_replies() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();

    // A new organization starts with the default 100 credits.
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let credits_path = format!("/api/v1/tenants/{tenant}/credits");
    let (s, _, c) = h.send(get(&credits_path, &alice)).await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["balance"], "100.0000");
    assert_eq!(c["entries"][0]["kind"], "starting");
    let (_, _, nav) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/navigation"), &alice))
        .await;
    assert!(nav.to_string().contains("\"credits\""), "{nav}");

    // Staff set the price: 2000 credits per dollar, 50 to start.
    let (_, _, settings) = h
        .send(admin("GET", "/api/v1/admin/billing/credits", None))
        .await;
    assert_eq!(
        settings,
        json!({ "credits_per_usd": "1000", "starting_credits": "100" })
    );
    let (s, _, body) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/billing/credits",
            Some(json!({ "credits_per_usd": "-1", "starting_credits": "50" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["details"]["fields"][0]["field"],
        "credits_per_usd"
    );
    let (s, _, saved) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/billing/credits",
            Some(json!({ "credits_per_usd": "2000.00", "starting_credits": "50" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert_eq!(
        saved,
        json!({ "credits_per_usd": "2000", "starting_credits": "50" })
    );

    // An agent and a model; a reply costs 100 × 0.25 + 20 × 2 = $0.000065,
    // which is 0.13 credits at 2000 per dollar.
    h.send(admin(
        "PUT",
        &format!("/api/v1/admin/tenants/{tenant}/modules/agents"),
        None,
    ))
    .await;
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    h.send(admin(
        "POST",
        "/api/v1/admin/ai/models",
        Some(json!({
            "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "GPT-5 mini",
            "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })),
    ))
    .await;
    let (_, _, agent) = h
        .send(as_alice(
            "POST",
            &format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents"),
            Some(json!({ "name": "Helper", "instructions": "Be brief." })),
        ))
        .await;
    let chat_path = format!(
        "/api/v1/tenants/{tenant}/workspaces/{ws}/agents/{}/chat",
        id(&agent)
    );
    let (s, _, text) = h
        .send_text(as_alice(
            "POST",
            &chat_path,
            Some(json!({ "message": "Hi" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{text}");
    assert!(text.contains("event: done"), "{text}");
    let (_, _, c) = h.send(get(&credits_path, &alice)).await;
    assert_eq!(c["balance"], "99.8700", "{c}");
    assert_eq!(c["used_last_30_days"], "0.1300");
    assert_eq!(c["entries"][0]["kind"], "usage");
    assert_eq!(c["entries"][0]["amount"], "-0.1300");
    assert_eq!(c["entries"][0]["user_name"], "Rahim Uddin");

    // Staff adjustments need a valid amount and a reason.
    let adjust_path = format!("/api/v1/admin/tenants/{tenant}/credits");
    for (body, field) in [
        (json!({ "amount": "1e3", "reason": "x" }), "amount"),
        (json!({ "amount": "0", "reason": "x" }), "amount"),
        (json!({ "amount": "5", "reason": "  " }), "reason"),
    ] {
        let (s, _, b) = h.send(admin("POST", &adjust_path, Some(body))).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
        assert_eq!(b["error"]["details"]["fields"][0]["field"], field);
    }
    let (s, _, after) = h
        .send(admin(
            "POST",
            &adjust_path,
            Some(json!({ "amount": "-99.87", "reason": "Test: use them up" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{after}");
    assert_eq!(after["balance"], "0.0000");
    assert_eq!(after["entries"][0]["kind"], "adjustment");
    assert_eq!(after["entries"][0]["by_email"], "owner@example.com");
    let logged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM platform_audit_events WHERE action = 'tenant.credits.adjusted'",
    )
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(logged, 1);

    // No credits, no chat; credits again, chat again.
    let (s, _, body) = h
        .send(as_alice(
            "POST",
            &chat_path,
            Some(json!({ "message": "Hi" })),
        ))
        .await;
    assert_eq!(s, StatusCode::PAYMENT_REQUIRED);
    assert_eq!(body["error"]["code"], "insufficient_credits");
    h.send(admin(
        "POST",
        &adjust_path,
        Some(json!({ "amount": "10", "reason": "Top-up" })),
    ))
    .await;
    let (s, _, _) = h
        .send_text(as_alice(
            "POST",
            &chat_path,
            Some(json!({ "message": "Hi" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK);

    // Entries can't be changed; organizations created now start with 50.
    assert!(
        sqlx::query("UPDATE credit_entries SET amount = 1")
            .execute(&h.owner)
            .await
            .is_err()
    );
    let (bob, bob_csrf) = h.signed_in("bob@example.com").await;
    let (_, _, org2) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Shop" })),
            &bob,
            Some(&bob_csrf),
        ))
        .await;
    let (_, _, c) = h
        .send(get(&format!("/api/v1/tenants/{}/credits", id(&org2)), &bob))
        .await;
    assert_eq!(c["balance"], "50.0000", "{c}");

    // Only billing readers see credits; outsiders see nothing.
    assert_eq!(
        h.send(get(&credits_path, &bob)).await.0,
        StatusCode::NOT_FOUND
    );
    sqlx::query(
        "WITH m AS (INSERT INTO memberships (id, tenant_id, user_id)
                    SELECT gen_random_uuid(), $1::uuid, id FROM users WHERE email = 'bob@example.com'
                    RETURNING id, tenant_id)
         INSERT INTO role_bindings (id, tenant_id, membership_id, role_key)
         SELECT gen_random_uuid(), tenant_id, id, 'member' FROM m",
    )
    .bind(&tenant)
    .execute(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        h.send(get(&credits_path, &bob)).await.0,
        StatusCode::FORBIDDEN
    );
    h.drop().await;
}

fn upload_file(path: &str, data: &[u8], session: &str, csrf: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header("origin", ORIGIN)
        .header(header::COOKIE, format!("dhabok_session={session}"))
        .header("x-csrf-token", csrf)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(data.to_vec()))
        .unwrap_or_default()
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn agents_answer_from_knowledge() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let field_code = |b: &Value| {
        b["error"]["details"]["fields"][0]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };

    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let docs = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/knowledge");
    let up = |name: &str, data: &[u8]| {
        upload_file(&format!("{docs}?name={name}"), data, &alice, &alice_csrf)
    };

    // Without the module there is nothing.
    let (s, _, body) = h.send(get(&docs, &alice)).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "module_not_enabled");
    for module in ["agents", "knowledge"] {
        h.send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
            None,
        ))
        .await;
    }
    let (s, _, list) = h.send(get(&docs, &alice)).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list["can_manage"], true);
    assert_eq!(list["rules"]["max_file_mb"], 10);

    // Files that can't be used are refused, with a reason.
    let (s, _, b) = h.send(up("tool.exe", b"MZ")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(field_code(&b), "type_not_allowed");
    let (_, _, b) = h.send(up("scan.pdf", b"%PDF-1.7 nothing here")).await;
    assert_eq!(field_code(&b), "unreadable");
    let (_, _, b) = h.send(up("empty.txt", b" \n ")).await;
    assert_eq!(field_code(&b), "no_text");

    // A document bigger than the API's usual body limit, in two languages.
    let mut policy = String::from(
        "# Refund policy\n\nRefunds are possible within 30 days of purchase.\n\nফেরত: কেনার ৩০ দিনের মধ্যে টাকা ফেরত পাওয়া যায়।\n\n",
    );
    while policy.len() < 100 * 1024 {
        policy.push_str("Opening hours are nine to five on weekdays.\n\n");
    }
    let (s, _, doc) = h.send(up("Refund%20policy.md", policy.as_bytes())).await;
    assert_eq!(s, StatusCode::CREATED, "{doc}");
    assert_eq!(doc["name"], "Refund policy.md");
    assert_eq!(doc["file_type"], "md");
    assert!(doc["passage_count"].as_i64().unwrap_or(0) > 50, "{doc}");
    assert_eq!(doc["uploaded_by_name"], "Rahim Uddin");

    // The original comes back as a download.
    let (s, headers, text) = h
        .send_text(get(&format!("{docs}/{}/file", id(&doc)), &alice))
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(text, policy);
    assert!(
        headers[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap_or_default()
            .starts_with("attachment;")
    );

    // An agent set to use knowledge gets the matching passages.
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    h.send(admin(
        "POST",
        "/api/v1/admin/ai/models",
        Some(json!({
            "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "GPT-5 mini",
            "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })),
    ))
    .await;
    let (_, _, options) = h
        .send(get(
            &format!("/api/v1/tenants/{tenant}/agent-options"),
            &alice,
        ))
        .await;
    assert_eq!(options["knowledge"], true);
    let (s, _, agent) = h
        .send(as_alice(
            "POST",
            &format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents"),
            Some(json!({ "name": "Helper", "instructions": "Be brief.", "use_knowledge": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{agent}");
    assert_eq!(agent["use_knowledge"], true);
    let chat_path = format!(
        "/api/v1/tenants/{tenant}/workspaces/{ws}/agents/{}/chat",
        id(&agent)
    );
    let (s, _, text) = h
        .send_text(as_alice(
            "POST",
            &chat_path,
            Some(json!({ "message": "How many days do I have for a refund?" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{text}");
    // Instructions, the passages, and the question.
    assert!(text.contains("(3 messages)"), "{text}");
    let done = text
        .split("event: done\ndata: ")
        .nth(1)
        .and_then(|d| d.lines().next())
        .and_then(|d| serde_json::from_str::<Value>(d).ok())
        .unwrap_or_default();
    let sources = &done["message"]["sources"];
    assert_eq!(sources[0]["n"], 1, "{done}");
    assert_eq!(sources[0]["document_name"], "Refund policy.md");
    assert!(
        sources[0]["excerpt"]
            .as_str()
            .unwrap_or_default()
            .contains("within 30 days"),
        "{sources}"
    );
    // Bangla questions find Bangla text.
    let (_, _, text) = h
        .send_text(as_alice(
            "POST",
            &chat_path,
            Some(json!({ "message": "টাকা ফেরত কত দিনের মধ্যে?" })),
        ))
        .await;
    assert!(text.contains("ফেরত"), "{text}");
    assert!(
        text.contains("\"document_name\":\"Refund policy.md\""),
        "{text}"
    );
    // Words match the start of longer words: "কেনা" finds "কেনার", "refund" finds "Refunds".
    for question in ["কেনা", "refund"] {
        let (_, _, text) = h
            .send_text(as_alice(
                "POST",
                &chat_path,
                Some(json!({ "message": question })),
            ))
            .await;
        assert!(
            text.contains("\"document_name\":\"Refund policy.md\""),
            "{question}: {text}"
        );
    }

    // Other organizations can't see it.
    let (bob, _) = h.signed_in("bob@example.com").await;
    assert_eq!(h.send(get(&docs, &bob)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        h.send(get(&format!("{docs}/{}/file", id(&doc)), &bob))
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // Staff rules apply to the next upload.
    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/knowledge/settings",
            Some(json!({ "file_types": ["pdf"], "max_file_mb": 1, "storage_mb_per_org": 1 })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (_, _, b) = h.send(up("notes.txt", b"hello")).await;
    assert_eq!(field_code(&b), "type_not_allowed");
    h.send(admin(
        "PUT",
        "/api/v1/admin/knowledge/settings",
        Some(json!({ "file_types": ["txt"], "max_file_mb": 1, "storage_mb_per_org": 1 })),
    ))
    .await;
    let (_, _, b) = h.send(up("big.txt", &vec![b'a'; 2 * 1024 * 1024])).await;
    assert_eq!(field_code(&b), "too_large");
    let (_, _, b) = h.send(up("more.txt", &vec![b'a'; 1000 * 1024])).await;
    assert_eq!(field_code(&b), "storage_full");

    // Removing a document removes its passages too, and is audited.
    let (s, _, _) = h
        .send(as_alice("DELETE", &format!("{docs}/{}", id(&doc)), None))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, list) = h.send(get(&docs, &alice)).await;
    assert_eq!(list["documents"], json!([]));
    assert_eq!(list["used_bytes"], 0);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM knowledge_passages")
        .fetch_one(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(left, 0);
    let (_, _, events) = h
        .send(get(
            &format!("/api/v1/tenants/{tenant}/audit-events"),
            &alice,
        ))
        .await;
    let events = events.to_string();
    assert!(events.contains("knowledge.document_added"), "{events}");
    assert!(events.contains("knowledge.document_removed"), "{events}");
    h.drop().await;
}

// ---------- payments ----------

const FAKE_STRIPE_KEY: &str = "sk_test_fake123";
static CJ_COST_CENTS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(300);
static CJ_V2_STOCK: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static CJ_ORDERS: Mutex<Vec<Value>> = Mutex::new(Vec::new());
static CJ_PAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
const FAKE_STORE_ID: &str = "dhabo_test";
const FAKE_STORE_PASSWORD: &str = "dhabo_test@ssl";

#[derive(Clone, Default)]
struct FakePay {
    /// Order id -> (minor units, currency) as the provider was asked.
    orders: Arc<Mutex<HashMap<String, (i64, String)>>>,
    /// Stripe sessions the customer has paid.
    paid: Arc<Mutex<Vec<String>>>,
}

/// Stripe and SSLCommerz, faked at one address. `POST /test/stripe-pay/{session}`
/// marks a Stripe session paid. SSLCommerz validation ids are `VAL-{order}`
/// (paid in full) and `LESS-{order}` (paid 1.00).
async fn fake_payments() -> String {
    use axum::extract::{Path as P, Query as Q, State as St};
    use axum::response::IntoResponse as _;
    use axum::routing::{get as g, post as p};

    fn form(body: &str) -> HashMap<String, String> {
        url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect()
    }
    fn bearer_ok(h: &HeaderMap) -> bool {
        h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
            == Some(&format!("Bearer {FAKE_STRIPE_KEY}"))
    }
    async fn stripe_create(
        St(fake): St<FakePay>,
        h: HeaderMap,
        body: String,
    ) -> axum::response::Response {
        if !bearer_ok(&h) {
            return (
                StatusCode::UNAUTHORIZED,
                axum::Json(json!({ "error": { "message": "Invalid API Key" } })),
            )
                .into_response();
        }
        let f = form(&body);
        let order = f["client_reference_id"].clone();
        assert_eq!(f["metadata[order_id]"], order);
        assert_eq!(f["mode"], "payment");
        assert!(f["success_url"].contains(&format!("order={order}")));
        let minor: i64 = f["line_items[0][price_data][unit_amount]"]
            .parse()
            .unwrap_or_default();
        let currency = f["line_items[0][price_data][currency]"].to_ascii_uppercase();
        fake.orders
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(order.clone(), (minor, currency));
        let id = format!("cs_test_{}", order.replace('-', ""));
        axum::Json(json!({ "id": id, "url": format!("https://checkout.stripe.test/c/{id}") }))
            .into_response()
    }
    async fn stripe_get(
        St(fake): St<FakePay>,
        h: HeaderMap,
        P(id): P<String>,
    ) -> axum::response::Response {
        if !bearer_ok(&h) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let orders = fake
            .orders
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let Some((order, (minor, currency))) = orders
            .into_iter()
            .find(|(o, _)| format!("cs_test_{}", o.replace('-', "")) == id)
        else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let paid = fake
            .paid
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&id);
        axum::Json(json!({
            "id": id,
            "payment_status": if paid { "paid" } else { "unpaid" },
            "amount_total": minor,
            "currency": currency.to_ascii_lowercase(),
            "client_reference_id": order,
        }))
        .into_response()
    }
    async fn stripe_pay(St(fake): St<FakePay>, P(id): P<String>) -> StatusCode {
        fake.paid
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(id);
        StatusCode::OK
    }
    async fn ssl_init(St(fake): St<FakePay>, body: String) -> axum::Json<Value> {
        let f = form(&body);
        if f["store_id"] != FAKE_STORE_ID || f["store_passwd"] != FAKE_STORE_PASSWORD {
            return axum::Json(json!({
                "status": "FAILED", "failedreason": "Store Credential Error Or Store is De-active"
            }));
        }
        let order = f["tran_id"].clone();
        // Credits: …/sslcommerz/<order>/success; shop orders: …/shop/<order>/sslcommerz/success.
        assert!(f["success_url"].contains(&order) && f["success_url"].ends_with("/success"));
        assert!(
            f["ipn_url"].ends_with("/sslcommerz/ipn") || f["ipn_url"].ends_with("/sslcommerz-ipn")
        );
        let minor = payments::money::to_minor(&f["total_amount"]).unwrap_or_default();
        fake.orders
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(order.clone(), (minor, f["currency"].clone()));
        axum::Json(json!({
            "status": "SUCCESS",
            "sessionkey": format!("SK{}", order.replace('-', "")),
            "GatewayPageURL": format!("https://sandbox.sslcommerz.test/pay/{order}"),
        }))
    }
    async fn ssl_validate(
        St(fake): St<FakePay>,
        Q(q): Q<HashMap<String, String>>,
    ) -> axum::Json<Value> {
        assert_eq!(q["store_id"], FAKE_STORE_ID);
        assert_eq!(q["store_passwd"], FAKE_STORE_PASSWORD);
        let val = q["val_id"].clone();
        let (full, order) = match val.split_once('-') {
            Some(("VAL", o)) => (true, o.to_owned()),
            Some(("LESS", o)) => (false, o.to_owned()),
            _ => return axum::Json(json!({ "status": "INVALID_TRANSACTION" })),
        };
        let known = fake
            .orders
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&order)
            .cloned();
        let Some((minor, currency)) = known else {
            return axum::Json(json!({ "status": "INVALID_TRANSACTION" }));
        };
        let amount = if full {
            format!("{}.{:02}0", minor / 100, minor % 100)
        } else {
            "1.00".to_owned()
        };
        axum::Json(json!({
            "status": "VALID", "tran_id": order, "val_id": val,
            "currency_type": currency, "currency_amount": amount,
        }))
    }
    fn bkash_ok(h: &HeaderMap) -> bool {
        h.get("authorization").and_then(|v| v.to_str().ok()) == Some("bk-id-token")
            && h.get("x-app-key").and_then(|v| v.to_str().ok()) == Some("bk-key")
    }
    async fn bkash_grant(h: HeaderMap, axum::Json(b): axum::Json<Value>) -> axum::Json<Value> {
        let user = h.get("username").and_then(|v| v.to_str().ok());
        let pass = h.get("password").and_then(|v| v.to_str().ok());
        if user == Some("bk-user")
            && pass == Some("bk-pass")
            && b["app_key"] == "bk-key"
            && b["app_secret"] == "bk-secret"
        {
            axum::Json(json!({ "id_token": "bk-id-token", "statusCode": "0000" }))
        } else {
            axum::Json(json!({ "statusCode": "2079", "statusMessage": "Invalid app token" }))
        }
    }
    async fn bkash_create(
        St(fake): St<FakePay>,
        h: HeaderMap,
        axum::Json(b): axum::Json<Value>,
    ) -> axum::Json<Value> {
        if !bkash_ok(&h) {
            return axum::Json(json!({ "statusCode": "2079" }));
        }
        assert_eq!(b["mode"], "0011");
        assert_eq!(b["currency"], "BDT");
        let order = b["merchantInvoiceNumber"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(
            b["callbackURL"]
                .as_str()
                .is_some_and(|u| u.ends_with(&format!("/shop/{order}/bkash")))
        );
        let minor =
            payments::money::to_minor(b["amount"].as_str().unwrap_or_default()).unwrap_or_default();
        fake.orders
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(format!("BK{order}"), (minor, order.clone()));
        axum::Json(json!({
            "statusCode": "0000", "paymentID": format!("BK{order}"),
            "bkashURL": format!("https://sandbox.bka.test/pay/BK{order}"),
        }))
    }
    async fn bkash_execute(
        St(fake): St<FakePay>,
        h: HeaderMap,
        axum::Json(b): axum::Json<Value>,
    ) -> axum::Json<Value> {
        if !bkash_ok(&h) {
            return axum::Json(json!({ "statusCode": "2079" }));
        }
        let id = b["paymentID"].as_str().unwrap_or_default().to_owned();
        let known = fake
            .orders
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&id)
            .cloned();
        let Some((minor, order)) = known else {
            return axum::Json(
                json!({ "statusCode": "2056", "statusMessage": "Invalid Payment State" }),
            );
        };
        axum::Json(json!({
            "statusCode": "0000", "transactionStatus": "Completed", "paymentID": id,
            "trxID": format!("TRX{}", &order[..8]), "amount": payments::money::from_minor(minor),
            "currency": "BDT", "merchantInvoiceNumber": order,
        }))
    }
    async fn shopify_products(
        h: HeaderMap,
        P(domain): P<String>,
        Q(q): Q<HashMap<String, String>>,
    ) -> axum::response::Response {
        assert_eq!(domain, "rahim.myshopify.com");
        let token = h
            .get("x-shopify-access-token")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        if !token.starts_with("shpat_") {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let host = h
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        if q.contains_key("page_info") {
            // Page two.
            return axum::Json(json!({ "products": [
                { "id": 2002, "title": "Cap", "body_html": "", "status": "active",
                  "variants": [{ "price": "250.00", "inventory_management": null }] }
            ]}))
            .into_response();
        }
        let page_one = json!({ "products": [
            { "id": 2001, "title": "Eid panjabi", "body_html": "<p>Cotton &amp; silk</p>", "status": "active",
              "variants": [{ "price": "1500.00", "inventory_management": "shopify", "inventory_quantity": 5 }] }
        ]});
        if token == "shpat_good" {
            let next = format!(
                "<http://{host}/shopify/{domain}/admin/api/2026-10/products.json?limit=250&page_info=p2>; rel=\"next\""
            );
            ([(header::LINK, next)], axum::Json(page_one)).into_response()
        } else {
            axum::Json(page_one).into_response()
        }
    }
    async fn woo_products(h: HeaderMap) -> axum::response::Response {
        use base64::Engine as _;
        let good = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode("ck_test:cs_test")
        );
        if h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) != Some(good.as_str()) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        axum::Json(json!([
            { "id": 77, "name": "Saree", "price": "3200", "status": "publish", "manage_stock": true,
              "stock_quantity": 2, "short_description": "<b>Jamdani</b>" }
        ]))
        .into_response()
    }
    fn cj_ok(data: Value) -> axum::response::Response {
        axum::Json(json!({ "code": 200, "result": true, "message": "Success", "data": data }))
            .into_response()
    }
    fn cj_authed(h: &HeaderMap) -> bool {
        h.get("cj-access-token").and_then(|v| v.to_str().ok()) == Some("cj-token-1")
    }
    fn cj_denied() -> axum::response::Response {
        axum::Json(json!({ "code": 1_600_001, "result": false, "message": "Authentication failed", "data": null }))
            .into_response()
    }
    async fn cj_token(axum::Json(body): axum::Json<Value>) -> axum::response::Response {
        if body["apiKey"] != "CJ-good-key-123" {
            return cj_denied();
        }
        cj_ok(json!({ "openId": 1, "accessToken": "cj-token-1",
            "accessTokenExpiryDate": "2099-01-01T00:00:00+08:00", "refreshToken": "r" }))
    }
    async fn cj_list(h: HeaderMap, Q(q): Q<HashMap<String, String>>) -> axum::response::Response {
        if !cj_authed(&h) {
            return cj_denied();
        }
        assert_eq!(q.get("keyWord").map(String::as_str), Some("led strip"));
        let host = h
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        cj_ok(json!({ "totalPages": 1, "content": [{ "productList": [
            { "id": "P1", "nameEn": "LED strip", "sku": "CJLED1", "sellPrice": "3.00",
              "bigImage": format!("http://{host}/cj-pic/a.jpg"), "warehouseInventoryNum": 15 }
        ]}]}))
    }
    async fn cj_product(
        h: HeaderMap,
        Q(q): Q<HashMap<String, String>>,
    ) -> axum::response::Response {
        if !cj_authed(&h) {
            return cj_denied();
        }
        if q.get("pid").map(String::as_str) != Some("P1") {
            return cj_ok(Value::Null);
        }
        let host = h
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let cost = CJ_COST_CENTS.load(std::sync::atomic::Ordering::SeqCst);
        let v2_stock = CJ_V2_STOCK.load(std::sync::atomic::Ordering::SeqCst);
        cj_ok(
            json!({ "pid": "P1", "productNameEn": "LED strip", "description": "<p>5 m &amp; remote</p>",
            "bigImage": format!("http://{host}/cj-pic/a.jpg"),
            "variants": [
                { "vid": "V1", "variantNameEn": "5 m", "variantSellPrice": cost as f64 / 100.0,
                  "inventories": [{ "totalInventory": 15 }] },
                { "vid": "V2", "variantNameEn": "10 m", "variantSellPrice": 4.0,
                  "inventories": [{ "totalInventory": v2_stock }] }
            ]}),
        )
    }
    async fn cj_freight(
        h: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        if !cj_authed(&h) {
            return cj_denied();
        }
        if body["endCountryCode"] != "BD" || body["startCountryCode"] != "CN" {
            return cj_ok(json!([]));
        }
        cj_ok(json!([
            { "logisticName": "CJPacket", "logisticPrice": 4.5, "logisticAging": "10-15" },
            { "logisticName": "YunExpress", "logisticPrice": 2.0, "logisticAging": "12-20" }
        ]))
    }
    async fn cj_create_order(
        h: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        if !cj_authed(&h) {
            return cj_denied();
        }
        CJ_ORDERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(body);
        cj_ok(json!({ "orderId": "CJORD1", "orderStatus": "CREATED", "orderAmount": 11.0 }))
    }
    async fn cj_pay(h: HeaderMap, axum::Json(body): axum::Json<Value>) -> axum::response::Response {
        if !cj_authed(&h) {
            return cj_denied();
        }
        CJ_PAID
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(body["orderId"].as_str().unwrap_or_default().to_owned());
        cj_ok(json!("CJORD1"))
    }
    async fn cj_order(h: HeaderMap, Q(q): Q<HashMap<String, String>>) -> axum::response::Response {
        if !cj_authed(&h) {
            return cj_denied();
        }
        assert_eq!(q.get("orderId").map(String::as_str), Some("CJORD1"));
        cj_ok(
            json!({ "orderId": "CJORD1", "orderStatus": "SHIPPED", "trackNumber": "YT2612345",
            "trackingUrl": "https://t.17track.net/en#nums=YT2612345", "logisticName": "YunExpress" }),
        )
    }
    async fn cj_picture() -> axum::response::Response {
        (
            [(header::CONTENT_TYPE, "image/jpeg")],
            b"\xFF\xD8\xFF\xE0fake jpeg".to_vec(),
        )
            .into_response()
    }
    let app = axum::Router::new()
        .route("/cj/api2.0/v1/authentication/getAccessToken", p(cj_token))
        .route("/cj/api2.0/v1/product/listV2", g(cj_list))
        .route("/cj/api2.0/v1/product/query", g(cj_product))
        .route("/cj/api2.0/v1/logistic/freightCalculate", p(cj_freight))
        .route("/cj-pic/a.jpg", g(cj_picture))
        .route(
            "/cj/api2.0/v1/shopping/order/createOrderV2",
            p(cj_create_order),
        )
        .route("/cj/api2.0/v1/shopping/order/getOrderDetail", g(cj_order))
        .route("/cj/api2.0/v1/shopping/pay/payBalance", p(cj_pay))
        .route(
            "/shopify/{domain}/admin/api/2026-10/products.json",
            g(shopify_products),
        )
        .route("/wp-json/wc/v3/products", g(woo_products))
        .route("/bkash/tokenized/checkout/token/grant", p(bkash_grant))
        .route("/bkash/tokenized/checkout/create", p(bkash_create))
        .route("/bkash/tokenized/checkout/execute", p(bkash_execute))
        .route("/v1/checkout/sessions", p(stripe_create))
        .route("/v1/checkout/sessions/{id}", g(stripe_get))
        .route("/test/stripe-pay/{id}", p(stripe_pay))
        .route("/gwprocess/v4/api.php", p(ssl_init))
        .route("/validator/api/validationserverAPI.php", g(ssl_validate))
        .with_state(FakePay::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

fn provider_form(path: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        // Providers post from their own site: another origin, no session.
        .uri(path)
        .header("origin", "https://sandbox.sslcommerz.com")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.to_owned()))
        .unwrap_or_default()
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn credits_are_bought_through_stripe_and_sslcommerz() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let field = |b: &Value| {
        let f = &b["error"]["details"]["fields"][0];
        format!(
            "{}:{}",
            f["field"].as_str().unwrap_or_default(),
            f["code"].as_str().unwrap_or_default()
        )
    };

    // Staff set up packs and providers. Secrets are never returned.
    let (s, _, providers) = h
        .send(get("/api/v1/admin/billing/payment-providers", &staff))
        .await;
    assert_eq!(s, StatusCode::OK, "{providers}");
    assert_eq!(providers.as_array().map_or(0, Vec::len), 2);
    assert_eq!(providers[0]["sandbox"], true);
    assert_eq!(providers[0]["enabled"], false);
    let stripe = "/api/v1/admin/billing/payment-providers/stripe";
    let ssl = "/api/v1/admin/billing/payment-providers/sslcommerz";
    let (s, _, b) = h
        .send(admin(
            "PUT",
            stripe,
            Some(json!({ "sandbox": true, "enabled": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(field(&b), "secret:required");
    // A real-money key is refused in sandbox mode.
    let (_, _, b) = h
        .send(admin(
            "PUT",
            stripe,
            Some(json!({ "sandbox": true, "enabled": true, "secret": "sk_live_abc" })),
        ))
        .await;
    assert_eq!(field(&b), "secret:invalid");
    let (s, _, saved) = h
        .send(admin(
            "PUT",
            stripe,
            Some(json!({
                "sandbox": true, "enabled": true, "secret": FAKE_STRIPE_KEY,
                "webhook_secret": "whsec_fake"
            })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert_eq!(saved["has_secret"], true);
    assert_eq!(saved["has_webhook_secret"], true);
    assert!(!saved.to_string().contains(FAKE_STRIPE_KEY));
    let (s, _, saved) = h
        .send(admin(
            "PUT",
            ssl,
            Some(json!({
                "sandbox": true, "enabled": true, "account_id": FAKE_STORE_ID,
                "secret": FAKE_STORE_PASSWORD
            })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    let sealed: Vec<u8> =
        sqlx::query_scalar("SELECT secret_sealed FROM payment_providers WHERE kind = 'sslcommerz'")
            .fetch_one(&h.owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    assert!(!String::from_utf8_lossy(&sealed).contains(FAKE_STORE_PASSWORD));

    let (s, _, b) = h
        .send(admin(
            "POST",
            "/api/v1/admin/billing/credit-packs",
            Some(json!({ "credits": "1000", "price": "4.999", "currency": "BDT" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(field(&b), "price:invalid");
    let (s, _, bdt) = h
        .send(admin(
            "POST",
            "/api/v1/admin/billing/credit-packs",
            Some(json!({ "credits": "1000", "price": "499", "currency": "BDT" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{bdt}");
    assert_eq!(bdt["price"], "499.00");
    let (_, _, usd) = h
        .send(admin(
            "POST",
            "/api/v1/admin/billing/credit-packs",
            Some(json!({ "credits": "500", "price": "4.99", "currency": "USD", "sort_order": 1 })),
        ))
        .await;
    let (_, _, hidden) = h
        .send(admin(
            "POST",
            "/api/v1/admin/billing/credit-packs",
            Some(json!({ "credits": "9", "price": "1", "currency": "USD", "active": false })),
        ))
        .await;

    // An owner sees what can be bought; a plain member can't buy.
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (s, _, options) = h
        .send(get(
            &format!("/api/v1/tenants/{tenant}/billing/purchase-options"),
            &alice,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{options}");
    assert_eq!(options["can_buy"], true);
    assert_eq!(options["packs"].as_array().map_or(0, Vec::len), 2);
    assert_eq!(options["providers"][0]["kind"], "stripe");
    let start = balance(&h, &tenant, &alice).await;
    let orders = format!("/api/v1/tenants/{tenant}/payment-orders");
    let buy = |pack: &Value, provider: &str| {
        as_alice(
            "POST",
            &orders,
            Some(json!({ "pack_id": id(pack), "provider": provider })),
        )
    };
    let (_, _, b) = h.send(buy(&hidden, "stripe")).await;
    assert_eq!(field(&b), "pack_id:invalid");

    // Stripe: back from the payment page before paying: still pending.
    let (s, _, started) = h.send(buy(&usd, "stripe")).await;
    assert_eq!(s, StatusCode::CREATED, "{started}");
    assert!(
        started["redirect_url"]
            .as_str()
            .unwrap_or_default()
            .starts_with("https://checkout.stripe.test/")
    );
    let order = id(&started["order"]);
    let (_, _, o) = h.send(get(&format!("{orders}/{order}"), &alice)).await;
    assert_eq!(o["status"], "pending");
    assert_eq!(balance(&h, &tenant, &alice).await, start);
    // Paid: coming back adds the credits once.
    let session = format!("cs_test_{}", order.replace('-', ""));
    payments::http_client()
        .unwrap_or_else(|e| panic!("{e}"))
        .post(format!("{}/test/stripe-pay/{session}", h.pay_base))
        .send()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    for _ in 0..2 {
        let (_, _, o) = h.send(get(&format!("{orders}/{order}"), &alice)).await;
        assert_eq!(o["status"], "paid", "{o}");
        assert_eq!(o["amount"], "4.99");
    }
    let after_stripe = balance(&h, &tenant, &alice).await;
    assert_ne!(after_stripe, start);

    // The Stripe webhook needs a valid signature.
    let event = json!({
        "type": "checkout.session.completed",
        "data": { "object": {
            "id": session, "payment_status": "paid", "amount_total": 499,
            "currency": "usd", "client_reference_id": order
        } }
    })
    .to_string();
    let hook = |sig: &str| {
        Request::builder()
            .method("POST")
            .uri("/api/v1/payments/callbacks/stripe")
            .header(header::CONTENT_TYPE, "application/json")
            .header("stripe-signature", sig)
            .body(Body::from(event.clone()))
            .unwrap_or_default()
    };
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
    .unwrap_or_default();
    let (s, _, _) = h.send(hook("t=1,v1=00")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, _) = h
        .send(hook(&payments::stripe::sign_webhook(
            event.as_bytes(),
            "whsec_fake",
            now,
        )))
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        balance(&h, &tenant, &alice).await,
        after_stripe,
        "paid once only"
    );

    // SSLCommerz: a forged success with no valid payment changes nothing.
    let (s, _, started) = h.send(buy(&bdt, "sslcommerz")).await;
    assert_eq!(s, StatusCode::CREATED, "{started}");
    let order = id(&started["order"]);
    let cb = format!("/api/v1/payments/callbacks/sslcommerz/{order}");
    let (s, headers, _) = h
        .send(provider_form(
            &format!("{cb}/success"),
            "val_id=FORGED&status=VALID",
        ))
        .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(
        headers[header::LOCATION],
        format!("{ORIGIN}/orgs/{tenant}/credits/return?order={order}").as_str()
    );
    let (_, _, o) = h.send(get(&format!("{orders}/{order}"), &alice)).await;
    assert_eq!(o["status"], "pending");
    // Paid less than the order: refused, credits unchanged.
    let (_, _, _) = h
        .send(provider_form(
            &format!("{cb}/success"),
            &format!("val_id=LESS-{order}"),
        ))
        .await;
    let (_, _, o) = h.send(get(&format!("{orders}/{order}"), &alice)).await;
    assert_eq!(o["status"], "failed");
    assert_eq!(o["failure"], "amount_mismatch");
    assert_eq!(balance(&h, &tenant, &alice).await, after_stripe);

    // A new order, paid in full; the IPN and the return both arrive.
    let (_, _, started) = h.send(buy(&bdt, "sslcommerz")).await;
    let order = id(&started["order"]);
    let (s, _, _) = h
        .send(provider_form(
            "/api/v1/payments/callbacks/sslcommerz/ipn",
            &format!("tran_id={order}&val_id=VAL-{order}&status=VALID"),
        ))
        .await;
    assert_eq!(s, StatusCode::OK);
    h.send(provider_form(
        &format!("/api/v1/payments/callbacks/sslcommerz/{order}/success"),
        &format!("val_id=VAL-{order}"),
    ))
    .await;
    let (_, _, o) = h.send(get(&format!("{orders}/{order}"), &alice)).await;
    assert_eq!(o["status"], "paid", "{o}");
    let (_, _, credits) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/credits"), &alice))
        .await;
    let purchases = credits["entries"]
        .as_array()
        .map_or(0, |e| e.iter().filter(|e| e["kind"] == "purchase").count());
    assert_eq!(purchases, 2, "{credits}");

    // Cancelling: the order closes; no credits.
    let (_, _, started) = h.send(buy(&bdt, "sslcommerz")).await;
    let order = id(&started["order"]);
    h.send(provider_form(
        &format!("/api/v1/payments/callbacks/sslcommerz/{order}/cancel"),
        "status=CANCELLED",
    ))
    .await;
    let (_, _, o) = h.send(get(&format!("{orders}/{order}"), &alice)).await;
    assert_eq!(o["status"], "cancelled");

    // Wrong store credentials: the purchase fails cleanly.
    h.send(admin(
        "PUT",
        ssl,
        Some(json!({
            "sandbox": true, "enabled": true, "account_id": FAKE_STORE_ID, "secret": "wrong"
        })),
    ))
    .await;
    let (s, _, b) = h.send(buy(&bdt, "sslcommerz")).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{b}");
    assert_eq!(b["error"]["details"]["reason"], "credentials_rejected");

    // Switching to real money needs the credentials again.
    let (_, _, b) = h
        .send(admin(
            "PUT",
            stripe,
            Some(json!({ "sandbox": false, "enabled": true })),
        ))
        .await;
    assert_eq!(field(&b), "secret:required");

    // Another organization's member sees none of this.
    let (bob, _) = h.signed_in("bob@example.com").await;
    let (s, _, _) = h.send(get(&orders, &bob)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (_, _, mine) = h.send(get(&orders, &alice)).await;
    assert_eq!(mine.as_array().map_or(0, Vec::len), 5);

    // Staff see every order; purchases are in the audit log.
    let (s, _, all) = h
        .send(get("/api/v1/admin/billing/payment-orders", &staff))
        .await;
    assert_eq!(s, StatusCode::OK, "{all}");
    assert_eq!(all["total"], 5);
    assert_eq!(all["items"][0]["tenant_name"], "School");
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM platform_audit_events WHERE action = 'payment_provider.updated'",
    )
    .fetch_one(&h.owner)
    .await
    .unwrap_or(0);
    assert!(audited >= 3);
    h.drop().await;
}

async fn balance(h: &Harness, tenant: &str, session: &str) -> String {
    let (_, _, c) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/credits"), session))
        .await;
    c["balance"].as_str().unwrap_or_default().to_owned()
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn knowledge_is_found_by_meaning() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();

    // A chat model and an embedding model, each the default of its kind.
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    let model = |deployment: &str, name: &str, kind: &str| {
        admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(json!({
                "provider_id": id(&provider), "deployment": deployment, "name": name, "kind": kind,
                "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
                "max_output_tokens": 4000,
            })),
        )
    };
    let (s, _, b) = h.send(model("gpt-5-mini", "GPT-5 mini", "chat")).await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let (s, _, emb) = h
        .send(model("text-embedding-3-small", "Embeddings", "embedding"))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{emb}");
    let (_, _, models) = h.send(get("/api/v1/admin/ai/models", &staff)).await;
    let defaults = models
        .as_array()
        .map_or(0, |m| m.iter().filter(|m| m["is_default"] == true).count());
    assert_eq!(defaults, 2, "{models}");
    // The test call makes vectors instead of a reply.
    let (s, _, test) = h
        .send(admin(
            "POST",
            &format!("/api/v1/admin/ai/models/{}/test", id(&emb)),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{test}");
    assert_eq!(test["ok"], true, "{test}");
    assert_eq!(test["reply"], "2 vectors of 1536 numbers");

    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    for module in ["agents", "knowledge"] {
        h.send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
            None,
        ))
        .await;
    }
    // Agents only offer chat models.
    let (_, _, options) = h
        .send(get(
            &format!("/api/v1/tenants/{tenant}/agent-options"),
            &alice,
        ))
        .await;
    assert_eq!(
        options["models"].as_array().map_or(0, Vec::len),
        1,
        "{options}"
    );

    let docs = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/knowledge");
    for (name, text) in [
        (
            "Policy.md",
            "# Refund policy\n\nRefunds are possible within 30 days of purchase.",
        ),
        ("Hours.md", "We are open from nine to five on weekdays."),
    ] {
        let (s, _, b) = h
            .send(upload_file(
                &format!("{docs}?name={name}"),
                text.as_bytes(),
                &alice,
                &alice_csrf,
            ))
            .await;
        assert_eq!(s, StatusCode::CREATED, "{b}");
        assert_eq!(b["meaning_ready"], false);
    }
    let (_, _, list) = h.send(get(&docs, &alice)).await;
    assert_eq!(list["meaning_search"], true);
    assert_eq!(list["documents"][0]["meaning_ready"], false);

    // The worker gives the passages vectors, charged to the organization.
    let start = balance(&h, &tenant, &alice).await;
    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let http = ai::azure::http_client(Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e}"));
    let done =
        dhabok_api::knowledge_vectors::index_pass(&h.pool, &h.admin_pool, &secrets, &http, 10)
            .await;
    assert_eq!(done, Ok(2));
    let again =
        dhabok_api::knowledge_vectors::index_pass(&h.pool, &h.admin_pool, &secrets, &http, 10)
            .await;
    assert_eq!(again, Ok(0));
    let (_, _, list) = h.send(get(&docs, &alice)).await;
    assert_eq!(list["documents"][0]["meaning_ready"], true, "{list}");
    assert_eq!(list["documents"][1]["meaning_ready"], true, "{list}");
    assert_ne!(balance(&h, &tenant, &alice).await, start);

    // A question with none of the document's words still finds it.
    let (_, _, agent) = h
        .send(as_alice(
            "POST",
            &format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents"),
            Some(json!({ "name": "Helper", "instructions": "Be brief.", "use_knowledge": true })),
        ))
        .await;
    let (s, _, text) = h
        .send_text(as_alice(
            "POST",
            &format!(
                "/api/v1/tenants/{tenant}/workspaces/{ws}/agents/{}/chat",
                id(&agent)
            ),
            Some(json!({ "message": "Can I get my money back?" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{text}");
    let done = text
        .split("event: done\ndata: ")
        .nth(1)
        .and_then(|d| d.lines().next())
        .and_then(|d| serde_json::from_str::<Value>(d).ok())
        .unwrap_or_default();
    assert_eq!(
        done["message"]["sources"][0]["document_name"], "Policy.md",
        "{text}"
    );
    let knowledge_calls: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai_usage WHERE purpose = 'knowledge' AND tenant_id = $1::uuid",
    )
    .bind(&tenant)
    .fetch_one(&h.owner)
    .await
    .unwrap_or(0);
    assert_eq!(knowledge_calls, 3, "one per document, one for the question");
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn workflows_chain_agents_step_by_step() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let base = format!("/api/v1/tenants/{tenant}/workspaces/{ws}");

    // Without the module, workflows aren't there.
    let (s, _, _) = h.send(get(&format!("{base}/workflows"), &alice)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    for module in ["agents", "workflows"] {
        let (s, _, b) = h
            .send(admin(
                "PUT",
                &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
                None,
            ))
            .await;
        assert!(s.is_success(), "{b}");
    }
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    h.send(admin(
        "POST",
        "/api/v1/admin/ai/models",
        Some(json!({
            "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "GPT-5 mini",
            "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })),
    ))
    .await;
    let mut agents = Vec::new();
    for name in ["Writer", "Editor"] {
        let (_, _, a) = h
            .send(as_alice(
                "POST",
                &format!("{base}/agents"),
                Some(json!({ "name": name, "instructions": "Be brief." })),
            ))
            .await;
        agents.push(id(&a));
    }

    // Steps are checked.
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{base}/workflows"),
            Some(json!({ "name": "Flow", "steps": [] })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{base}/workflows"),
            Some(json!({ "name": "Flow", "steps": [{ "agent_id": tenant, "instruction": "x" }] })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(b["error"]["details"]["fields"][0]["code"], "agent_missing");

    // Two steps: a draft from the input, then an edit of the draft.
    let (s, _, flow) = h
        .send(as_alice(
            "POST",
            &format!("{base}/workflows"),
            Some(
                json!({ "name": "Flow", "description": "Draft then edit", "steps": [
                { "agent_id": agents[0], "instruction": "Draft about {{input}}" },
                { "agent_id": agents[1], "instruction": "Edit:" },
            ] }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{flow}");
    assert_eq!(flow["version"], 1);
    assert_eq!(flow["steps"][1]["agent_name"], "Editor");
    let flow_id = id(&flow);

    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let http = ai::azure::http_client(Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e}"));
    let env = dhabok_api::workflow_runner::ToolEnv {
        policy: ai::endpoint::EndpointPolicy::AllowLocalForTests,
        google: ai::google::Endpoints::google(),
        browser: None,
    };
    let pass =
        || dhabok_api::workflow_runner::run_pass(&h.pool, &h.admin_pool, &secrets, &http, &env, 10);

    let (s, _, run) = h
        .send(as_alice(
            "POST",
            &format!("{base}/workflows/{flow_id}/runs"),
            Some(json!({ "input": "tea" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    assert_eq!(run["status"], "queued");
    assert_eq!(run["step_count"], 2);
    let run_id = id(&run);
    // One step per claim: the first pass runs both, one after the other.
    assert_eq!(pass().await, 2);
    let (_, _, detail) = h
        .send(get(&format!("{base}/workflow-runs/{run_id}"), &alice))
        .await;
    assert_eq!(detail["run"]["status"], "succeeded", "{detail}");
    assert_eq!(detail["steps"][0]["input"], "Draft about tea");
    assert_eq!(detail["steps"][0]["output"], "<DRAFT ABOUT TEA>");
    assert_eq!(detail["steps"][1]["input"], "Edit:\n\n<DRAFT ABOUT TEA>");
    assert_eq!(detail["run"]["output"], "<EDIT:\n\n<DRAFT ABOUT TEA>>");
    assert_eq!(detail["can_cancel"], false);
    let usage: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai_usage WHERE purpose = 'workflow' AND tenant_id = $1::uuid",
    )
    .bind(&tenant)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(usage, 2);
    let charged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM credit_entries WHERE tenant_id = $1::uuid AND kind = 'usage'",
    )
    .bind(&tenant)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(charged, 2);

    // A busy provider: the step waits and is tried again, three times in all.
    let (_, _, busy) = h
        .send(as_alice(
            "POST",
            &format!("{base}/workflows/{flow_id}/runs"),
            Some(json!({ "input": "BUSY" })),
        ))
        .await;
    let busy_id = id(&busy);
    for _ in 0..3 {
        assert_eq!(pass().await, 1);
        sqlx::query("UPDATE workflow_runs SET next_attempt_at = now() WHERE id = $1::uuid")
            .bind(&busy_id)
            .execute(&h.owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let (_, _, detail) = h
        .send(get(&format!("{base}/workflow-runs/{busy_id}"), &alice))
        .await;
    assert_eq!(detail["run"]["status"], "failed", "{detail}");
    assert_eq!(detail["run"]["error_code"], "rate_limited");
    assert_eq!(detail["steps"][0]["status"], "failed");

    // Changing the steps adds a version; a stale base version is refused.
    let update = |base_version: i64| {
        json!({ "name": "Flow", "base_version": base_version, "steps": [
            { "agent_id": agents[1], "instruction": "Only edit {{previous}}" },
        ] })
    };
    let (s, _, saved) = h
        .send(as_alice(
            "PUT",
            &format!("{base}/workflows/{flow_id}"),
            Some(update(1)),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert_eq!(saved["version"], 2);
    let (s, _, _) = h
        .send(as_alice(
            "PUT",
            &format!("{base}/workflows/{flow_id}"),
            Some(update(1)),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);

    // Limits: at most one active run here; a queued run can be cancelled.
    let (s, _, _) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/workflows/settings",
            Some(json!({ "max_steps": 10, "max_active_runs_per_org": 1, "max_runs_per_day_per_org": 100 })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK);
    let start = || {
        as_alice(
            "POST",
            &format!("{base}/workflows/{flow_id}/runs"),
            Some(json!({ "input": "x" })),
        )
    };
    let (s, _, queued) = h.send(start()).await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, _, b) = h.send(start()).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(
        b["error"]["details"]["reason"], "too_many_active_runs",
        "{b}"
    );
    let cancel = format!("{base}/workflow-runs/{}/cancel", id(&queued));
    let (s, _, _) = h.send(as_alice("POST", &cancel, None)).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = h.send(as_alice("POST", &cancel, None)).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(pass().await, 0);

    // Another organization's member sees nothing.
    let (bob, _) = h.signed_in("bob@example.com").await;
    let (s, _, _) = h
        .send(get(&format!("{base}/workflow-runs/{run_id}"), &bob))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let (_, _, runs) = h
        .send(get(&format!("{base}/workflows/{flow_id}/runs"), &alice))
        .await;
    assert_eq!(runs.as_array().map_or(0, Vec::len), 3);
    assert_eq!(runs[0]["status"], "cancelled");
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn workflow_schedules_and_templates() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let base = format!("/api/v1/tenants/{tenant}/workspaces/{ws}");
    for module in ["agents", "workflows"] {
        h.send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
            None,
        ))
        .await;
    }
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    h.send(admin(
        "POST",
        "/api/v1/admin/ai/models",
        Some(json!({
            "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "GPT-5 mini",
            "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })),
    ))
    .await;

    // Templates: an agent template, an agent made from it, and a workflow
    // template whose step suggests that agent.
    let (s, _, agent_tpl) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/agent-templates",
            Some(json!({ "name": { "en": "Writer" }, "instructions": "Write well.", "published": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{agent_tpl}");
    let (_, _, writer) = h
        .send(as_alice(
            "POST",
            &format!("{base}/agents"),
            Some(json!({ "name": "Writer", "instructions": "Write well.", "template_id": id(&agent_tpl) })),
        ))
        .await;
    let (s, _, _) = h
        .send(admin(
            "POST",
            "/api/v1/admin/workflows/templates",
            Some(json!({ "name": { "en": "Newsletter" }, "steps": [] })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let template_body = |published: bool| {
        json!({
            "name": { "en": "Newsletter", "bn-BD": "নিউজলেটার" },
            "description": { "en": "Draft a newsletter." },
            "steps": [{ "instruction": "Draft a newsletter about {{input}}", "agent_template_id": id(&agent_tpl) }],
            "published": published,
        })
    };
    let (s, _, wf_tpl) = h
        .send(admin(
            "POST",
            "/api/v1/admin/workflows/templates",
            Some(template_body(false)),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{wf_tpl}");
    let (_, _, offered) = h
        .send(get(&format!("{base}/workflow-templates"), &alice))
        .await;
    assert_eq!(offered, json!([]));
    let (s, _, _) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/workflows/templates/{}", id(&wf_tpl)),
            Some(template_body(true)),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, offered) = h
        .send(get(&format!("{base}/workflow-templates"), &alice))
        .await;
    assert_eq!(offered[0]["name"]["bn-BD"], "নিউজলেটার");
    assert_eq!(offered[0]["steps"][0]["suggested_agent_id"], id(&writer));
    let (s, _, flow) = h
        .send(as_alice(
            "POST",
            &format!("{base}/workflows"),
            Some(
                json!({ "name": "Newsletter", "template_id": id(&wf_tpl), "steps": [
                { "agent_id": id(&writer), "instruction": "Draft a newsletter about {{input}}" },
            ] }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{flow}");
    let flow_id = id(&flow);

    // Next times, in the schedule's own time zone (6 December 2026 is a Sunday).
    let next = |f: &'static str,
                minute: i32,
                hour: i32,
                weekday: i32,
                tz: &'static str,
                after: &'static str| {
        let pool = h.owner.clone();
        async move {
            let at: String = sqlx::query_scalar(
                "SELECT to_char(workflow_schedule_next($1, $2, $3, $4, $5, $6::timestamptz) AT TIME ZONE 'UTC',
                                'YYYY-MM-DD HH24:MI')",
            )
            .bind(f)
            .bind(minute)
            .bind(hour)
            .bind(weekday)
            .bind(tz)
            .bind(after)
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
            at
        }
    };
    assert_eq!(
        next("hourly", 15, 0, 1, "UTC", "2026-12-06 10:20Z").await,
        "2026-12-06 11:15"
    );
    assert_eq!(
        next("daily", 30, 9, 1, "Asia/Dhaka", "2026-12-06 04:00Z").await,
        "2026-12-07 03:30"
    );
    assert_eq!(
        next("daily", 30, 9, 1, "Asia/Dhaka", "2026-12-06 03:00Z").await,
        "2026-12-06 03:30"
    );
    assert_eq!(
        next("weekly", 0, 9, 1, "UTC", "2026-12-06 10:00Z").await,
        "2026-12-07 09:00"
    );
    assert_eq!(
        next("weekly", 0, 9, 7, "UTC", "2026-12-06 10:00Z").await,
        "2026-12-13 09:00"
    );

    // Schedules are checked; a good one runs as the person who saved it.
    let schedules = format!("{base}/workflows/{flow_id}/schedules");
    let schedule = |tz: &str, enabled: bool| json!({ "input": "tea", "frequency": "daily", "minute": 30, "hour": 9, "timezone": tz, "enabled": enabled });
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &schedules,
            Some(schedule("Mars/Olympus", true)),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(b["error"]["details"]["fields"][0]["field"], "timezone");
    let (s, _, sched) = h
        .send(as_alice(
            "POST",
            &schedules,
            Some(schedule("Asia/Dhaka", true)),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{sched}");
    assert!(
        sched["next_run_at"]
            .as_str()
            .unwrap_or_default()
            .contains("T03:30:00"),
        "{sched}"
    );
    assert!(sched["run_as_name"].is_string());
    let sched_id = id(&sched);

    // When it is due, the worker starts one run and moves it on.
    let due = || async {
        sqlx::query("UPDATE workflow_schedules SET next_run_at = now() - interval '1 hour' WHERE id = $1::uuid")
            .bind(&sched_id)
            .execute(&h.owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    };
    due().await;
    assert_eq!(
        dhabok_api::workflow_runner::schedule_pass(&h.pool, 20).await,
        1
    );
    assert_eq!(
        dhabok_api::workflow_runner::schedule_pass(&h.pool, 20).await,
        0
    );
    let (_, _, runs) = h
        .send(get(&format!("{base}/workflows/{flow_id}/runs"), &alice))
        .await;
    assert_eq!(runs.as_array().map_or(0, Vec::len), 1);
    assert_eq!(runs[0]["schedule_id"], sched_id);
    assert_eq!(runs[0]["input"], "tea");
    let (_, _, list) = h.send(get(&schedules, &alice)).await;
    assert_eq!(list["schedules"][0]["last_run_id"], runs[0]["id"]);
    assert_eq!(list["schedules"][0]["last_run_status"], "queued");
    assert!(list["schedules"][0]["last_error"].is_null());

    // A time that can't start a run keeps the reason.
    h.send(admin(
        "PUT",
        "/api/v1/admin/workflows/settings",
        Some(json!({ "max_steps": 10, "max_active_runs_per_org": 1, "max_runs_per_day_per_org": 100, "max_schedules_per_org": 1 })),
    ))
    .await;
    due().await;
    assert_eq!(
        dhabok_api::workflow_runner::schedule_pass(&h.pool, 20).await,
        1
    );
    let (_, _, list) = h.send(get(&schedules, &alice)).await;
    assert_eq!(list["schedules"][0]["last_error"], "too_many_active_runs");
    assert_eq!(list["max_schedules_per_org"], 1);
    let (s, _, b) = h
        .send(as_alice("POST", &schedules, Some(schedule("UTC", true))))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(b["error"]["details"]["reason"], "schedule_limit");

    // Switched off: no next time, and nothing runs.
    let one = format!("{base}/workflow-schedules/{sched_id}");
    let (s, _, off) = h
        .send(as_alice("PUT", &one, Some(schedule("Asia/Dhaka", false))))
        .await;
    assert_eq!(s, StatusCode::OK, "{off}");
    assert!(off["next_run_at"].is_null());
    due().await;
    assert_eq!(
        dhabok_api::workflow_runner::schedule_pass(&h.pool, 20).await,
        0
    );

    // Outsiders see nothing; removing keeps the runs.
    let (bob, _) = h.signed_in("bob@example.com").await;
    let (s, _, _) = h.send(get(&schedules, &bob)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, _) = h.send(as_alice("DELETE", &one, None)).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, list) = h.send(get(&schedules, &alice)).await;
    assert_eq!(list["schedules"], json!([]));
    let (_, _, runs) = h
        .send(get(&format!("{base}/workflows/{flow_id}/runs"), &alice))
        .await;
    assert_eq!(runs.as_array().map_or(0, Vec::len), 1);
}

/// A web tool on this machine: `GET /weather/{city}` answers when the
/// `X-Api-Key` header is right.
async fn fake_tool_site() -> String {
    async fn weather(
        headers: HeaderMap,
        axum::extract::Path(city): axum::extract::Path<String>,
    ) -> axum::response::Response {
        use axum::response::IntoResponse as _;
        if headers.get("x-api-key").and_then(|v| v.to_str().ok()) != Some("tool-secret-1") {
            return (StatusCode::UNAUTHORIZED, "no key").into_response();
        }
        axum::Json(json!({ "city": city, "temp_c": 31 })).into_response()
    }
    let app = axum::Router::new().route("/weather/{city}", axum::routing::get(weather));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn agents_call_web_tools() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let site = fake_tool_site().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    h.send(admin(
        "POST",
        "/api/v1/admin/ai/models",
        Some(json!({
            "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "GPT-5 mini",
            "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })),
    ))
    .await;

    // Staff set up a tool: the address and parameters are checked.
    let tool = |url: &str| {
        json!({
            "key": "weather", "name": { "en": "Weather" }, "summary": { "en": "Today's weather" },
            "description": "The weather in a city now.", "method": "GET",
            "url_template": url,
            "parameters": [{ "name": "city", "type": "string", "description": "City name", "required": true }],
            "secret_header": "X-Api-Key", "secret_value": "tool-secret-1", "enabled": true,
        })
    };
    let (s, _, b) = h
        .send(admin(
            "POST",
            "/api/v1/admin/tools",
            Some(tool("http://example.com/{city}")),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert_eq!(b["error"]["details"]["fields"][0]["field"], "url_template");
    let (s, _, b) = h
        .send(admin(
            "POST",
            "/api/v1/admin/tools",
            Some(tool(&format!("{site}/weather/{{town}}"))),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, created) = h
        .send(admin(
            "POST",
            "/api/v1/admin/tools",
            Some(tool(&format!("{site}/weather/{{city}}"))),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{created}");
    assert_eq!(created["has_secret"], true);
    assert!(!created.to_string().contains("tool-secret-1"));
    let tool_id = id(&created);
    let (s, _, _) = h
        .send(admin(
            "POST",
            "/api/v1/admin/tools",
            Some(tool(&format!("{site}/weather/{{city}}"))),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    // Changing it without a secret keeps the saved one.
    let mut changed = tool(&format!("{site}/weather/{{city}}"));
    changed["secret_value"] = json!("");
    changed["description"] = json!("The weather in a city right now.");
    let (s, _, saved) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tools/{tool_id}"),
            Some(changed),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert_eq!(saved["has_secret"], true);
    // Customers can't read secrets, even from the database.
    assert!(
        sqlx::query("SELECT secret_sealed FROM tools")
            .fetch_all(&h.pool)
            .await
            .is_err()
    );

    // Without the tools module, agents aren't offered tools.
    h.send(admin(
        "PUT",
        &format!("/api/v1/admin/tenants/{tenant}/modules/agents"),
        None,
    ))
    .await;
    let (_, _, options) = h
        .send(get(
            &format!("/api/v1/tenants/{tenant}/agent-options"),
            &alice,
        ))
        .await;
    assert_eq!(options["tools"], json!([]));
    h.send(admin(
        "PUT",
        &format!("/api/v1/admin/tenants/{tenant}/modules/tools"),
        None,
    ))
    .await;
    let (_, _, options) = h
        .send(get(
            &format!("/api/v1/tenants/{tenant}/agent-options"),
            &alice,
        ))
        .await;
    assert_eq!(options["tools"][0]["id"], tool_id.as_str(), "{options}");

    let agents = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents");
    let (s, _, _) = h
        .send(as_alice(
            "POST",
            &agents,
            Some(json!({ "name": "Bad", "instructions": "x", "tool_ids": [tenant] })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _, agent) = h
        .send(as_alice(
            "POST",
            &agents,
            Some(json!({ "name": "Helper", "instructions": "Be brief.", "tool_ids": [tool_id] })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{agent}");
    assert_eq!(agent["tool_ids"][0], tool_id.as_str());
    let chat = |message: &str| {
        as_alice(
            "POST",
            &format!("{agents}/{}/chat", id(&agent)),
            Some(json!({ "message": message })),
        )
    };
    let done = |text: &str| {
        text.split("event: done\ndata: ")
            .nth(1)
            .and_then(|d| d.lines().next())
            .and_then(|d| serde_json::from_str::<Value>(d).ok())
            .unwrap_or_default()
    };

    // The site isn't on the allowed list yet: the call fails, the model is
    // told, and the call is kept.
    let (s, _, text) = h.send_text(chat("WEATHER in Dhaka?")).await;
    assert_eq!(s, StatusCode::OK, "{text}");
    let reply = done(&text);
    assert!(
        reply["message"]["content"]
            .as_str()
            .unwrap_or_default()
            .contains("not on the allowed list"),
        "{text}"
    );
    assert_eq!(reply["message"]["tools_used"][0]["key"], "weather");
    assert_eq!(reply["message"]["tools_used"][0]["status"], "error");

    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/tools/settings",
            Some(json!({ "allowed_domains": ["https://x"], "max_calls_per_answer": 5, "timeout_seconds": 10, "max_response_kb": 64 })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/tools/settings",
            Some(json!({ "allowed_domains": ["127.0.0.1"], "max_calls_per_answer": 5, "timeout_seconds": 10, "max_response_kb": 64 })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");

    // Allowed: the tool is called with its secret, and the reply uses it.
    let (_, _, text) = h.send_text(chat("WEATHER in Dhaka?")).await;
    let reply = done(&text);
    let content = reply["message"]["content"].as_str().unwrap_or_default();
    assert!(content.contains("\"temp_c\":31"), "{text}");
    assert!(content.contains("Dhaka"), "{text}");
    assert_eq!(reply["message"]["tools_used"][0]["status"], "ok");
    assert!(text.contains("event: delta"), "{text}");
    // A message that needs no tool is answered directly.
    let (_, _, text) = h.send_text(chat("hello")).await;
    assert_eq!(done(&text)["message"]["tools_used"], json!([]), "{text}");

    let calls: Vec<(String, Option<String>, Option<i32>, Value)> = sqlx::query_as(
        "SELECT status, error_code, http_status, arguments FROM tool_calls
          WHERE tenant_id = $1::uuid ORDER BY created_at",
    )
    .bind(&tenant)
    .fetch_all(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].1.as_deref(), Some("domain_not_allowed"));
    assert_eq!(calls[1].0, "ok");
    assert_eq!(calls[1].2, Some(200));
    assert_eq!(calls[1].3, json!({ "city": "Dhaka" }));
    // Both rounds of each answer were charged as one reply.
    let usage: Vec<(i32, i32)> = sqlx::query_as(
        "SELECT input_tokens, output_tokens FROM ai_usage WHERE tenant_id = $1::uuid ORDER BY created_at",
    )
    .bind(&tenant)
    .fetch_all(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(usage[1], (100, 20));
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM platform_audit_events WHERE action LIKE 'tool.%' OR action = 'settings.tools.updated'",
    )
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(audited, 3);
}

/// A stand-in MCP server (Streamable HTTP) at `/mcp`: key
/// `Bearer mcp-key-1`; tools `get_weather` and `listRepos`; `tools/call`
/// answers as an event stream, everything else as JSON.
async fn fake_mcp() -> String {
    async fn mcp(
        headers: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        use axum::response::IntoResponse as _;
        if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer mcp-key-1") {
            return (StatusCode::UNAUTHORIZED, "no key").into_response();
        }
        let id = body["id"].clone();
        let method = body["method"].as_str().unwrap_or_default();
        if id.is_null() {
            // A notification.
            return StatusCode::ACCEPTED.into_response();
        }
        if method != "initialize"
            && headers.get("mcp-session-id").and_then(|v| v.to_str().ok()) != Some("sess-1")
        {
            return (StatusCode::BAD_REQUEST, "no session").into_response();
        }
        let ok = |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
        match method {
            "initialize" => (
                [("mcp-session-id", "sess-1")],
                axum::Json(ok(json!({ "protocolVersion": "2025-06-18", "capabilities": { "tools": {} },
                                      "serverInfo": { "name": "fake", "version": "1" } }))),
            )
                .into_response(),
            "tools/list" => axum::Json(ok(json!({ "tools": [
                { "name": "get_weather", "description": "The weather in a city now.",
                  "inputSchema": { "type": "object", "properties": { "city": { "type": "string" } }, "required": ["city"] } },
                { "name": "listRepos", "description": "Repositories.", "inputSchema": { "type": "object" } }
            ] })))
            .into_response(),
            "tools/call" => {
                let city = body["params"]["arguments"]["city"].as_str().unwrap_or("?");
                let msg = ok(json!({ "content": [{ "type": "text", "text": format!("Sunny in {city}, 30C") }] }));
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    format!("event: message\ndata: {msg}\n\n"),
                )
                    .into_response()
            }
            _ => axum::Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "no" } }))
                .into_response(),
        }
    }
    let app = axum::Router::new().route("/mcp", axum::routing::post(mcp));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}/mcp", addr.port())
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn agents_call_mcp_tools() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let server = fake_mcp().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (_, _, org) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Shop" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    h.send(admin(
        "POST",
        "/api/v1/admin/ai/models",
        Some(json!({
            "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "GPT-5 mini",
            "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })),
    ))
    .await;

    // The server must be on the allowed domains, and its key right.
    let server_body = |key: &str| json!({ "url": server, "secret_header": "Authorization", "secret_value": key, "prefix": "weather" });
    let (s, _, b) = h
        .send(admin(
            "POST",
            "/api/v1/admin/tools/mcp/discover",
            Some(server_body("Bearer mcp-key-1")),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(b.to_string().contains("domain_not_allowed"), "{b}");
    h.send(admin(
        "PUT",
        "/api/v1/admin/tools/settings",
        Some(json!({ "allowed_domains": ["127.0.0.1"], "max_calls_per_answer": 5, "timeout_seconds": 10, "max_response_kb": 64 })),
    ))
    .await;
    let (s, _, b) = h
        .send(admin(
            "POST",
            "/api/v1/admin/tools/mcp/discover",
            Some(server_body("Bearer wrong")),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(b.to_string().contains("credentials_rejected"), "{b}");
    let (s, _, found) = h
        .send(admin(
            "POST",
            "/api/v1/admin/tools/mcp/discover",
            Some(server_body("Bearer mcp-key-1")),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{found}");
    assert_eq!(
        (
            found[0]["key"].clone(),
            found[1]["key"].clone(),
            found[0]["added"].clone()
        ),
        (
            json!("weather_get_weather"),
            json!("weather_listrepos"),
            json!(false)
        ),
        "{found}"
    );

    // Staff add one tool: it starts switched off, with the server's schema.
    let mut import = server_body("Bearer mcp-key-1");
    import["tools"] = json!(["get_weather", "nope"]);
    let (s, _, done_import) = h
        .send(admin(
            "POST",
            "/api/v1/admin/tools/mcp/import",
            Some(import.clone()),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{done_import}");
    assert_eq!(done_import["skipped"], json!(["nope"]));
    let tool_id = done_import["added"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let (s, _, again) = h
        .send(admin(
            "POST",
            "/api/v1/admin/tools/mcp/import",
            Some(import),
        ))
        .await;
    assert_eq!(
        (s, again["skipped"].clone()),
        (StatusCode::CREATED, json!(["get_weather", "nope"]))
    );
    let (_, _, tools) = h.send(get("/api/v1/admin/tools", &staff)).await;
    let tool = tools
        .as_array()
        .and_then(|t| t.iter().find(|t| t["id"] == tool_id.as_str()))
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        (
            tool["kind"].clone(),
            tool["mcp_tool"].clone(),
            tool["enabled"].clone(),
            tool["has_secret"].clone()
        ),
        (
            json!("mcp"),
            json!("get_weather"),
            json!(false),
            json!(true)
        ),
        "{tool}"
    );
    let mut on = tool.clone();
    on["enabled"] = json!(true);
    let (s, _, b) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tools/{tool_id}"),
            Some(on),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");

    // An agent with the tool calls it on the server.
    for m in ["agents", "tools"] {
        h.send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/{m}"),
            None,
        ))
        .await;
    }
    let agents = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents");
    let (s, _, agent) = h
        .send(authed(
            "POST",
            &agents,
            Some(json!({ "name": "Helper", "instructions": "Be brief.", "tool_ids": [tool_id] })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{agent}");
    let (s, _, text) = h
        .send_text(authed(
            "POST",
            &format!("{agents}/{}/chat", id(&agent)),
            Some(json!({ "message": "WEATHER in Dhaka?" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{text}");
    assert!(text.contains("Sunny in Dhaka, 30C"), "{text}");
    assert!(text.contains("\"status\":\"ok\""), "{text}");
    let calls: Vec<(String, String, Value)> = sqlx::query_as(
        "SELECT status, tool_key, arguments FROM tool_calls WHERE tenant_id = $1::uuid",
    )
    .bind(&tenant)
    .fetch_all(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        calls,
        vec![(
            "ok".to_owned(),
            "weather_get_weather".to_owned(),
            json!({ "city": "Dhaka" })
        )]
    );
}

/// A stand-in for Anthropic's Messages API at `/v1/messages`, key
/// `sk-ant-test-1`. With tools and "WEATHER", it asks for the first tool
/// (after a thinking block); a tool result is answered with "Claude said:
/// …" only when that thinking block came back unchanged. Plain messages
/// are echoed in capitals, streamed when asked.
async fn fake_anthropic() -> String {
    async fn messages(
        headers: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        use axum::response::IntoResponse as _;
        if headers.get("x-api-key").and_then(|v| v.to_str().ok()) != Some("sk-ant-test-1") {
            return (
                StatusCode::UNAUTHORIZED,
                axum::Json(json!({ "type": "error", "error": { "type": "authentication_error", "message": "no" } })),
            )
                .into_response();
        }
        assert_eq!(
            headers
                .get("anthropic-version")
                .and_then(|v| v.to_str().ok()),
            Some("2023-06-01")
        );
        assert!(body["max_tokens"].as_u64().is_some_and(|n| n > 0), "{body}");
        let msgs = body["messages"].as_array().cloned().unwrap_or_default();
        let last = msgs.last().cloned().unwrap_or_default();
        let usage = json!({ "input_tokens": 40, "output_tokens": 8 });
        let reply = |content: Value, stop: &str| {
            axum::Json(json!({ "type": "message", "role": "assistant", "content": content, "stop_reason": stop, "usage": usage }))
                .into_response()
        };
        if last["content"][0]["type"] == "tool_result" {
            let before = &msgs[msgs.len() - 2];
            if before["content"][0]
                != json!({ "type": "thinking", "thinking": "", "signature": "sig-1" })
            {
                return (
                    StatusCode::BAD_REQUEST,
                    axum::Json(
                        json!({ "type": "error", "error": { "type": "invalid_request_error" } }),
                    ),
                )
                    .into_response();
            }
            let text = format!(
                "Claude said: {}",
                last["content"][0]["content"].as_str().unwrap_or_default()
            );
            return reply(json!([{ "type": "text", "text": text }]), "end_turn");
        }
        let said = last["content"]
            .as_array()
            .and_then(|c| c.iter().find(|b| b["type"] == "text"))
            .and_then(|b| b["text"].as_str())
            .unwrap_or_default()
            .to_owned();
        if let Some(tool) = body["tools"][0]["name"].as_str()
            && said.contains("WEATHER")
        {
            assert!(body["system"].is_string(), "{body}");
            return reply(
                json!([
                    { "type": "thinking", "thinking": "", "signature": "sig-1" },
                    { "type": "tool_use", "id": "toolu_1", "name": tool, "input": { "city": "Dhaka" } }
                ]),
                "tool_use",
            );
        }
        let text = format!("<{}>", said.to_uppercase());
        if body["stream"] == true {
            let ev = |v: Value| {
                format!(
                    "event: {}\ndata: {v}\n\n",
                    v["type"].as_str().unwrap_or_default()
                )
            };
            let half = text.len() / 2;
            let events = [
                ev(
                    json!({ "type": "message_start", "message": { "usage": { "input_tokens": 40, "output_tokens": 1 } } }),
                ),
                ev(
                    json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
                ),
                ev(
                    json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": &text[..half] } }),
                ),
                ev(
                    json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": &text[half..] } }),
                ),
                ev(
                    json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 8 } }),
                ),
                ev(json!({ "type": "message_stop" })),
            ];
            return (
                [(header::CONTENT_TYPE, "text/event-stream")],
                events.concat(),
            )
                .into_response();
        }
        reply(json!([{ "type": "text", "text": text }]), "end_turn")
    }
    let app = axum::Router::new().route("/v1/messages", axum::routing::post(messages));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn agents_answer_with_claude() {
    let h = Harness::new().await;
    let endpoint = fake_anthropic().await;
    let server = fake_mcp().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();

    // Only Anthropic's own address (or a test stand-in), and chat models only.
    let (s, _, b) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "anthropic", "name": "Claude", "endpoint": "https://evil.example", "api_key": "sk-ant-test-1" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "anthropic", "name": "Claude", "endpoint": endpoint, "api_key": "sk-ant-test-1" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{provider}");
    let model = |kind: &str| {
        json!({
            "provider_id": id(&provider), "deployment": "claude-opus-5-5", "name": "Claude Opus 5.5", "kind": kind,
            "enabled": true, "is_default": true, "input_price": "4", "output_price": "20",
            "max_output_tokens": 16000,
        })
    };
    let (s, _, b) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(model("embedding")),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, m) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(model("chat")),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{m}");
    let (s, _, tested) = h
        .send(admin(
            "POST",
            &format!("/api/v1/admin/ai/models/{}/test", id(&m)),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{tested}");
    assert!(tested.to_string().contains('<'), "{tested}");

    // An MCP tool for the agent.
    h.send(admin(
        "PUT",
        "/api/v1/admin/tools/settings",
        Some(json!({ "allowed_domains": ["127.0.0.1"], "max_calls_per_answer": 5, "timeout_seconds": 10, "max_response_kb": 64 })),
    ))
    .await;
    let (_, _, done_import) = h
        .send(admin(
            "POST",
            "/api/v1/admin/tools/mcp/import",
            Some(json!({ "url": server, "secret_header": "Authorization", "secret_value": "Bearer mcp-key-1",
                         "prefix": "weather", "tools": ["get_weather"] })),
        ))
        .await;
    let tool_id = done_import["added"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let (_, _, tools) = h.send(get("/api/v1/admin/tools", &staff)).await;
    let mut on = tools
        .as_array()
        .and_then(|t| t.iter().find(|t| t["id"] == tool_id.as_str()))
        .cloned()
        .unwrap_or_default();
    on["enabled"] = json!(true);
    h.send(admin(
        "PUT",
        &format!("/api/v1/admin/tools/{tool_id}"),
        Some(on),
    ))
    .await;

    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Shop" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    for m in ["agents", "tools"] {
        h.send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/{m}"),
            None,
        ))
        .await;
    }
    let agents = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents");
    let (_, _, plain) = h
        .send(as_alice(
            "POST",
            &agents,
            Some(json!({ "name": "Plain", "instructions": "Be brief." })),
        ))
        .await;
    let (_, _, helper) = h
        .send(as_alice(
            "POST",
            &agents,
            Some(json!({ "name": "Helper", "instructions": "Be brief.", "tool_ids": [tool_id] })),
        ))
        .await;
    let chat = |agent: &Value, message: &str| {
        as_alice(
            "POST",
            &format!("{agents}/{}/chat", id(agent)),
            Some(json!({ "message": message })),
        )
    };

    // Streamed reply, in pieces.
    let (s, _, text) = h.send_text(chat(&plain, "hello")).await;
    assert_eq!(s, StatusCode::OK, "{text}");
    assert!(text.contains("event: delta"), "{text}");
    assert!(text.contains("<HELLO>"), "{text}");
    // Tool round: the thinking block goes back as written.
    let (s, _, text) = h.send_text(chat(&helper, "WEATHER in Dhaka?")).await;
    assert_eq!(s, StatusCode::OK, "{text}");
    assert!(text.contains("Claude said:"), "{text}");
    assert!(text.contains("Sunny in Dhaka, 30C"), "{text}");
    let usage: Vec<(i32, i32)> = sqlx::query_as(
        "SELECT input_tokens, output_tokens FROM ai_usage WHERE tenant_id = $1::uuid ORDER BY created_at",
    )
    .bind(&tenant)
    .fetch_all(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(usage, vec![(40, 8), (80, 16)]);
}

fn google_endpoints(base: &str) -> ai::google::Endpoints {
    ai::google::Endpoints {
        auth: format!("{base}/auth"),
        token: format!("{base}/token"),
        revoke: format!("{base}/revoke"),
        api: base.to_owned(),
    }
}

/// A stand-in for Google: the token endpoint (client `cid.apps` /
/// `gsecret`; code `good-code`; refresh token `ref-1`, anything else is
/// refused), Calendar events and Drive files, for access tokens `acc-*`.
async fn fake_google() -> String {
    use axum::response::IntoResponse as _;
    use axum::routing::{get as axum_get, post as axum_post};
    use base64::Engine as _;
    async fn token(
        axum::extract::Form(form): axum::extract::Form<HashMap<String, String>>,
    ) -> axum::response::Response {
        if form.get("client_id").map(String::as_str) != Some("cid.apps")
            || form.get("client_secret").map(String::as_str) != Some("gsecret")
        {
            return (
                StatusCode::UNAUTHORIZED,
                axum::Json(json!({ "error": "invalid_client" })),
            )
                .into_response();
        }
        let grant = form.get("grant_type").map(String::as_str);
        if grant == Some("authorization_code")
            && form.get("code").map(String::as_str) == Some("good-code")
            && form.get("code_verifier").is_some_and(|v| v.len() == 43)
            && form
                .get("redirect_uri")
                .is_some_and(|r| r.ends_with("/api/v1/connections/google/callback"))
        {
            let claims = json!({ "email": "alice.g@example.com", "email_verified": true });
            let id_token = format!(
                "h.{}.s",
                base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string())
            );
            return axum::Json(json!({
                "access_token": "acc-1", "expires_in": 3600, "refresh_token": "ref-1",
                "id_token": id_token, "scope": "openid email calendar.readonly drive.readonly",
            }))
            .into_response();
        }
        // Signing in: the code is `si.` and the ID token's claims, so a test
        // decides who Google says signed in (and with which nonce).
        if grant == Some("authorization_code")
            && form.get("code_verifier").is_some_and(|v| v.len() == 43)
            && form
                .get("redirect_uri")
                .is_some_and(|r| r.ends_with("/api/v1/auth/google/callback"))
            && let Some(claims) = form.get("code").and_then(|c| c.strip_prefix("si."))
        {
            return axum::Json(json!({
                "access_token": "acc-si", "expires_in": 3600,
                "id_token": format!("h.{claims}.s"), "scope": "openid email profile",
            }))
            .into_response();
        }
        if grant == Some("refresh_token")
            && form.get("refresh_token").map(String::as_str) == Some("ref-1")
        {
            return axum::Json(json!({ "access_token": "acc-2", "expires_in": 3600 }))
                .into_response();
        }
        (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({ "error": "invalid_grant" })),
        )
            .into_response()
    }
    fn authorized(headers: &HeaderMap) -> bool {
        headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("Bearer acc-"))
    }
    async fn events(headers: HeaderMap) -> axum::response::Response {
        if !authorized(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        axum::Json(json!({ "items": [{ "summary": "Board meeting", "start": { "dateTime": "2027-01-15T10:00:00Z" } }] }))
            .into_response()
    }
    async fn files(headers: HeaderMap) -> axum::response::Response {
        if !authorized(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        axum::Json(json!({ "files": [{ "id": "doc1", "name": "Plan", "mimeType": "application/vnd.google-apps.document" }] }))
            .into_response()
    }
    let app = axum::Router::new()
        .route("/token", axum_post(token))
        .route("/revoke", axum_post(|| async { StatusCode::OK }))
        .route("/calendar/v3/calendars/primary/events", axum_get(events))
        .route("/drive/v3/files", axum_get(files));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn organizations_connect_google_for_their_agents() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let connections = format!("/api/v1/tenants/{tenant}/connections");

    // Without the tools module there are no connections.
    let (s, _, _) = h.send(get(&connections, &alice)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    for module in ["agents", "tools"] {
        h.send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
            None,
        ))
        .await;
    }
    let (s, _, page) = h.send(get(&connections, &alice)).await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert_eq!(page["can_manage"], true);
    assert_eq!(page["google_available"], false);
    assert_eq!(page["google"], Value::Null);
    let start = || as_alice("POST", &format!("{connections}/google"), None);
    let (s, _, b) = h.send(start()).await;
    assert_eq!(s, StatusCode::CONFLICT, "{b}");

    // Staff set Google up: the secret is needed first, and never shown.
    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/connectors/google",
            Some(json!({ "client_id": "cid.apps", "enabled": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/connectors/google",
            Some(json!({ "client_id": "cid.apps", "client_secret": "gsecret", "enabled": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["has_secret"], true);
    assert!(
        b["redirect_uri"]
            .as_str()
            .unwrap_or_default()
            .ends_with("/api/v1/connections/google/callback")
    );
    assert!(!b.to_string().contains("gsecret"));

    // Connecting: Google's consent page, then back to the callback.
    let (s, _, started) = h.send(start()).await;
    assert_eq!(s, StatusCode::OK, "{started}");
    let url = url::Url::parse(started["url"].as_str().unwrap_or_default())
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        url.as_str()
            .starts_with(&format!("{}/auth?", h.google_base))
    );
    let param = |k: &str| {
        url.query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    assert_eq!(param("client_id"), "cid.apps");
    assert_eq!(param("code_challenge_method"), "S256");
    let state = param("state");
    let callback = |session: &str, code: &str, state: &str| {
        get(
            &format!("/api/v1/connections/google/callback?code={code}&state={state}"),
            session,
        )
    };
    let location = |headers: &HeaderMap| {
        headers
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    // A changed state, someone else, or a bad code: nothing is saved.
    let (s, headers, _) = h.send(callback(&alice, "good-code", "bogus")).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(location(&headers).ends_with("/orgs"));
    let (_, headers, _) = h.send(callback(&staff, "good-code", &state)).await;
    assert!(location(&headers).ends_with("connections?google=failed"));
    let (_, headers, _) = h.send(callback(&alice, "bad-code", &state)).await;
    assert!(location(&headers).ends_with("connections?google=failed"));
    let (_, headers, _) = h
        .send(get(
            &format!("/api/v1/connections/google/callback?error=access_denied&state={state}"),
            &alice,
        ))
        .await;
    assert!(location(&headers).ends_with("connections?google=denied"));
    let (_, headers, _) = h.send(callback(&alice, "good-code", &state)).await;
    assert!(location(&headers).ends_with(&format!("/orgs/{tenant}/connections?google=connected")));
    let (_, _, page) = h.send(get(&connections, &alice)).await;
    assert_eq!(
        page["google"]["google_email"], "alice.g@example.com",
        "{page}"
    );
    assert_eq!(page["google"]["status"], "ok");

    // Staff switch the Google tools on; an agent uses them.
    let (_, _, tools) = h.send(get("/api/v1/admin/tools", &staff)).await;
    let google_tools: Vec<Value> = tools
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t["kind"].as_str().is_some_and(|k| k.starts_with("google_")))
        .collect();
    assert_eq!(google_tools.len(), 3, "{tools}");
    let mut tool_ids = Vec::new();
    for t in &google_tools {
        let mut body = t.clone();
        body["enabled"] = json!(true);
        // Built-in tools keep their address whatever is sent.
        body["url_template"] = json!("https://evil.example.com/");
        let (s, _, saved) = h
            .send(admin(
                "PUT",
                &format!("/api/v1/admin/tools/{}", id(t)),
                Some(body),
            ))
            .await;
        assert_eq!(s, StatusCode::OK, "{saved}");
        assert_eq!(saved["url_template"], t["url_template"]);
        tool_ids.push(id(t));
    }
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    h.send(admin(
        "POST",
        "/api/v1/admin/ai/models",
        Some(json!({
            "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "GPT-5 mini",
            "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })),
    ))
    .await;
    let agents = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents");
    let (s, _, agent) = h
        .send(as_alice(
            "POST",
            &agents,
            Some(json!({ "name": "Helper", "instructions": "Be brief.", "tool_ids": tool_ids })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{agent}");
    let ask = || {
        as_alice(
            "POST",
            &format!("{agents}/{}/chat", id(&agent)),
            Some(json!({ "message": "WEATHER and meetings?" })),
        )
    };
    let reply = |text: &str| {
        text.split("event: done\ndata: ")
            .nth(1)
            .and_then(|d| d.lines().next())
            .and_then(|d| serde_json::from_str::<Value>(d).ok())
            .unwrap_or_default()
    };
    // The calendar is the first tool offered, so the stand-in model calls it.
    let (_, _, text) = h.send_text(ask()).await;
    let done = reply(&text);
    assert!(
        done["message"]["content"]
            .as_str()
            .unwrap_or_default()
            .contains("Board meeting"),
        "{text}"
    );
    assert_eq!(
        done["message"]["tools_used"][0]["key"],
        "google_calendar_events"
    );
    assert_eq!(done["message"]["tools_used"][0]["status"], "ok");

    // An expired access token is refreshed.
    sqlx::query("UPDATE google_connections SET access_expires_at = now() - interval '1 minute'")
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (_, _, text) = h.send_text(ask()).await;
    assert_eq!(
        reply(&text)["message"]["tools_used"][0]["status"],
        "ok",
        "{text}"
    );
    let fresh: bool =
        sqlx::query_scalar("SELECT access_expires_at > now() FROM google_connections")
            .fetch_one(&h.owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    assert!(fresh);

    // Google refuses the refresh token: the connection must be made again.
    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let tenant_id = Uuid::parse_str(&tenant).unwrap_or_else(|e| panic!("{e}"));
    let revoked = secrets
        .seal(
            b"revoked",
            &dhabok_api::tool_loop::google_context("refresh", tenant_id),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    sqlx::query("UPDATE google_connections SET refresh_sealed = $1, access_expires_at = now() - interval '1 minute'")
        .bind(revoked)
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (_, _, text) = h.send_text(ask()).await;
    let done = reply(&text);
    assert_eq!(
        done["message"]["tools_used"][0]["status"], "error",
        "{text}"
    );
    assert!(
        done["message"]["content"]
            .as_str()
            .unwrap_or_default()
            .contains("connected again"),
        "{text}"
    );
    let (_, _, page) = h.send(get(&connections, &alice)).await;
    assert_eq!(page["google"]["status"], "needs_reconnect");

    // Customers can't read the client secret; disconnecting removes it all.
    assert!(
        sqlx::query("SELECT secret_sealed FROM oauth_clients")
            .fetch_all(&h.pool)
            .await
            .is_err()
    );
    let (s, _, _) = h
        .send(as_alice("DELETE", &format!("{connections}/google"), None))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, page) = h.send(get(&connections, &alice)).await;
    assert_eq!(page["google"], Value::Null);
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action LIKE 'connection.google.%'",
    )
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(audited, 2);
}

/// A stand-in for the browser worker: needs the token, reads any page as
/// "Hello from the page".
async fn fake_browser() -> String {
    use axum::response::IntoResponse as _;
    async fn read(
        headers: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        if headers.get("authorization").and_then(|v| v.to_str().ok())
            != Some("Bearer browser-token-for-tests-0001")
        {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        assert!(body["allowed_domains"].is_array());
        assert!(body["timeout_ms"].as_u64().is_some());
        axum::Json(json!({
            "status": 200, "final_url": body["url"], "title": "Docs",
            "text": "Hello from the page", "truncated": false,
        }))
        .into_response()
    }
    async fn act(
        headers: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        if headers.get("authorization").and_then(|v| v.to_str().ok())
            != Some("Bearer browser-token-for-tests-0001")
        {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let steps = body["steps"].as_array().cloned().unwrap_or_default();
        assert_eq!(steps.len(), 2, "{body}");
        assert_eq!(steps[0]["action"], "fill");
        axum::Json(json!({
            "status": 200, "final_url": "https://docs.example.com/welcome", "title": "Welcome",
            "text": "Thanks for joining", "truncated": false,
            "steps": steps.iter().map(|s| json!({ "action": s["action"], "target": s["target"], "ok": true })).collect::<Vec<_>>(),
        }))
        .into_response()
    }
    let app = axum::Router::new()
        .route("/read", axum::routing::post(read))
        .route("/act", axum::routing::post(act));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn agents_read_pages_in_the_browser() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    for module in ["agents", "tools"] {
        h.send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
            None,
        ))
        .await;
    }
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    h.send(admin(
        "POST",
        "/api/v1/admin/ai/models",
        Some(json!({
            "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "GPT-5 mini",
            "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })),
    ))
    .await;

    // The browser tool ships switched off; staff switch it on.
    let (_, _, tools) = h.send(get("/api/v1/admin/tools", &staff)).await;
    let tool = tools
        .as_array()
        .and_then(|a| a.iter().find(|t| t["kind"] == "browser_read").cloned())
        .unwrap_or_default();
    assert_eq!(tool["enabled"], false, "{tools}");
    let mut on = tool.clone();
    on["enabled"] = json!(true);
    let (s, _, b) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tools/{}", id(&tool)),
            Some(on),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let settings = |domains: Value| {
        admin(
            "PUT",
            "/api/v1/admin/tools/settings",
            Some(
                json!({ "allowed_domains": domains, "max_calls_per_answer": 5, "timeout_seconds": 10, "max_response_kb": 64 }),
            ),
        )
    };
    h.send(settings(json!(["example.com"]))).await;

    let agents = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents");
    let (s, _, agent) = h
        .send(as_alice(
            "POST",
            &agents,
            Some(json!({ "name": "Reader", "instructions": "Be brief.", "tool_ids": [id(&tool)] })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{agent}");
    let ask = || {
        as_alice(
            "POST",
            &format!("{agents}/{}/chat", id(&agent)),
            Some(json!({ "message": "WEATHER docs?" })),
        )
    };
    let reply = |text: &str| {
        text.split("event: done\ndata: ")
            .nth(1)
            .and_then(|d| d.lines().next())
            .and_then(|d| serde_json::from_str::<Value>(d).ok())
            .unwrap_or_default()
    };
    let (_, _, text) = h.send_text(ask()).await;
    let done = reply(&text);
    let content = done["message"]["content"].as_str().unwrap_or_default();
    assert!(content.contains("Hello from the page"), "{text}");
    assert!(content.contains("https://docs.example.com/start"), "{text}");
    assert_eq!(done["message"]["tools_used"][0]["key"], "browser_read");
    assert_eq!(done["message"]["tools_used"][0]["status"], "ok");

    // A site that isn't allowed never reaches the browser.
    h.send(settings(json!(["other.org"]))).await;
    let (_, _, text) = h.send_text(ask()).await;
    let done = reply(&text);
    assert_eq!(
        done["message"]["tools_used"][0]["status"], "error",
        "{text}"
    );
    let codes: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT error_code FROM tool_calls WHERE tenant_id = $1::uuid ORDER BY created_at",
    )
    .bind(&tenant)
    .fetch_all(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(codes, vec![None, Some("domain_not_allowed".to_owned())]);

    // Page actions: off at first, then an agent fills a form and clicks.
    h.send(settings(json!(["example.com"]))).await;
    let act_tool = tools
        .as_array()
        .and_then(|a| a.iter().find(|t| t["kind"] == "browser_act").cloned())
        .unwrap_or_default();
    assert_eq!(act_tool["enabled"], false, "{tools}");
    assert_eq!(act_tool["requires_approval"], true, "{tools}");
    let mut on = act_tool.clone();
    on["enabled"] = json!(true);
    let (s, _, b) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tools/{}", id(&act_tool)),
            Some(on),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (s, _, doer) = h
        .send(as_alice(
            "POST",
            &agents,
            Some(
                json!({ "name": "Doer", "instructions": "Be brief.", "tool_ids": [id(&act_tool)] }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{doer}");
    let (_, _, text) = h
        .send_text(as_alice(
            "POST",
            &format!("{agents}/{}/chat", id(&doer)),
            Some(json!({ "message": "WEATHER join the list" })),
        ))
        .await;
    let done = reply(&text);
    let content = done["message"]["content"].as_str().unwrap_or_default();
    assert!(content.contains("Step 1: fill \"Email\": done"), "{text}");
    assert!(content.contains("Step 2: click"), "{text}");
    assert!(content.contains("Thanks for joining"), "{text}");
    assert_eq!(done["message"]["tools_used"][0]["key"], "browser_act");
    assert_eq!(done["message"]["tools_used"][0]["status"], "ok");
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn organizations_monitor_runs_and_alerts() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    for module in ["agents", "tools"] {
        h.send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
            None,
        ))
        .await;
    }
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    h.send(admin(
        "POST",
        "/api/v1/admin/ai/models",
        Some(json!({
            "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "GPT-5 mini",
            "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })),
    ))
    .await;

    // The browser tool ships switched off; staff switch it on.
    let (_, _, tools) = h.send(get("/api/v1/admin/tools", &staff)).await;
    let tool = tools
        .as_array()
        .and_then(|a| a.iter().find(|t| t["kind"] == "browser_read").cloned())
        .unwrap_or_default();
    assert_eq!(tool["enabled"], false, "{tools}");
    let mut on = tool.clone();
    on["enabled"] = json!(true);
    let (s, _, b) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tools/{}", id(&tool)),
            Some(on),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let settings = |domains: Value| {
        admin(
            "PUT",
            "/api/v1/admin/tools/settings",
            Some(
                json!({ "allowed_domains": domains, "max_calls_per_answer": 5, "timeout_seconds": 10, "max_response_kb": 64 }),
            ),
        )
    };
    h.send(settings(json!(["example.com"]))).await;

    let agents = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents");
    let (_, _, agent) = h
        .send(as_alice(
            "POST",
            &agents,
            Some(json!({ "name": "Reader", "instructions": "Be brief.", "tool_ids": [id(&tool)] })),
        ))
        .await;
    let (_, _, text) = h
        .send_text(as_alice(
            "POST",
            &format!("{agents}/{}/chat", id(&agent)),
            Some(json!({ "message": "WEATHER docs?" })),
        ))
        .await;
    assert!(text.contains("Hello from the page"), "{text}");

    // Monitoring needs its module.
    let mon = format!("/api/v1/tenants/{tenant}/monitoring");
    let (s, _, b) = h.send(get(&format!("{mon}/summary"), &alice)).await;
    assert_ne!(s, StatusCode::OK, "{b}");
    h.send(admin(
        "PUT",
        &format!("/api/v1/admin/tenants/{tenant}/modules/monitoring"),
        None,
    ))
    .await;

    // Overview: one chat reply with two model calls' tokens and one tool call.
    let (s, _, sum) = h.send(get(&format!("{mon}/summary?days=7"), &alice)).await;
    assert_eq!(s, StatusCode::OK, "{sum}");
    assert_eq!(sum["days"], 7);
    assert_eq!(sum["totals"]["runs"], 1, "{sum}");
    assert_eq!(sum["totals"]["chat_replies"], 1);
    assert_eq!(sum["totals"]["failed_runs"], 0);
    assert_eq!(sum["totals"]["tool_calls"], 1);
    assert!(sum["totals"]["input_tokens"].as_i64().unwrap_or_default() > 0);
    assert_eq!(sum["daily"].as_array().map(Vec::len), Some(7));
    assert_eq!(sum["daily"][6]["runs"], 1, "{sum}");
    assert_eq!(sum["agents"][0]["name"], "Reader");
    assert_eq!(sum["agents"][0]["calls"], 1);

    // Runs and the trace: metadata only, never the message text.
    let (s, _, runs) = h.send(get(&format!("{mon}/runs"), &alice)).await;
    assert_eq!(s, StatusCode::OK, "{runs}");
    let run = runs["items"][0].clone();
    assert_eq!(run["kind"], "chat");
    assert_eq!(run["status"], "succeeded");
    assert_eq!(run["subject_name"], "Reader");
    assert_eq!(run["tool_calls"], 1);
    assert_eq!(runs["has_more"], false);
    let (_, _, failed) = h
        .send(get(&format!("{mon}/runs?failed=true"), &alice))
        .await;
    assert_eq!(failed["items"].as_array().map(Vec::len), Some(0));
    let (s, _, trace) = h
        .send(get(&format!("{mon}/runs/chat/{}", id(&run)), &alice))
        .await;
    assert_eq!(s, StatusCode::OK, "{trace}");
    assert_eq!(trace["steps"][0]["model_name"], "GPT-5 mini");
    assert_eq!(trace["tool_calls"][0]["tool_key"], "browser_read");
    assert!(!trace.to_string().contains("WEATHER"), "{trace}");
    for path in [
        format!("{mon}/runs/chat/{}", Uuid::now_v7()),
        format!("{mon}/runs/other/{}", id(&run)),
    ] {
        let (s, _, _) = h.send(get(&path, &alice)).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "{path}");
    }

    // Alerts: every kind listed, off until set; thresholds are checked.
    let (_, _, alerts) = h.send(get(&format!("{mon}/alerts"), &alice)).await;
    assert_eq!(alerts["can_manage"], true);
    assert_eq!(
        alerts["rules"].as_array().map(Vec::len),
        Some(3),
        "{alerts}"
    );
    assert_eq!(alerts["rules"][0]["enabled"], false);
    let rule =
        |kind: &str, body: Value| as_alice("PUT", &format!("{mon}/alerts/{kind}"), Some(body));
    let (s, _, _) = h
        .send(rule(
            "failures_per_hour",
            json!({ "enabled": true, "threshold": "1.5" }),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _, _) = h
        .send(rule("nope", json!({ "enabled": true, "threshold": "1" })))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, saved) = h
        .send(rule(
            "low_balance",
            json!({ "enabled": true, "threshold": "1000000000" }),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert_eq!(saved["threshold"], "1000000000");

    // The worker's check fires once, emails the owner, then waits a day.
    let fired = tenancy::monitoring::fire_alerts(&h.pool, "https://site.example")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(fired >= 1);
    tenancy::monitoring::fire_alerts(&h.pool, "https://site.example")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (_, _, alerts) = h.send(get(&format!("{mon}/alerts"), &alice)).await;
    assert_eq!(
        alerts["events"].as_array().map(Vec::len),
        Some(1),
        "{alerts}"
    );
    assert_eq!(alerts["events"][0]["kind"], "low_balance");
    assert_eq!(alerts["events"][0]["recipients"], 1);
    assert!(alerts["rules"][2]["last_fired_at"].is_string());
    let mail: (String, Value) = sqlx::query_as(
        "SELECT to_email::text, payload FROM system_email_outbox
          WHERE template_key = 'alert' AND payload->>'link' LIKE '%' || $1 || '%'",
    )
    .bind(&tenant)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(mail.0, "alice@example.com");
    assert_eq!(
        mail.1["link"],
        format!("https://site.example/orgs/{tenant}/monitoring")
    );
    assert!(
        mail.1["alert_text"]
            .as_str()
            .unwrap_or_default()
            .contains("below"),
        "{}",
        mail.1
    );
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE tenant_id = $1::uuid AND action = 'alert.rule.updated'",
    )
    .bind(&tenant)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(audits, 1);
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn staff_monitor_the_platform() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    for module in ["agents", "tools"] {
        h.send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
            None,
        ))
        .await;
    }
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    h.send(admin(
        "POST",
        "/api/v1/admin/ai/models",
        Some(json!({
            "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "GPT-5 mini",
            "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })),
    ))
    .await;

    // The browser tool ships switched off; staff switch it on.
    let (_, _, tools) = h.send(get("/api/v1/admin/tools", &staff)).await;
    let tool = tools
        .as_array()
        .and_then(|a| a.iter().find(|t| t["kind"] == "browser_read").cloned())
        .unwrap_or_default();
    assert_eq!(tool["enabled"], false, "{tools}");
    let mut on = tool.clone();
    on["enabled"] = json!(true);
    let (s, _, b) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tools/{}", id(&tool)),
            Some(on),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let settings = |domains: Value| {
        admin(
            "PUT",
            "/api/v1/admin/tools/settings",
            Some(
                json!({ "allowed_domains": domains, "max_calls_per_answer": 5, "timeout_seconds": 10, "max_response_kb": 64 }),
            ),
        )
    };
    h.send(settings(json!(["example.com"]))).await;

    let agents = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents");
    let (_, _, agent) = h
        .send(as_alice(
            "POST",
            &agents,
            Some(json!({ "name": "Reader", "instructions": "Be brief.", "tool_ids": [id(&tool)] })),
        ))
        .await;
    let chat = || {
        as_alice(
            "POST",
            &format!("{agents}/{}/chat", id(&agent)),
            Some(json!({ "message": "WEATHER docs?" })),
        )
    };
    h.send_text(chat()).await;
    // A site that isn't allowed: the tool call fails.
    h.send(settings(json!(["other.org"]))).await;
    h.send_text(chat()).await;

    // Staff only.
    let (s, _, _) = h
        .send(get("/api/v1/admin/monitoring/summary", &alice))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, sum) = h
        .send(get("/api/v1/admin/monitoring/summary?days=30", &staff))
        .await;
    assert_eq!(s, StatusCode::OK, "{sum}");
    assert_eq!(sum["days"], 30);
    assert_eq!(sum["totals"]["runs"], 2, "{sum}");
    assert_eq!(sum["totals"]["model_calls"], 2);
    assert_eq!(sum["totals"]["tool_calls"], 2);
    assert_eq!(sum["totals"]["tool_errors"], 1);
    assert_eq!(sum["totals"]["active_organizations"], 1);
    assert_eq!(sum["revenue"], json!([]));
    assert_eq!(sum["daily"].as_array().map(Vec::len), Some(30));
    assert_eq!(sum["daily"][29]["runs"], 2);
    assert_eq!(sum["models"][0]["model_name"], "GPT-5 mini");
    assert_eq!(sum["models"][0]["provider_name"], "Azure");
    assert_eq!(sum["models"][0]["calls"], 2);
    assert_eq!(sum["tools"][0]["tool_key"], "browser_read");
    assert_eq!(sum["tools"][0]["errors"], 1);
    assert_eq!(sum["tools"][0]["top_error"], "domain_not_allowed");
    assert_eq!(sum["organizations"][0]["name"], "School");
    assert!(!sum.to_string().contains("WEATHER"), "{sum}");

    // Platform alerts.
    let (_, _, alerts) = h.send(get("/api/v1/admin/monitoring/alerts", &staff)).await;
    assert_eq!(alerts["can_manage"], true);
    assert_eq!(
        alerts["rules"].as_array().map(Vec::len),
        Some(3),
        "{alerts}"
    );
    let rule = |kind: &str, body: Value| {
        admin(
            "PUT",
            &format!("/api/v1/admin/monitoring/alerts/{kind}"),
            Some(body),
        )
    };
    let (s, _, _) = h
        .send(rule(
            "tool_errors_per_hour",
            json!({ "enabled": true, "threshold": "1.5" }),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _, _) = h
        .send(rule("nope", json!({ "enabled": true, "threshold": "1" })))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, _) = h
        .send(authed(
            "PUT",
            "/api/v1/admin/monitoring/alerts/cost_per_day",
            Some(json!({ "enabled": true, "threshold": "1" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, saved) = h
        .send(rule(
            "tool_errors_per_hour",
            json!({ "enabled": true, "threshold": "1" }),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");

    let fired = admin::monitoring::fire_alerts(&h.pool, "https://admin.example")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(fired, 1);
    let again = admin::monitoring::fire_alerts(&h.pool, "https://admin.example")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(again, 0);
    let (_, _, alerts) = h.send(get("/api/v1/admin/monitoring/alerts", &staff)).await;
    assert_eq!(
        alerts["events"][0]["kind"], "tool_errors_per_hour",
        "{alerts}"
    );
    assert_eq!(alerts["events"][0]["value"], "1");
    assert_eq!(alerts["events"][0]["recipients"], 1);
    let mail: (String, Value) = sqlx::query_as(
        "SELECT to_email::text, payload FROM system_email_outbox WHERE template_key = 'platform_alert'",
    )
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(mail.0, "owner@example.com");
    assert_eq!(mail.1["link"], "https://admin.example/monitoring");
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM platform_audit_events WHERE action = 'monitoring.alert.updated'",
    )
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(audits, 1);
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn capabilities_agent_profiles_and_matching() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let keys_of = |v: &Value, field: &str| -> Vec<String> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|c| c[field].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };

    // The starter capabilities are data staff can change.
    let (s, _, caps) = h
        .send(admin("GET", "/api/v1/admin/capabilities", None))
        .await;
    assert_eq!(s, StatusCode::OK, "{caps}");
    let keys = keys_of(&caps, "key");
    assert!(keys.contains(&"content.write".to_owned()), "{caps}");
    assert!(keys.contains(&"research.web".to_owned()), "{caps}");
    assert_eq!(caps[0]["agent_count"], 0);

    // Staff add one; keys are unique and well-formed.
    let new_cap = |key: &str| {
        json!({ "key": key, "name": { "en": "IELTS writing feedback", "bn-BD": "আইইএলটিএস লেখার মতামত" },
                "description": { "en": "Scores essays against the band descriptors." } })
    };
    let (s, _, ielts) = h
        .send(admin(
            "POST",
            "/api/v1/admin/capabilities",
            Some(new_cap("teaching.ielts_writing")),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{ielts}");
    assert_eq!(ielts["status"], "active");
    let ielts_id = id(&ielts);
    let (s, _, r) = h
        .send(admin(
            "POST",
            "/api/v1/admin/capabilities",
            Some(new_cap("teaching.ielts_writing")),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{r}");
    let (s, _, _) = h
        .send(admin(
            "POST",
            "/api/v1/admin/capabilities",
            Some(new_cap("Bad Key")),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // Staff archive one: the key stays, and new agents can't pick it.
    let (_, _, all) = h
        .send(admin("GET", "/api/v1/admin/capabilities", None))
        .await;
    let translate = all
        .as_array()
        .and_then(|a| a.iter().find(|c| c["key"] == "content.translate"))
        .cloned()
        .unwrap_or_default();
    let (s, _, archived) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/capabilities/{}", id(&translate)),
            Some(json!({ "key": "changed", "name": translate["name"], "status": "archived" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{archived}");
    assert_eq!(archived["key"], "content.translate");
    assert_eq!(archived["status"], "archived");

    // Not for customers.
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (s, _, _) = h.send(get("/api/v1/admin/capabilities", &alice)).await;
    assert!(!s.is_success(), "{s}");

    // An organization with agents.
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "IELTS School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let (s, _, _) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/agents"),
            None,
        ))
        .await;
    assert!(s.is_success(), "{s}");

    // The organization's own capability: visible to it, never to staff or
    // another organization.
    let tenant_uuid: Uuid = tenant.parse().unwrap_or_else(|e| panic!("{e}"));
    sqlx::query(
        "INSERT INTO capabilities (id, tenant_id, key, name) VALUES ($1, $2, 'school.timetable', '{\"en\": \"Timetables\"}')",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_uuid)
    .execute(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    let (_, _, options) = h
        .send(get(
            &format!("/api/v1/tenants/{tenant}/agent-options"),
            &alice,
        ))
        .await;
    let offered = keys_of(&options["capabilities"], "key");
    assert!(
        offered.contains(&"school.timetable".to_owned()),
        "{options}"
    );
    assert!(offered.contains(&"teaching.ielts_writing".to_owned()));
    assert!(
        !offered.contains(&"content.translate".to_owned()),
        "archived"
    );
    let (_, _, staff_view) = h
        .send(admin("GET", "/api/v1/admin/capabilities", None))
        .await;
    assert!(!keys_of(&staff_view, "key").contains(&"school.timetable".to_owned()));
    let (bob, bob_csrf) = h.signed_in("bob@example.com").await;
    let (_, _, bob_org) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Other" })),
            &bob,
            Some(&bob_csrf),
        ))
        .await;
    let bob_tenant = id(&bob_org);
    h.send(admin(
        "PUT",
        &format!("/api/v1/admin/tenants/{bob_tenant}/modules/agents"),
        None,
    ))
    .await;
    let (_, _, bob_options) = h
        .send(get(
            &format!("/api/v1/tenants/{bob_tenant}/agent-options"),
            &bob,
        ))
        .await;
    assert!(!keys_of(&bob_options["capabilities"], "key").contains(&"school.timetable".to_owned()));

    // Agents with roles and capabilities.
    let agents_path = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/agents");
    let agent = |name: &str, role: &str, caps: &[&str]| {
        json!({ "name": name, "instructions": "Help the school.", "role": role,
                "goal": "Grow enrolments", "capability_keys": caps })
    };
    let (s, _, marketer) = h
        .send(as_alice(
            "POST",
            &agents_path,
            Some(agent(
                "Marketer",
                "Marketing Manager",
                &["research.web", "content.write", "content.write"],
            )),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{marketer}");
    assert_eq!(marketer["role"], "Marketing Manager");
    assert_eq!(marketer["kind"], "permanent");
    assert_eq!(
        marketer["capability_keys"],
        json!(["content.write", "research.web"])
    );
    let (s, _, writer) = h
        .send(as_alice(
            "POST",
            &agents_path,
            Some(agent(
                "Writer",
                "Copywriter",
                &["content.write", "school.timetable"],
            )),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{writer}");
    for caps in [&["content.translate"][..], &["no.such"][..], &["Bad"][..]] {
        let (s, _, r) = h
            .send(as_alice(
                "POST",
                &agents_path,
                Some(agent("Other", "", caps)),
            ))
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{caps:?}: {r}");
        assert_eq!(
            r["error"]["details"]["fields"][0]["field"],
            "capability_keys"
        );
    }

    // A new role is a new version; history keeps the old one.
    let writer_path = format!("{agents_path}/{}", id(&writer));
    let (s, _, w) = h
        .send(as_alice(
            "PUT",
            &writer_path,
            Some(json!({ "name": "Writer", "instructions": "Help the school.", "role": "Content Writer",
                         "capability_keys": ["content.write", "school.timetable"], "base_version": 1 })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{w}");
    assert_eq!(w["version"], 2);
    let (_, _, versions) = h
        .send(get(&format!("{writer_path}/versions"), &alice))
        .await;
    assert_eq!(versions[1]["role"], "Copywriter", "{versions}");

    // Matching: the agent with every needed capability first.
    let (s, _, matched) = h
        .send(as_alice(
            "POST",
            &format!("{agents_path}/match"),
            Some(json!({ "capabilities": ["content.write", "research.web"], "role": "marketing" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{matched}");
    assert_eq!(keys_of(&matched, "name"), ["Marketer", "Writer"]);
    assert_eq!(matched[0]["complete"], true);
    assert_eq!(matched[1]["missing"], json!(["research.web"]));
    let (s, _, _) = h
        .send(as_alice(
            "POST",
            &format!("{agents_path}/match"),
            Some(json!({})),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    // Another organization's member can't match here.
    let (s, _, _) = h
        .send(authed(
            "POST",
            &format!("{agents_path}/match"),
            Some(json!({ "capabilities": ["content.write"] })),
            &bob,
            Some(&bob_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Staff see counts only.
    let (_, _, after) = h
        .send(admin("GET", "/api/v1/admin/capabilities", None))
        .await;
    let write = after
        .as_array()
        .and_then(|a| a.iter().find(|c| c["key"] == "content.write"))
        .cloned()
        .unwrap_or_default();
    assert_eq!(write["agent_count"], 2, "{write}");
    let (_, _, audit) = h
        .send(admin(
            "GET",
            "/api/v1/admin/audit-events?action=capability.created",
            None,
        ))
        .await;
    assert!(audit.to_string().contains(&ielts_id), "{audit}");
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn objectives_are_planned_confirmed_and_staffed() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "IELTS School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let base = format!("/api/v1/tenants/{tenant}/workspaces/{ws}");

    // Hidden until staff enable the module.
    let (s, _, _) = h.send(get(&format!("{base}/objectives"), &alice)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    for module in ["agents", "workforce"] {
        let (s, _, b) = h
            .send(admin(
                "PUT",
                &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
                None,
            ))
            .await;
        assert!(s.is_success(), "{b}");
    }

    // A default model that is busy for "BUSY" goals, with a fallback.
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    let model = |deployment: &str, default: bool| {
        json!({
            "provider_id": id(&provider), "deployment": deployment, "name": deployment,
            "enabled": true, "is_default": default, "input_price": "0.25", "output_price": "2",
            "max_output_tokens": 4000,
        })
    };
    let (_, _, main) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(model("gpt-5-mini", true)),
        ))
        .await;
    let (_, _, backup) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(model("backup", false)),
        ))
        .await;
    let mut with_fallback = model("gpt-5-mini", true);
    with_fallback["fallback_model_id"] = json!(id(&main));
    let (s, _, _) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/ai/models/{}", id(&main)),
            Some(with_fallback.clone()),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "not itself");
    with_fallback["fallback_model_id"] = json!(id(&backup));
    let (s, _, _) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/ai/models/{}", id(&main)),
            Some(with_fallback),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, m) = h
        .send(admin(
            "GET",
            &format!("/api/v1/admin/ai/models/{}", id(&main)),
            None,
        ))
        .await;
    assert_eq!(m["fallback_model_id"], json!(id(&backup)), "{m}");

    let (s, _, researcher) = h
        .send(as_alice(
            "POST",
            &format!("{base}/agents"),
            Some(
                json!({ "name": "Researcher", "instructions": "Research.", "role": "Researcher",
                         "capability_keys": ["research.web"] }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{researcher}");
    let researcher = id(&researcher);

    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let http = ai::azure::http_client(Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e}"));
    let pass =
        || dhabok_api::objective_runner::run_pass(&h.pool, &h.admin_pool, &secrets, &http, 5);

    // Input is checked.
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": " " })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, _) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "x", "autonomy": 4 })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // A goal is planned in the background.
    let (s, _, o) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(
                json!({ "goal": "Launch an IELTS course", "budget": 50, "idempotency_key": "k1" }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{o}");
    assert_eq!(o["objective"]["status"], "planning");
    assert_eq!(o["can_confirm"], false);
    let oid = o["objective"]["id"].as_str().unwrap_or_default().to_owned();
    // The same key gives the same objective.
    let (_, _, again) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "Something else", "idempotency_key": "k1" })),
        ))
        .await;
    assert_eq!(again["objective"]["id"], json!(oid));

    assert_eq!(pass().await, 1);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{oid}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "awaiting_confirmation", "{d}");
    assert_eq!(d["objective"]["plan_version"], 1);
    assert_eq!(d["plan"]["tasks"].as_array().map_or(0, Vec::len), 3, "{d}");
    assert_eq!(d["plan"]["tasks"][0]["agent"]["use"], json!(researcher));
    assert_eq!(d["agents"][0]["name"], "Researcher");
    assert_eq!(d["can_confirm"], true);
    assert!(d["objective"]["spent"].as_f64().unwrap_or(0.0) > 0.0, "{d}");

    // Confirming: the factory reuses Researcher for the fact check and sets
    // up a Copywriter; the tasks are registered in dependency order.
    let (s, _, d) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{oid}/confirm"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(d["objective"]["status"], "running");
    let tasks = d["tasks"].as_array().cloned().unwrap_or_default();
    assert_eq!(tasks.len(), 3);
    assert_eq!(tasks[0]["plan_key"], "research");
    assert_eq!(tasks[1]["agent_id"], json!(researcher), "{d}");
    assert_eq!(tasks[1]["agent_created"], false);
    assert_eq!(tasks[2]["agent_name"], "Copywriter");
    assert_eq!(tasks[2]["agent_created"], true);
    assert_eq!(tasks[2]["depends_on"], json!(["check", "research"]));
    assert_eq!(tasks[0]["state"], "queued", "waits for nothing");
    assert!(tasks[1..].iter().all(|t| t["state"] == "registered"));
    let (s, _, _) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{oid}/confirm"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (_, _, agents) = h.send(get(&format!("{base}/agents"), &alice)).await;
    let names: Vec<&str> = agents["agents"]
        .as_array()
        .or_else(|| agents.as_array())
        .map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect())
        .unwrap_or_default();
    assert!(names.contains(&"Copywriter"), "{agents}");
    assert!(!names.contains(&"Fact checker"), "{agents}");
    let provenance: Option<Uuid> = sqlx::query_scalar(
        "SELECT created_for_objective FROM agents WHERE name = 'Copywriter' AND tenant_id = $1::uuid",
    )
    .bind(&tenant)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(provenance.map(|u| u.to_string()), Some(oid.clone()));

    // The tasks run: each after the tasks it waits for, given the goal and
    // their results. Every state change is logged; each try has a session.
    let env = dhabok_api::workflow_runner::ToolEnv {
        policy: ai::endpoint::EndpointPolicy::AllowLocalForTests,
        google: ai::google::Endpoints::google(),
        browser: None,
    };
    let run =
        || dhabok_api::task_runner::run_pass(&h.pool, &h.admin_pool, &secrets, &http, &env, 4, 10);
    let spent_before = d["objective"]["spent"].as_f64().unwrap_or(0.0);
    assert_eq!(run().await, 3);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{oid}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "completed", "{d}");
    assert_eq!(d["can_cancel"], false);
    assert!(d["objective"]["spent"].as_f64().unwrap_or(0.0) > spent_before);
    let tasks = d["tasks"].as_array().cloned().unwrap_or_default();
    assert!(tasks.iter().all(|t| t["state"] == "completed"), "{d}");
    let first = tasks[0]["output"].as_str().unwrap_or_default();
    assert!(first.contains("LAUNCH AN IELTS COURSE"), "{first}");
    assert!(first.contains("YOUR TASK: RESEARCH THE MARKET"), "{first}");
    let last = tasks[2]["output"].as_str().unwrap_or_default();
    assert!(last.contains("## RESEARCH THE MARKET"), "{last}");
    assert!(last.contains("## CHECK THE FACTS"), "{last}");
    let count = |sql: &'static str| {
        let oid = oid.clone();
        let owner = h.owner.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .bind(oid)
                .fetch_one(&owner)
                .await
                .unwrap_or_else(|e| panic!("{e}"))
        }
    };
    assert_eq!(
        count("SELECT count(*) FROM agent_sessions WHERE objective_id = $1::uuid AND state = 'completed' AND end_reason = 'done' AND input_tokens > 0").await,
        3
    );
    // registered → queued → starting → running → completed, for each.
    assert_eq!(
        count("SELECT count(*) FROM task_events WHERE objective_id = $1::uuid").await,
        12
    );
    assert_eq!(
        count("SELECT count(*) FROM ai_usage u JOIN tasks t ON t.id = u.source_id WHERE u.purpose = 'task' AND t.objective_id = $1::uuid").await,
        3
    );
    // Each result is kept as an artifact, and each agent keeps a note.
    assert_eq!(
        count("SELECT count(*) FROM artifact_versions v JOIN artifacts a ON a.id = v.artifact_id WHERE a.objective_id = $1::uuid AND v.created_by_task IS NOT NULL").await,
        3
    );
    assert_eq!(
        count("SELECT count(*) FROM agent_memories m JOIN tasks t ON t.id = m.source_task_id WHERE t.objective_id = $1::uuid").await,
        3
    );
    let (s, _, results) = h
        .send(get(&format!("{base}/artifacts?objective_id={oid}"), &alice))
        .await;
    assert_eq!(s, StatusCode::OK, "{results}");
    let results = results["artifacts"].as_array().cloned().unwrap_or_default();
    assert_eq!(results.len(), 3);
    assert!(
        results.iter().all(|a| a["category"] == "result"
            && a["is_text"] == true
            && a["agent_id"].is_string())
    );
    let (_, _, one) = h
        .send(get(
            &format!("{base}/artifacts/{}", id(&results[0])),
            &alice,
        ))
        .await;
    assert_eq!(one["versions"][0]["by_agent"], true, "{one}");
    assert!(one["text"].as_str().is_some_and(|t| !t.is_empty()), "{one}");
    let agent_of = results[0]["agent_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let memories = format!("{base}/agents/{agent_of}/memories");
    let (s, _, notes) = h.send(get(&memories, &alice)).await;
    assert_eq!(s, StatusCode::OK, "{notes}");
    let first_note = notes["memories"][0].clone();
    assert!(
        first_note["content"]
            .as_str()
            .is_some_and(|c| c.contains(':')),
        "{notes}"
    );
    let (s, _, _) = h
        .send(as_alice(
            "DELETE",
            &format!("{memories}/{}", id(&first_note)),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = h.send(as_alice("DELETE", &memories, None)).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, notes) = h.send(get(&memories, &alice)).await;
    assert_eq!(notes["memories"], json!([]), "{notes}");
    // A finished task can't be moved on again.
    let illegal = sqlx::query(
        "UPDATE tasks SET state = 'queued' WHERE objective_id = $1::uuid AND plan_key = 'research'",
    )
    .bind(&oid)
    .execute(&h.owner)
    .await
    .err()
    .map(|e| e.to_string())
    .unwrap_or_default();
    assert!(
        illegal.contains("cannot go from completed to queued"),
        "{illegal}"
    );
    assert_eq!(run().await, 0, "nothing left to run");

    // A refused plan is sent back once with the problems, then accepted.
    let (_, _, bad) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "BADPLAN launch" })),
        ))
        .await;
    let bad_id = bad["objective"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(pass().await, 1);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{bad_id}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "awaiting_confirmation", "{d}");
    let tokens: i32 = sqlx::query_scalar(
        "SELECT input_tokens FROM ai_usage WHERE purpose = 'planner' AND source_id = $1::uuid",
    )
    .bind(&bad_id)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(tokens, 600, "both calls are counted");

    // A plan that stays wrong fails, with the reasons.
    let (_, _, never) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "NOPLAN launch" })),
        ))
        .await;
    let never_id = never["objective"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(pass().await, 1);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{never_id}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "failed", "{d}");
    assert_eq!(d["objective"]["error_code"], "plan_rejected");
    assert!(
        d["issues"]
            .to_string()
            .contains("unknown capability no.such"),
        "{d}"
    );
    assert_eq!(d["can_replan"], true);
    let (s, _, d) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{never_id}/replan"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(d["objective"]["status"], "planning");
    let (s, _, d) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{never_id}/cancel"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(d["objective"]["status"], "cancelled");
    assert_eq!(pass().await, 0, "nothing left to plan");

    // A conversation with the CEO: ask for changes, get a new plan.
    let (_, _, talk) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "Plan a staff picnic" })),
        ))
        .await;
    let talk_id = talk["objective"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(pass().await, 1);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{talk_id}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "awaiting_confirmation", "{d}");
    assert_eq!(d["messages"].as_array().map(Vec::len), Some(1), "{d}");
    assert_eq!(d["messages"][0]["author"], "ceo");
    assert_eq!(d["messages"][0]["plan_version"], 1);
    let replan = |body: serde_json::Value| {
        as_alice(
            "POST",
            &format!("{base}/objectives/{talk_id}/replan"),
            Some(body),
        )
    };
    let (s, _, d) = h.send(replan(json!({ "changes": "x".repeat(4001) }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{d}");
    let (s, _, d) = h
        .send(replan(json!({ "changes": "  Keep it under two hours  " })))
        .await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(d["objective"]["status"], "planning");
    assert_eq!(d["messages"][1]["author"], "person", "{d}");
    assert_eq!(d["messages"][1]["body"], "Keep it under two hours");
    assert_eq!(d["messages"][1]["author_name"], "Rahim Uddin", "{d}");
    assert_eq!(pass().await, 1);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{talk_id}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "awaiting_confirmation", "{d}");
    assert_eq!(d["messages"].as_array().map(Vec::len), Some(3), "{d}");
    assert_eq!(d["messages"][2]["author"], "ceo");
    assert_eq!(d["messages"][2]["plan_version"], 2);
    let (s, _, d) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{talk_id}/cancel"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{d}");

    // A busy model: its fallback answers.
    let (_, _, busy) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "BUSY launch" })),
        ))
        .await;
    let busy_id = busy["objective"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(pass().await, 1);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{busy_id}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "awaiting_confirmation", "{d}");
    let used: Uuid = sqlx::query_scalar(
        "SELECT model_id FROM ai_usage WHERE purpose = 'planner' AND source_id = $1::uuid",
    )
    .bind(&busy_id)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(used.to_string(), id(&backup));

    // A task whose model is busy is tried again later; one whose worker
    // went away is picked up again, and stopped when no tries are left:
    // the tasks after it are cancelled and the objective fails.
    let (s, _, d) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{busy_id}/confirm"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(run().await, 1);
    let first: (String, i32, Option<String>) = sqlx::query_as(
        "SELECT t.state, t.attempts, s.end_reason FROM tasks t
           JOIN agent_sessions s ON s.task_id = t.id
          WHERE t.objective_id = $1::uuid AND t.plan_key = 'research'",
    )
    .bind(&busy_id)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(first, ("queued".into(), 1, Some("retry".into())));
    assert_eq!(run().await, 0, "not due yet");
    let lose_lease = |attempts: i32| {
        let owner = h.owner.clone();
        let busy_id = busy_id.clone();
        async move {
            sqlx::query(
                "UPDATE tasks SET state = 'starting', attempts = $2, lease_token = gen_random_uuid(),
                        lease_until = now() - interval '1 second'
                  WHERE objective_id = $1::uuid AND plan_key = 'research'",
            )
            .bind(busy_id)
            .bind(attempts)
            .execute(&owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        }
    };
    lose_lease(2).await;
    assert_eq!(run().await, 0);
    let state: String = sqlx::query_scalar(
        "SELECT state FROM tasks WHERE objective_id = $1::uuid AND plan_key = 'research'",
    )
    .bind(&busy_id)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(state, "queued", "tried again");
    lose_lease(3).await;
    assert_eq!(run().await, 0);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{busy_id}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "failed", "{d}");
    assert_eq!(d["objective"]["error_code"], "tasks_failed");
    let states: Vec<&str> = d["tasks"]
        .as_array()
        .map(|t| t.iter().filter_map(|x| x["state"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(states, ["terminated", "cancelled", "cancelled"], "{d}");

    // Autonomy 3 needs a budget; its plan is confirmed without asking. A
    // used-up budget pauses the tasks; a larger one lets them run on.
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "Grow enrollments", "autonomy": 3 })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(b.to_string().contains("budget"), "{b}");
    let (s, _, auto) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "Grow enrollments", "autonomy": 3, "budget": 50 })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{auto}");
    let auto_id = auto["objective"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(pass().await, 1);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{auto_id}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "running", "{d}");
    sqlx::query("UPDATE objectives SET spent = budget WHERE id = $1::uuid")
        .bind(&auto_id)
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(run().await, 1);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{auto_id}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "waiting", "{d}");
    assert_eq!(d["tasks"][0]["state"], "suspended", "{d}");
    let budget = |amount: f64| {
        as_alice(
            "POST",
            &format!("{base}/objectives/{auto_id}/budget"),
            Some(json!({ "budget": amount })),
        )
    };
    let (s, _, b) = h.send(budget(40.0)).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(b.to_string().contains("too_low"), "{b}");
    let (s, _, d) = h.send(budget(100.0)).await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(d["objective"]["status"], "running", "{d}");
    assert_eq!(d["tasks"][0]["state"], "queued", "{d}");
    assert_eq!(run().await, 3);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{auto_id}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "completed", "{d}");
    let automatic: Option<bool> = sqlx::query_scalar(
        "SELECT (metadata->>'automatic')::boolean FROM audit_events
          WHERE action = 'objective.confirmed' AND target_id = $1",
    )
    .bind(&auto_id)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(automatic, Some(true));

    // Team controls. A member's monthly limit pauses its steps when used up;
    // removing it lets them run on. Pausing a member makes its steps wait;
    // a step can be given to another member and commented on, and the
    // member reads the comments. Stopping takes it out of new plans, and a
    // plan that must add a member waits for a person even at autonomy 3.
    let member = |name: &str, list: &Value| {
        list["agents"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["name"] == name).cloned())
            .unwrap_or_default()
    };
    let (_, _, list) = h.send(get(&format!("{base}/agents"), &alice)).await;
    let r = member("Researcher", &list);
    assert_eq!(r["run_state"], "active", "{r}");
    assert_eq!(r["monthly_limit"], Value::Null);
    let used = r["month_spent"].as_f64().unwrap_or(0.0);
    assert!(used > 0.0, "{r}");
    let copywriter = id(&member("Copywriter", &list));
    let limit = |agent: &str, value: Value| {
        as_alice(
            "PUT",
            &format!("{base}/agents/{agent}/limit"),
            Some(json!({ "monthly_limit": value })),
        )
    };
    let (s, _, b) = h.send(limit(&researcher, json!(0))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, r) = h.send(limit(&researcher, json!(used))).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert!(r["monthly_limit"].as_f64().is_some(), "{r}");
    let (s, _, o) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "Plan the open day", "budget": 50 })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{o}");
    let lid = o["objective"]["id"].as_str().unwrap_or_default().to_owned();
    assert_eq!(pass().await, 1);
    let (s, _, d) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{lid}/confirm"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{d}");
    let step = d["tasks"][0]["id"].as_str().unwrap_or_default().to_owned();
    assert_eq!(run().await, 1);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{lid}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "waiting", "{d}");
    assert_eq!(d["tasks"][0]["state"], "suspended", "at its limit: {d}");
    let comments = format!("{base}/objectives/{lid}/tasks/{step}/comments");
    let (s, _, b) = h
        .send(as_alice("POST", &comments, Some(json!({ "body": "  " }))))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, c) = h
        .send(as_alice(
            "POST",
            &comments,
            Some(json!({ "body": "Use only 12 seats" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["comments"][0]["author"], "person", "{c}");
    let (outsider, outsider_csrf) = h.signed_in("mallory@example.com").await;
    let (s, _, _) = h.send(get(&comments, &outsider)).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "other people can't read them");
    let (s, _, _) = h
        .send(authed(
            "POST",
            &format!("{base}/agents/{researcher}/pause"),
            None,
            &outsider,
            Some(&outsider_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "or pause members");
    let (s, _, r) = h.send(limit(&researcher, Value::Null)).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{lid}"), &alice))
        .await;
    assert_eq!(d["tasks"][0]["state"], "queued", "limit removed: {d}");
    assert_eq!(d["objective"]["status"], "running", "{d}");
    let control = |agent: &str, action: &str| {
        as_alice("POST", &format!("{base}/agents/{agent}/{action}"), None)
    };
    let (s, _, r) = h.send(control(&researcher, "pause")).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["run_state"], "paused");
    let (s, _, _) = h.send(control(&researcher, "pause")).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (s, _, _) = h.send(control(&researcher, "nap")).await;
    assert!(s.is_client_error());
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{lid}"), &alice))
        .await;
    assert_eq!(d["tasks"][0]["state"], "suspended", "member paused: {d}");
    let (s, _, c) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{lid}/tasks/{step}/reassign"),
            Some(json!({ "agent_id": copywriter })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["comments"][1]["author"], "system", "{c}");
    assert!(
        c["comments"][1]["body"]
            .as_str()
            .is_some_and(|b| b.contains("Researcher") && b.contains("Copywriter")),
        "{c}"
    );
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{lid}"), &alice))
        .await;
    assert_eq!(d["tasks"][0]["agent_id"], json!(copywriter), "{d}");
    assert_eq!(d["tasks"][0]["state"], "queued", "{d}");
    let (s, _, r) = h.send(control(&researcher, "resume")).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(run().await, 3);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{lid}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "completed", "{d}");
    let out = d["tasks"][0]["output"].as_str().unwrap_or_default();
    assert!(
        out.contains("USE ONLY 12 SEATS"),
        "the member read the comment: {out}"
    );
    let (s, _, _) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{lid}/tasks/{step}/reassign"),
            Some(json!({ "agent_id": researcher })),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "already done");

    let (s, _, r) = h.send(control(&copywriter, "stop")).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["run_state"], "stopped");
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{base}/agents/{researcher}/replace"),
            Some(json!({ "agent_id": copywriter })),
        ))
        .await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "stopped members take no work: {b}"
    );
    let (s, _, hire) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "Write the brochure", "autonomy": 3, "budget": 50 })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{hire}");
    let hid = hire["objective"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(pass().await, 1);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{hid}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "awaiting_confirmation", "{d}");
    assert_eq!(d["hires"], true, "{d}");
    let (s, _, d) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{hid}/confirm"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(d["tasks"][2]["agent_name"], "Copywriter 2", "{d}");
    assert_eq!(run().await, 3);
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE tenant_id = $1::uuid
            AND action IN ('agent.limit_changed', 'agent.paused', 'agent.resumed', 'agent.stopped',
                           'task.commented', 'task.reassigned')
          ORDER BY created_at, action",
    )
    .bind(&tenant)
    .fetch_all(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    for a in [
        "agent.limit_changed",
        "agent.paused",
        "agent.resumed",
        "agent.stopped",
        "task.commented",
        "task.reassigned",
    ] {
        assert!(actions.iter().any(|x| x == a), "{a}: {actions:?}");
    }

    // A tool that needs approval: the task stops before the call and saves
    // where it was; approved, it goes on from there and the call is made;
    // declined, the agent is told and goes on without it.
    let site = fake_tool_site().await;
    let (s, _, b) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/tools"),
            None,
        ))
        .await;
    assert!(s.is_success(), "{b}");
    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/tools/settings",
            Some(json!({ "allowed_domains": ["127.0.0.1"], "max_calls_per_answer": 5, "timeout_seconds": 10, "max_response_kb": 64 })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (s, _, weather) = h
        .send(admin(
            "POST",
            "/api/v1/admin/tools",
            Some(json!({
                "key": "weather", "name": { "en": "Weather" }, "summary": { "en": "Today's weather" },
                "description": "The weather in a city now.", "method": "GET",
                "url_template": format!("{site}/weather/{{city}}"),
                "parameters": [{ "name": "city", "type": "string", "description": "City name", "required": true }],
                "secret_header": "X-Api-Key", "secret_value": "tool-secret-1", "enabled": true,
                "requires_approval": true,
            })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{weather}");
    assert_eq!(weather["requires_approval"], true);
    let (s, _, b) = h
        .send(as_alice(
            "PUT",
            &format!("{base}/agents/{researcher}"),
            Some(
                json!({ "name": "Researcher", "instructions": "Research.", "role": "Researcher",
                         "capability_keys": ["research.web"], "tool_ids": [id(&weather)] }),
            ),
        ))
        .await;
    assert!(s.is_success(), "{b}");
    let (_, _, gated) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "WEATHER check for the open day" })),
        ))
        .await;
    let gated_id = gated["objective"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(pass().await, 1);
    let (s, _, d) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{gated_id}/confirm"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(run().await, 1);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{gated_id}"), &alice))
        .await;
    assert_eq!(d["tasks"][0]["state"], "waiting", "{d}");
    assert_eq!(d["objective"]["status"], "running");
    assert_eq!(d["can_decide"], true);
    let first = d["approvals"][0].clone();
    assert_eq!(first["status"], "pending", "{d}");
    assert_eq!(first["tool_key"], "weather");
    let (s, _, inbox) = h.send(get(&format!("{base}/approvals"), &alice)).await;
    assert_eq!(s, StatusCode::OK, "{inbox}");
    assert_eq!(inbox["items"][0]["approval"]["id"], first["id"], "{inbox}");
    assert_eq!(
        inbox["items"][0]["objective_id"].as_str(),
        Some(gated_id.as_str())
    );
    assert_eq!(inbox["items"][0]["can_decide"], true);
    assert!(inbox["items"][0]["task_title"].is_string());
    assert_eq!(first["arguments"]["city"], "Dhaka");
    let gated_count = |sql: &'static str| {
        let gated_id = gated_id.clone();
        let owner = h.owner.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .bind(gated_id)
                .fetch_one(&owner)
                .await
                .unwrap_or_else(|e| panic!("{e}"))
        }
    };
    assert_eq!(
        gated_count("SELECT count(*) FROM task_checkpoints WHERE objective_id = $1::uuid").await,
        1
    );
    assert_eq!(
        gated_count("SELECT count(*) FROM tool_calls c JOIN tasks t ON t.id = c.source_id WHERE c.source = 'task' AND t.objective_id = $1::uuid").await,
        0,
        "nothing called before approval"
    );
    assert_eq!(
        gated_count("SELECT count(*) FROM agent_sessions WHERE objective_id = $1::uuid AND state = 'paused' AND end_reason = 'approval'").await,
        1
    );
    assert_eq!(run().await, 0, "waits for a person");
    let decide = |approval: &str, approve: bool| {
        as_alice(
            "POST",
            &format!("{base}/objectives/{gated_id}/approvals/{approval}"),
            Some(json!({ "approve": approve })),
        )
    };
    let first_id = first["id"].as_str().unwrap_or_default().to_owned();
    let (s, _, d) = h.send(decide(&first_id, true)).await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(d["tasks"][0]["state"], "queued");
    let (s, _, b) = h.send(decide(&first_id, false)).await;
    assert_eq!(s, StatusCode::CONFLICT, "{b}");
    // Research goes on and calls the tool; the fact check (the same agent)
    // then asks too.
    let ran = run().await;
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{gated_id}"), &alice))
        .await;
    assert_eq!(ran, 2, "{d}");
    assert_eq!(d["tasks"][0]["state"], "completed", "{d}");
    let research = d["tasks"][0]["output"].as_str().unwrap_or_default();
    assert!(research.contains("temp_c"), "{research}");
    assert_eq!(d["tasks"][1]["state"], "waiting", "{d}");
    assert_eq!(
        gated_count("SELECT count(*) FROM tool_calls c JOIN tasks t ON t.id = c.source_id WHERE c.source = 'task' AND c.status = 'ok' AND t.objective_id = $1::uuid").await,
        1
    );
    let second_id = d["approvals"][1]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let (s, _, _) = h.send(decide(&second_id, false)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(run().await, 2);
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{gated_id}"), &alice))
        .await;
    assert_eq!(d["objective"]["status"], "completed", "{d}");
    let check = d["tasks"][1]["output"].as_str().unwrap_or_default();
    assert!(check.contains("declined"), "{check}");
    assert_eq!(d["approvals"][1]["status"], "rejected");
    assert_eq!(
        d["approvals"][0]["decided_by_name"],
        d["objective"]["started_by_name"]
    );
    assert_eq!(d["can_decide"], false);

    // Run again: the same goal, planned afresh; the old one stays.
    let (s, _, again) = h
        .send(as_alice(
            "POST",
            &format!("{base}/objectives/{oid}/again"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{again}");
    assert_ne!(again["objective"]["id"], json!(oid));
    assert_eq!(again["objective"]["goal"], "Launch an IELTS course");
    assert_eq!(again["objective"]["budget"], 50.0);
    assert_eq!(again["objective"]["status"], "planning");

    // Scheduled goals: checked, started by the worker when due (once per
    // time), as the member who saved the schedule.
    let schedules = format!("{base}/objective-schedules");
    let schedule = |extra: Value| {
        let mut body = json!({ "goal": "Write the weekly enrollment report", "frequency": "daily",
                               "minute": 30, "hour": 9, "timezone": "Asia/Dhaka" });
        if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
            b.extend(e.clone());
        }
        as_alice("POST", &schedules, Some(body))
    };
    let (s, _, b) = h.send(schedule(json!({ "autonomy": 3 }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(b.to_string().contains("budget"), "{b}");
    let (s, _, b) = h.send(schedule(json!({ "timezone": "Mars/Base" }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(b.to_string().contains("timezone"), "{b}");
    let (s, _, sched) = h
        .send(schedule(json!({ "autonomy": 3, "budget": 20 })))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{sched}");
    assert_eq!(sched["can_change"], true);
    assert!(sched["next_run_at"].is_string(), "{sched}");
    let sched_id = id(&sched);
    let fire = || dhabok_api::objective_runner::schedule_pass(&h.pool, 10);
    assert_eq!(fire().await, 0, "not due yet");
    sqlx::query(
        "UPDATE objective_schedules SET next_run_at = now() - interval '1 second' WHERE id = $1::uuid",
    )
    .bind(&sched_id)
    .execute(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(fire().await, 1);
    assert_eq!(fire().await, 0, "once per time");
    let (_, _, list) = h.send(get(&schedules, &alice)).await;
    assert_eq!(list["can_add"], true, "{list}");
    let started = list["schedules"][0]["last_objective_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(!started.is_empty(), "{list}");
    assert_eq!(list["schedules"][0]["last_objective_status"], "planning");
    let from_schedule: Option<Uuid> =
        sqlx::query_scalar("SELECT schedule_id FROM objectives WHERE id = $1::uuid")
            .bind(&started)
            .fetch_one(&h.owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(from_schedule.map(|u| u.to_string()), Some(sched_id.clone()));
    let (_, _, d) = h
        .send(get(&format!("{base}/objectives/{started}"), &alice))
        .await;
    assert_eq!(d["objective"]["autonomy"], 3, "{d}");
    assert_eq!(d["objective"]["budget"], 20.0);
    let (s, _, _) = h
        .send(as_alice("DELETE", &format!("{schedules}/{sched_id}"), None))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, list) = h.send(get(&schedules, &alice)).await;
    assert_eq!(list["schedules"], json!([]), "{list}");

    // Another organization sees nothing.
    let (bob, bob_csrf) = h.signed_in("bob@example.com").await;
    let (_, _, other) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Other" })),
            &bob,
            Some(&bob_csrf),
        ))
        .await;
    let other = id(&other);
    let (s, _, _) = h.send(get(&format!("{base}/objectives/{oid}"), &bob)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let visible: i64 = {
        let mut tx = h.pool.begin().await.unwrap_or_else(|e| panic!("{e}"));
        sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
            .bind(&other)
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM objectives) + (SELECT count(*) FROM tasks)
                  + (SELECT count(*) FROM agent_sessions) + (SELECT count(*) FROM task_events)
                  + (SELECT count(*) FROM approvals) + (SELECT count(*) FROM task_checkpoints)
                  + (SELECT count(*) FROM objective_schedules) + (SELECT count(*) FROM artifacts)
                  + (SELECT count(*) FROM artifact_versions) + (SELECT count(*) FROM agent_memories)
                  + (SELECT count(*) FROM departments) + (SELECT count(*) FROM department_members)",
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
    };
    assert_eq!(visible, 0);
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn departments_build_teams_and_org_charts() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "IELTS School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let base = format!("/api/v1/tenants/{tenant}/workspaces/{ws}");

    // Hidden until staff enable the module.
    let (s, _, _) = h.send(get(&format!("{base}/departments"), &alice)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    for module in ["agents", "workforce"] {
        let (s, _, b) = h
            .send(admin(
                "PUT",
                &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
                None,
            ))
            .await;
        assert!(s.is_success(), "{b}");
    }

    // Staff: the seed templates, and their own.
    let (s, _, list) = h
        .send(admin("GET", "/api/v1/admin/department-templates", None))
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    let seeded = list.as_array().map_or(0, Vec::len);
    assert_eq!(seeded, 10, "{list}");
    let marketing = list
        .as_array()
        .and_then(|l| l.iter().find(|t| t["name"]["en"] == "Marketing"))
        .map(id)
        .unwrap_or_default();
    assert_eq!(list[1]["roles"].as_array().map_or(0, Vec::len), 3, "{list}");
    let template = |caps: Value| {
        json!({ "name": { "en": "Admissions" }, "description": { "en": "Enrolment." },
                "roles": [{ "name": "Admissions Lead", "role": "Lead", "capability_keys": caps }] })
    };
    let (s, _, b) = h
        .send(admin(
            "POST",
            "/api/v1/admin/department-templates",
            Some(template(json!(["nope.nothing"]))),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, t) = h
        .send(admin(
            "POST",
            "/api/v1/admin/department-templates",
            Some(template(json!(["support.answer"]))),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{t}");
    assert_eq!(t["version"], 1);
    let (s, _, t2) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/department-templates/{}", id(&t)),
            Some(json!({ "name": { "en": "Admissions" }, "status": "archived" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{t2}");
    assert_eq!(t2["version"], 2);

    // Organizations see active templates only.
    let (s, _, choices) = h
        .send(get(
            &format!("/api/v1/tenants/{tenant}/department-templates"),
            &alice,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{choices}");
    assert_eq!(choices.as_array().map_or(0, Vec::len), seeded, "{choices}");

    // From a template, with its team: three agents; the first leads.
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{base}/departments"),
            Some(json!({ "name": "Loose", "build_team": true })),
        ))
        .await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "team needs a template: {b}"
    );
    let (s, _, dept) = h
        .send(as_alice(
            "POST",
            &format!("{base}/departments"),
            Some(json!({ "name": "Marketing", "template_id": marketing, "build_team": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{dept}");
    let members = dept["members"].as_array().cloned().unwrap_or_default();
    assert_eq!(members.len(), 3, "{dept}");
    assert!(!dept["description"].as_str().unwrap_or_default().is_empty());
    let lead = members[0]["agent_id"].clone();
    assert_eq!(members[0]["reports_to"], Value::Null);
    assert_eq!(members[1]["reports_to"], lead);
    assert_eq!(members[2]["reports_to"], lead);
    let (_, _, agents) = h.send(get(&format!("{base}/agents"), &alice)).await;
    let count = |a: &Value| a["agents"].as_array().map_or(0, Vec::len);
    assert_eq!(count(&agents), 3, "{agents}");

    // Same name (any case) refused; a second team reuses the agents.
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{base}/departments"),
            Some(json!({ "name": "marketing" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{b}");
    let (s, _, growth) = h
        .send(as_alice(
            "POST",
            &format!("{base}/departments"),
            Some(json!({ "name": "Growth", "template_id": marketing, "build_team": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{growth}");
    let (_, _, agents) = h.send(get(&format!("{base}/agents"), &alice)).await;
    assert_eq!(count(&agents), 3, "reused: {agents}");

    // The org chart: cycles refused; a new lead accepted.
    let dept_id = id(&dept);
    let a = |i: usize| members[i]["agent_id"].clone();
    let (s, _, b) = h
        .send(as_alice(
            "PUT",
            &format!("{base}/departments/{dept_id}/members"),
            Some(json!({ "members": [
                { "agent_id": a(0), "reports_to": a(1) },
                { "agent_id": a(1), "reports_to": a(0) },
            ] })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert!(b.to_string().contains("cycle"), "{b}");
    let (s, _, d) = h
        .send(as_alice(
            "PUT",
            &format!("{base}/departments/{dept_id}/members"),
            Some(json!({ "members": [
                { "agent_id": a(1), "title": "Head of Content" },
                { "agent_id": a(0), "title": "Strategy", "reports_to": a(1) },
            ] })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(d["members"].as_array().map_or(0, Vec::len), 2);
    assert_eq!(d["members"][0]["title"], "Head of Content");

    // Archived, not deleted.
    let (s, _, d) = h
        .send(as_alice(
            "PUT",
            &format!("{base}/departments/{dept_id}"),
            Some(json!({ "name": "Marketing", "status": "archived" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(d["status"], "archived");
    let (_, _, l) = h.send(get(&format!("{base}/departments"), &alice)).await;
    assert_eq!(l["departments"].as_array().map_or(0, Vec::len), 2, "{l}");
    assert_eq!(l["can_build_team"], true);

    // Staff see a count only; another organization sees nothing.
    let (_, _, list) = h
        .send(admin("GET", "/api/v1/admin/department-templates", None))
        .await;
    let used = list
        .as_array()
        .and_then(|l| l.iter().find(|t| t["name"]["en"] == "Marketing"))
        .map(|t| t["department_count"].clone());
    assert_eq!(used, Some(json!(2)), "{list}");
    let (bob, _) = h.signed_in("bob@example.com").await;
    let (s, _, _) = h.send(get(&format!("{base}/departments"), &bob)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Staff limits apply to organizations; staff see numbers, not content.
    let (s, _, limits) = h
        .send(admin("GET", "/api/v1/admin/workforce/settings", None))
        .await;
    assert_eq!(s, StatusCode::OK, "{limits}");
    assert_eq!(limits["max_parallel_tasks_per_org"], 2);
    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/workforce/settings",
            Some(
                json!({ "max_objectives_per_day_per_org": 1, "max_planning_per_org": 3,
                         "max_parallel_tasks_per_org": 0 }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/workforce/settings",
            Some(
                json!({ "max_objectives_per_day_per_org": 1, "max_planning_per_org": 3,
                         "max_parallel_tasks_per_org": 4 }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let goal = || {
        as_alice(
            "POST",
            &format!("{base}/objectives"),
            Some(json!({ "goal": "Plan the spring intake" })),
        )
    };
    let (s, _, b) = h.send(goal()).await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let (s, _, b) = h.send(goal()).await;
    assert_eq!(s, StatusCode::CONFLICT, "{b}");
    assert!(b.to_string().contains("daily_objective_limit"), "{b}");
    let (s, _, rt) = h
        .send(admin("GET", "/api/v1/admin/workforce/runtime", None))
        .await;
    assert_eq!(s, StatusCode::OK, "{rt}");
    assert_eq!(rt["objectives_by_status"]["planning"], 1, "{rt}");
    assert!(rt["top_orgs"][0]["name"].is_string(), "{rt}");
    assert!(
        !rt.to_string().contains("spring intake"),
        "no content: {rt}"
    );
    let (s, _, mem) = h
        .send(admin("GET", "/api/v1/admin/workforce/memory", None))
        .await;
    assert_eq!(s, StatusCode::OK, "{mem}");
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn artifacts_keep_every_version() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "IELTS School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let ws = id(&workspaces[0]);
    let base = format!("/api/v1/tenants/{tenant}/workspaces/{ws}/artifacts");
    let (s, _, _) = h.send(get(&base, &alice)).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "hidden until enabled");
    let (s, _, b) = h
        .send(authed(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/workforce"),
            None,
            &staff,
            Some(&staff_csrf),
        ))
        .await;
    assert!(s.is_success(), "{b}");

    // A text artifact and a change to it; a stale change is refused.
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &base,
            Some(json!({ "name": " ", "body": "x" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, a) = h
        .send(as_alice(
            "POST",
            &base,
            Some(json!({ "name": "Course plan", "category": "plan", "body": "Week 1: listening" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{a}");
    assert_eq!(a["artifact"]["current_version"], 1);
    assert_eq!(a["text"], "Week 1: listening");
    let aid = a["artifact"]["id"].as_str().unwrap_or_default().to_owned();
    let change = |base_version: i32| {
        as_alice(
            "POST",
            &format!("{base}/{aid}/versions"),
            Some(
                json!({ "body": "Week 1: listening\nWeek 2: reading", "note": "Added week 2",
                         "base_version": base_version }),
            ),
        )
    };
    let (s, _, a2) = h.send(change(1)).await;
    assert_eq!(s, StatusCode::CREATED, "{a2}");
    assert_eq!(a2["artifact"]["current_version"], 2);
    assert_eq!(a2["versions"].as_array().map_or(0, Vec::len), 2);
    assert_eq!(a2["versions"][0]["note"], "Added week 2");
    let (s, _, b) = h.send(change(1)).await;
    assert_eq!(s, StatusCode::CONFLICT, "{b}");
    assert!(b.to_string().contains("artifact_changed"), "{b}");

    // The first version is still there, as a download.
    let (s, _, b) = h
        .send(get(&format!("{base}/{aid}/versions/1/file"), &alice))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let res = h
        .app
        .clone()
        .oneshot(get(&format!("{base}/{aid}/versions/1/file"), &alice))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(res.status(), StatusCode::OK);
    let disposition = res
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    assert!(disposition.starts_with("attachment;"), "{disposition}");
    assert!(disposition.contains("Course plan.md"), "{disposition}");
    let body = res
        .into_body()
        .collect()
        .await
        .map(|b| b.to_bytes())
        .unwrap_or_default();
    assert_eq!(&body[..], b"Week 1: listening");

    // An uploaded text file is kept as text; a new version replaces it.
    let (s, _, up) = h
        .send(upload_file(
            &format!("{base}/upload?name=notes.md"),
            b"# Notes",
            &alice,
            &alice_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{up}");
    assert_eq!(up["artifact"]["is_text"], true);
    assert_eq!(up["text"], "# Notes");
    let up_id = up["artifact"]["id"].as_str().unwrap_or_default().to_owned();
    let (s, _, up2) = h
        .send(upload_file(
            &format!("{base}/{up_id}/upload?name=notes.md&note=v2"),
            b"# Notes v2",
            &alice,
            &alice_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{up2}");
    assert_eq!(up2["artifact"]["current_version"], 2);
    let (s, _, b) = h
        .send(upload_file(
            &format!("{base}/upload?name=empty.md"),
            b"",
            &alice,
            &alice_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");

    // Versions can't be changed afterwards.
    let rewrite = sqlx::query("UPDATE artifact_versions SET note = 'x'")
        .execute(&h.owner)
        .await;
    assert!(rewrite.is_err(), "append-only");

    // Archived, not deleted.
    let (s, _, arch) = h
        .send(as_alice(
            "PUT",
            &format!("{base}/{aid}"),
            Some(json!({ "name": "Course plan", "status": "archived" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{arch}");
    let (_, _, list) = h.send(get(&base, &alice)).await;
    assert_eq!(
        list["artifacts"].as_array().map_or(0, Vec::len),
        1,
        "{list}"
    );
    let (_, _, list) = h.send(get(&format!("{base}?archived=true"), &alice)).await;
    assert_eq!(
        list["artifacts"].as_array().map_or(0, Vec::len),
        2,
        "{list}"
    );

    // Another organization's members see nothing.
    let (bob, _) = h.signed_in("bob@example.com").await;
    let (s, _, _) = h.send(get(&format!("{base}/{aid}"), &bob)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    h.drop().await;
}

/// Executor load (workforce Phase 10): many goals at once run to the end,
/// never more tasks of one organization at a time than its limit, every
/// task once.
#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn workforce_executor_load() {
    const GOALS: usize = 12;
    const CAP: i64 = 3;
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Load School" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let base = format!("/api/v1/tenants/{tenant}/workspaces/{}", id(&workspaces[0]));
    for module in ["agents", "workforce"] {
        let (s, _, b) = h
            .send(admin(
                "PUT",
                &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
                None,
            ))
            .await;
        assert!(s.is_success(), "{b}");
    }
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    let (s, _, b) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(json!({
                "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "gpt-5-mini",
                "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
                "max_output_tokens": 4000,
            })),
        ))
        .await;
    assert!(s.is_success(), "{b}");
    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/workforce/settings",
            Some(
                json!({ "max_objectives_per_day_per_org": 100, "max_planning_per_org": 3,
                         "max_parallel_tasks_per_org": CAP }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{base}/agents"),
            Some(
                json!({ "name": "Researcher", "instructions": "Research.", "role": "Researcher",
                         "capability_keys": ["research.web"] }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    // A copywriter too: goals that start by themselves never add members.
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{base}/agents"),
            Some(
                json!({ "name": "Copywriter", "instructions": "Write.", "role": "Copywriter",
                         "capability_keys": ["content.write"] }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let http = ai::azure::http_client(Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e}"));
    let env = dhabok_api::workflow_runner::ToolEnv {
        policy: ai::endpoint::EndpointPolicy::AllowLocalForTests,
        google: ai::google::Endpoints::google(),
        browser: None,
    };

    // Goals that plan and start by themselves (autonomy 3, with a budget).
    let started = std::time::Instant::now();
    let mut ids = Vec::new();
    for i in 0..GOALS {
        let (s, _, o) = h
            .send(as_alice(
                "POST",
                &format!("{base}/objectives"),
                Some(
                    json!({ "goal": format!("Launch an IELTS course {i}"), "autonomy": 3,
                             "budget": 50 }),
                ),
            ))
            .await;
        assert_eq!(s, StatusCode::CREATED, "{o}");
        ids.push(o["objective"]["id"].as_str().unwrap_or_default().to_owned());
        let planned =
            dhabok_api::objective_runner::run_pass(&h.pool, &h.admin_pool, &secrets, &http, 5)
                .await;
        assert_eq!(planned, 1);
    }
    let planned_in = started.elapsed();

    // The executor: 8 slots for the whole platform, CAP per organization.
    let started = std::time::Instant::now();
    let mut ran = 0;
    for _ in 0..50 {
        let n = dhabok_api::task_runner::run_pass(
            &h.pool,
            &h.admin_pool,
            &secrets,
            &http,
            &env,
            8,
            100,
        )
        .await;
        if n == 0 {
            break;
        }
        ran += n;
    }
    let ran_in = started.elapsed();
    let tasks: i64 = sqlx::query_scalar("SELECT count(*) FROM tasks WHERE tenant_id = $1::uuid")
        .bind(&tenant)
        .fetch_one(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        i64::try_from(ran).unwrap_or_default(),
        tasks,
        "every task ran once"
    );
    for oid in &ids {
        let (_, _, d) = h
            .send(get(&format!("{base}/objectives/{oid}"), &alice))
            .await;
        assert_eq!(d["objective"]["status"], "completed", "{d}");
    }
    // Never more than CAP sessions of the organization at the same time.
    let most: i64 = sqlx::query_scalar(
        "SELECT coalesce(max(n), 0) FROM (
            SELECT (SELECT count(*) FROM agent_sessions o
                     WHERE o.tenant_id = s.tenant_id AND o.started_at <= s.started_at
                       AND coalesce(o.ended_at, 'infinity') > s.started_at) AS n
              FROM agent_sessions s WHERE s.tenant_id = $1::uuid) x",
    )
    .bind(&tenant)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(most <= CAP, "{most} sessions at once");
    let tries: i64 =
        sqlx::query_scalar("SELECT count(*) FROM agent_sessions WHERE tenant_id = $1::uuid")
            .bind(&tenant)
            .fetch_one(&h.owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(tries, tasks, "no task ran twice");
    println!(
        "executor load: {GOALS} goals planned in {planned_in:?}; {tasks} tasks in {ran_in:?} \
         ({:.1} tasks/s); at most {most} at once (limit {CAP})",
        tasks as f64 / ran_in.as_secs_f64()
    );
    h.drop().await;
}

// ---------- signing in with Google ----------

/// Starts signing in with Google; returns (state, nonce, browser cookie).
async fn google_start(h: &Harness, next: &str) -> (String, String, String) {
    let path = format!(
        "/api/v1/auth/google/start?next={}&locale=bn-BD",
        url::form_urlencoded::byte_serialize(next.as_bytes()).collect::<String>()
    );
    let (s, headers, _) = h
        .send(Request::get(&path).body(Body::empty()).unwrap_or_default())
        .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let to = headers
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let url = url::Url::parse(to).unwrap_or_else(|e| panic!("{e}: {to}"));
    assert!(
        url.as_str()
            .starts_with(&format!("{}/auth?", h.google_base))
    );
    let param = |k: &str| {
        url.query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    assert_eq!(param("scope"), "openid email profile");
    assert!(
        param("redirect_uri").ends_with("/api/v1/auth/google/callback"),
        "{to}"
    );
    let bind = cookie_value(&headers, "dhabok_google_sign_in")
        .unwrap_or_else(|| panic!("no browser cookie"));
    (param("state"), param("nonce"), bind)
}

/// Google's reply: who signed in. Returns (where to, session cookie).
async fn google_finish(
    h: &Harness,
    state: &str,
    bind: Option<&str>,
    claims: &Value,
) -> (String, Option<String>) {
    use base64::Engine as _;
    let code = format!(
        "si.{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let path = format!("/api/v1/auth/google/callback?code={code}&state={state}");
    let mut req = Request::get(&path);
    if let Some(b) = bind {
        req = req.header(header::COOKIE, format!("dhabok_google_sign_in={b}"));
    }
    let (s, headers, _) = h.send(req.body(Body::empty()).unwrap_or_default()).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let to = headers
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    (
        to,
        cookie_value(&headers, "dhabok_session").filter(|c| !c.is_empty()),
    )
}

fn google_claims(nonce: &str, sub: &str, email: &str) -> Value {
    json!({
        "iss": "https://accounts.google.com", "aud": "cid.apps", "nonce": nonce,
        "sub": sub, "email": email, "email_verified": true, "name": "Gina Google",
    })
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn people_sign_in_with_google() {
    let h = Harness::new().await;
    let site = || async {
        h.send(
            Request::get("/api/v1/site")
                .body(Body::empty())
                .unwrap_or_default(),
        )
        .await
        .2
    };
    assert_eq!(site().await["google_sign_in"], false);
    // Switched off: straight back to the sign-in page.
    let (s, headers, _) = h
        .send(
            Request::get("/api/v1/auth/google/start?next=/orgs")
                .body(Body::empty())
                .unwrap_or_default(),
        )
        .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(
        headers.get(header::LOCATION).and_then(|v| v.to_str().ok()),
        Some(format!("{ORIGIN}/sign-in?google=unavailable&next=%2Forgs").as_str())
    );

    // Staff switch signing in on (organizations connecting stays off).
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let (s, _, b) = h
        .send(authed(
            "PUT",
            "/api/v1/admin/connectors/google",
            Some(json!({ "client_id": "cid.apps", "client_secret": "gsecret",
                         "enabled": false, "sign_in_enabled": true })),
            &staff,
            Some(&staff_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["sign_in_enabled"], true);
    assert!(
        b["sign_in_redirect_uri"]
            .as_str()
            .unwrap_or_default()
            .ends_with("/api/v1/auth/google/callback")
    );
    assert_eq!(site().await["google_sign_in"], true);

    // A new person: an account is made, verified, in the language they used.
    let (state, nonce, bind) = google_start(&h, "/orgs?welcome=1").await;
    // Another browser can't finish it.
    let (to, session) = google_finish(
        &h,
        &state,
        None,
        &google_claims(&nonce, "g-1", "gina@example.com"),
    )
    .await;
    assert!(
        to.starts_with(&format!("{ORIGIN}/sign-in?google=failed")),
        "{to}"
    );
    assert!(session.is_none());
    // Nor can a reply carrying another nonce.
    let (to, _) = google_finish(
        &h,
        &state,
        Some(&bind),
        &google_claims("other", "g-1", "gina@example.com"),
    )
    .await;
    assert!(to.contains("google=failed"), "{to}");
    let (to, session) = google_finish(
        &h,
        &state,
        Some(&bind),
        &google_claims(&nonce, "g-1", "gina@example.com"),
    )
    .await;
    assert_eq!(to, format!("{ORIGIN}/orgs?welcome=1"));
    let gina = session.unwrap_or_else(|| panic!("no session"));
    let (s, _, me) = h.send(get("/api/v1/auth/session", &gina)).await;
    assert_eq!(s, StatusCode::OK, "{me}");
    assert_eq!(me["user"]["email"], "gina@example.com");
    assert_eq!(me["user"]["display_name"], "Gina Google");
    assert_eq!(me["user"]["locale"], "bn-BD");
    assert_eq!(me["user"]["email_verified"], true);
    let gina_id = me["user"]["id"].clone();
    // She has no password to sign in with.
    let (s, _, _) = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "gina@example.com", "password": PASSWORD }),
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Next time, the same Google account finds the same person, even after
    // the Gmail address changed.
    let (state, nonce, bind) = google_start(&h, "/orgs").await;
    let (_, session) = google_finish(
        &h,
        &state,
        Some(&bind),
        &google_claims(&nonce, "g-1", "gina.new@example.com"),
    )
    .await;
    let (_, _, me) = h
        .send(get("/api/v1/auth/session", &session.unwrap_or_default()))
        .await;
    assert_eq!(me["user"]["id"], gina_id);

    // Someone with a verified account: Google is linked, the password still works.
    let (alice, _) = h.signed_in("alice@example.com").await;
    let (_, _, alice_me) = h.send(get("/api/v1/auth/session", &alice)).await;
    let (state, nonce, bind) = google_start(&h, "/orgs").await;
    let (_, session) = google_finish(
        &h,
        &state,
        Some(&bind),
        &google_claims(&nonce, "g-2", "alice@example.com"),
    )
    .await;
    let (_, _, me) = h
        .send(get("/api/v1/auth/session", &session.unwrap_or_default()))
        .await;
    assert_eq!(me["user"]["id"], alice_me["user"]["id"]);
    let (s, _, _) = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "alice@example.com", "password": PASSWORD }),
        )
        .await;
    assert_eq!(s, StatusCode::OK);

    // An account nobody verified: the owner of the address takes it over,
    // and the password whoever made it set no longer works.
    let (s, _, _) = h
        .post("/api/v1/auth/sign-up", sign_up_body("victim@example.com"))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let (state, nonce, bind) = google_start(&h, "/orgs").await;
    let (_, session) = google_finish(
        &h,
        &state,
        Some(&bind),
        &google_claims(&nonce, "g-3", "victim@example.com"),
    )
    .await;
    assert!(session.is_some());
    let (s, _, _) = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "victim@example.com", "password": PASSWORD }),
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Saying no at Google.
    let (state, _, bind) = google_start(&h, "/orgs").await;
    let (s, headers, _) = h
        .send(
            Request::get(format!(
                "/api/v1/auth/google/callback?error=access_denied&state={state}"
            ))
            .header(header::COOKIE, format!("dhabok_google_sign_in={bind}"))
            .body(Body::empty())
            .unwrap_or_default(),
        )
        .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(
        headers
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|l| l.contains("google=denied"))
    );

    // Invitation-only: no new accounts, but existing people still get in.
    let (s, _, _) = h
        .send(authed(
            "PUT",
            "/api/v1/admin/settings/sign-up",
            Some(json!({ "mode": "invite_only" })),
            &staff,
            Some(&staff_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (state, nonce, bind) = google_start(&h, "/orgs").await;
    let (to, session) = google_finish(
        &h,
        &state,
        Some(&bind),
        &google_claims(&nonce, "g-9", "stranger@example.com"),
    )
    .await;
    assert!(to.contains("google=closed"), "{to}");
    assert!(session.is_none());
    let (state, nonce, bind) = google_start(&h, "/orgs").await;
    let (_, session) = google_finish(
        &h,
        &state,
        Some(&bind),
        &google_claims(&nonce, "g-1", "gina@example.com"),
    )
    .await;
    assert!(session.is_some());

    // A disabled account can't.
    sqlx::query("UPDATE users SET status = 'disabled' WHERE email = 'alice@example.com'")
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (state, nonce, bind) = google_start(&h, "/orgs").await;
    let (to, session) = google_finish(
        &h,
        &state,
        Some(&bind),
        &google_claims(&nonce, "g-2", "alice@example.com"),
    )
    .await;
    assert!(to.contains("google=failed"), "{to}");
    assert!(session.is_none());

    // Signing in through Google is recorded.
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM security_events WHERE action IN ('auth.google_sign_in', 'auth.google_linked')",
    )
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(events >= 6, "{events}");
    h.drop().await;
}

// ---------- signing in with an emailed code ----------

impl Harness {
    /// Sends due emails; returns the 6-digit code in the last one to `to`.
    async fn last_code_to(&self, to: &str) -> Option<String> {
        identity::email::process_due(&self.pool, &self.mail, 50)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let mails = self.mail.0.lock().map(|v| v.clone()).unwrap_or_default();
        let six = |m: &OutgoingMail| {
            m.text_body
                .split_whitespace()
                .find(|w| w.len() == 6 && w.chars().all(|c| c.is_ascii_digit()))
                .map(str::to_owned)
        };
        mails.iter().rev().filter(|m| m.to == to).find_map(six)
    }

    async fn code_sign_in(&self, email: &str, code: &str) -> (StatusCode, Option<String>, Value) {
        let (s, headers, body) = self
            .post(
                "/api/v1/auth/email-code/sign-in",
                json!({ "email": email, "code": code }),
            )
            .await;
        (s, cookie_value(&headers, "dhabok_session"), body)
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn people_sign_in_with_an_emailed_code() {
    let h = Harness::new().await;
    let ask = |email: &str| {
        h.post(
            "/api/v1/auth/email-code",
            json!({ "email": email, "locale": "bn-BD" }),
        )
    };
    // Off until staff switch it on.
    let (s, _, _) = ask("new@example.com").await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let set_sign_up = |mode: &'static str, email_code: bool| {
        authed(
            "PUT",
            "/api/v1/admin/settings/sign-up",
            Some(json!({ "mode": mode, "email_code": email_code })),
            &staff,
            Some(&staff_csrf),
        )
    };
    let (s, _, b) = h.send(set_sign_up("open", true)).await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{b}");
    let (_, _, settings) = h.send(get("/api/v1/admin/settings", &staff)).await;
    assert_eq!(settings["sign_up"]["email_code"], true);

    // A new person: the code makes a verified account in their language.
    let (s, _, _) = ask("new@example.com").await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let code = h
        .last_code_to("new@example.com")
        .await
        .unwrap_or_else(|| panic!("no code"));
    let wrong = if code == "000000" { "111111" } else { "000000" };
    let (s, session, _) = h.code_sign_in("new@example.com", wrong).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(session.is_none());
    let (s, session, body) = h.code_sign_in("new@example.com", &code).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["user"]["email_verified"], true);
    assert_eq!(body["user"]["locale"], "bn-BD");
    assert_eq!(body["user"]["display_name"], "new");
    assert_eq!(body["mfa_required"], false);
    let (s, _, _) = h
        .send(get("/api/v1/tenants", &session.unwrap_or_default()))
        .await;
    assert_eq!(s, StatusCode::OK);
    // A code works once.
    let (s, _, _) = h.code_sign_in("new@example.com", &code).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Five wrong tries spend a code, even the right one after (another
    // address: each address has its own limit on checks).
    ask("spent@example.com").await;
    let code = h
        .last_code_to("spent@example.com")
        .await
        .unwrap_or_default();
    let wrong = if code == "000000" { "111111" } else { "000000" };
    for _ in 0..5 {
        let (s, _, _) = h.code_sign_in("spent@example.com", wrong).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }
    let (s, _, _) = h.code_sign_in("spent@example.com", &code).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Only the newest code works.
    ask("newest@example.com").await;
    let first = h
        .last_code_to("newest@example.com")
        .await
        .unwrap_or_default();
    ask("newest@example.com").await;
    let second = h
        .last_code_to("newest@example.com")
        .await
        .unwrap_or_default();
    if first != second {
        let (s, _, _) = h.code_sign_in("newest@example.com", &first).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }
    let (s, _, _) = h.code_sign_in("newest@example.com", &second).await;
    assert_eq!(s, StatusCode::OK);

    // A verified account keeps its password.
    h.signed_in("alice@example.com").await;
    ask("alice@example.com").await;
    let code = h
        .last_code_to("alice@example.com")
        .await
        .unwrap_or_default();
    let (s, _, _) = h.code_sign_in("alice@example.com", &code).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "alice@example.com", "password": PASSWORD }),
        )
        .await;
    assert_eq!(s, StatusCode::OK);

    // An account nobody verified: the inbox owner takes it over.
    h.post("/api/v1/auth/sign-up", sign_up_body("victim@example.com"))
        .await;
    ask("victim@example.com").await;
    let code = h
        .last_code_to("victim@example.com")
        .await
        .unwrap_or_default();
    let (s, _, _) = h.code_sign_in("victim@example.com", &code).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "victim@example.com", "password": PASSWORD }),
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // Invitation-only: no code for a stranger, the same answer as for anyone.
    let (s, _, _) = h.send(set_sign_up("invite_only", true)).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = ask("stranger@example.com").await;
    assert_eq!(s, StatusCode::ACCEPTED);
    assert!(h.last_code_to("stranger@example.com").await.is_none());
    // Changing the sign-up mode alone keeps codes on.
    let (s, _, _) = h
        .send(authed(
            "PUT",
            "/api/v1/admin/settings/sign-up",
            Some(json!({ "mode": "open" })),
            &staff,
            Some(&staff_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, site) = h
        .send(
            Request::get("/api/v1/site")
                .body(Body::empty())
                .unwrap_or_default(),
        )
        .await;
    assert_eq!(site["email_code"], true);

    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM security_events WHERE action = 'auth.email_code_sign_in' AND outcome = 'success'",
    )
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(events, 4, "new, newest, alice, victim");
    h.drop().await;
}

// ---------- two-step verification for everyone ----------

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn customers_with_two_step_must_pass_it() {
    let h = Harness::new().await;
    let (session, csrf) = h.signed_in("rahim@example.com").await;
    let (s, _, me) = h.send(get("/api/v1/auth/session", &session)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(me["mfa_required"], false);
    let (secret, recovery) = h.enroll(&session, &csrf).await;
    // The session that set it up is verified.
    let (s, _, _) = h.send(get("/api/v1/tenants", &session)).await;
    assert_eq!(s, StatusCode::OK);

    // A new sign-in must pass two-step before anything else.
    let (s, headers, body) = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "rahim@example.com", "password": PASSWORD }),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["mfa_required"], true);
    let fresh = cookie_value(&headers, "dhabok_session").unwrap_or_default();
    let fresh_csrf = body["csrf_token"].as_str().unwrap_or_default().to_owned();
    let (s, _, err) = h.send(get("/api/v1/tenants", &fresh)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(err["error"]["code"], "mfa_required");
    let (s, _, me) = h.send(get("/api/v1/auth/session", &fresh)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(me["mfa_required"], true);
    let (s, _, _) = h
        .send(authed(
            "POST",
            "/api/v1/auth/mfa/verify",
            Some(json!({ "code": totp(&secret, 1) })),
            &fresh,
            Some(&fresh_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = h.send(get("/api/v1/tenants", &fresh)).await;
    assert_eq!(s, StatusCode::OK);
    let (_, _, me) = h.send(get("/api/v1/auth/session", &fresh)).await;
    assert_eq!(me["mfa_required"], false);

    // Turning it off needs a valid code; then sign-ins go straight in.
    let (s, _, _) = h
        .send(authed(
            "POST",
            "/api/v1/auth/mfa/disable",
            Some(json!({ "code": "000000" })),
            &fresh,
            Some(&fresh_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, b) = h
        .send(authed(
            "POST",
            "/api/v1/auth/mfa/disable",
            Some(json!({ "code": recovery[0] })),
            &fresh,
            Some(&fresh_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{b}");
    let (_, _, status) = h.send(get("/api/v1/auth/mfa", &fresh)).await;
    assert_eq!(status["enrolled"], false);
    let (_, _, body) = h
        .post(
            "/api/v1/auth/sign-in",
            json!({ "email": "rahim@example.com", "password": PASSWORD }),
        )
        .await;
    assert_eq!(body["mfa_required"], false);
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn visitors_chat_on_the_business_website() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Nusrat's Shop" })),
        ))
        .await;
    let tenant = id(&org);
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let base = format!("/api/v1/tenants/{tenant}/workspaces/{}", id(&workspaces[0]));
    let (s, _, b) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/agents"),
            None,
        ))
        .await;
    assert!(s.is_success(), "{b}");
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    let (s, _, b) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(json!({
                "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "gpt-5-mini",
                "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
                "max_output_tokens": 4000,
            })),
        ))
        .await;
    assert!(s.is_success(), "{b}");
    let (s, _, agent) = h
        .send(as_alice(
            "POST",
            &format!("{base}/agents"),
            Some(json!({ "name": "Helper", "instructions": "Help shop customers." })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{agent}");

    // Setting up a chat box: the sites are checked.
    let widget = |origins: Value, cap: f64| {
        json!({ "agent_id": id(&agent), "name": "Shop help", "greeting": "Hi! Ask about orders.",
                 "allowed_origins": origins, "daily_credit_cap": cap })
    };
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{base}/chat-widgets"),
            Some(widget(json!(["http://shop.example.com"]), 50.0)),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, w) = h
        .send(as_alice(
            "POST",
            &format!("{base}/chat-widgets"),
            Some(widget(json!(["https://Shop.Example.com/"]), 50.0)),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{w}");
    assert_eq!(w["allowed_origins"], json!(["https://shop.example.com"]));
    let key = w["public_key"].as_str().unwrap_or_default().to_owned();
    assert_eq!(key.len(), 43);

    // Visitors: no sign-in, a token per conversation.
    let public = |method: &str, path: &str, token: Option<&str>, body: Option<Value>| {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("origin", ORIGIN)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(t) = token {
            req = req.header("x-visitor-token", t);
        }
        req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap_or_default()
    };
    let (s, _, p) = h
        .send(public(
            "GET",
            &format!("/api/v1/public/chat/{key}"),
            None,
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{p}");
    assert_eq!(p["greeting"], "Hi! Ask about orders.");
    assert_eq!(p["allowed_origins"], json!(["https://shop.example.com"]));
    let (s, _, _) = h
        .send(public(
            "GET",
            "/api/v1/public/chat/not-a-real-key-at-all-xx",
            None,
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, v) = h
        .send(public(
            "POST",
            &format!("/api/v1/public/chat/{key}/conversations"),
            None,
            Some(json!({ "name": "Rina", "page_url": "https://shop.example.com/cart" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let conv = v["conversation_id"].as_str().unwrap_or_default().to_owned();
    let token = v["token"].as_str().unwrap_or_default().to_owned();
    let path = format!("/api/v1/public/chat/{key}/conversations/{conv}");
    let (s, _, _) = h.send(public("GET", &path, None, None)).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "the token is needed");
    let (s, _, _) = h
        .send(public("GET", &path, Some(&"x".repeat(43)), None))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "and must match");
    let say = |text: &str| {
        public(
            "POST",
            &format!("{path}/messages"),
            Some(&token),
            Some(json!({ "body": text })),
        )
    };
    let (s, _, t) = h.send(say("When does my order come?")).await;
    assert_eq!(s, StatusCode::OK, "{t}");
    assert_eq!(t["status"], "open");
    assert_eq!(t["messages"][1]["author"], "agent", "{t}");
    assert!(
        t["messages"][1]["body"]
            .as_str()
            .is_some_and(|b| b.contains("WHEN DOES MY ORDER COME?")),
        "{t}"
    );
    let (s, _, _) = h.send(say("  ")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    // Usage is charged to the organization, as the chat box's.
    let charged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai_usage WHERE purpose = 'widget' AND source_id = $1::uuid",
    )
    .bind(&conv)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(charged, 1);

    // The member hands over when it can't help; a person answers in the
    // inbox and the member stays quiet until handed back.
    let (_, _, t) = h.send(say("Refund please [PERSON]")).await;
    assert_eq!(t["status"], "needs_person", "{t}");
    let (_, _, inbox) = h
        .send(get(&format!("{base}/visitor-conversations"), &alice))
        .await;
    assert_eq!(
        inbox["conversations"][0]["status"], "needs_person",
        "{inbox}"
    );
    assert_eq!(inbox["conversations"][0]["visitor_name"], "Rina");
    let (s, _, b) = h
        .send(get(
            &format!("{base}/visitor-conversations?status=bogus"),
            &alice,
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let inbox_path = format!("{base}/visitor-conversations/{conv}");
    let (s, _, c) = h
        .send(as_alice(
            "POST",
            &format!("{inbox_path}/reply"),
            Some(json!({ "body": "Hi Rina, I'll refund it today." })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["mine"], true);
    assert_eq!(c["item"]["status"], "open");
    let (_, _, t) = h.send(say("Thanks!")).await;
    let n = t["messages"].as_array().map_or(0, Vec::len);
    assert_eq!(
        t["messages"][n - 1]["author"],
        "visitor",
        "no member answer: {t}"
    );
    assert_eq!(t["messages"][n - 2]["author"], "person", "{t}");
    assert_eq!(t["with_person"], true);
    assert!(
        t["messages"][n - 2]["author_name"].is_null(),
        "names stay private"
    );
    let (s, _, c) = h
        .send(as_alice("POST", &format!("{inbox_path}/hand_back"), None))
        .await;
    assert_eq!(s, StatusCode::OK, "{c}");
    let (_, _, t) = h.send(say("One more thing")).await;
    let n = t["messages"].as_array().map_or(0, Vec::len);
    assert_eq!(t["messages"][n - 1]["author"], "agent", "{t}");
    let (s, _, c) = h
        .send(as_alice("POST", &format!("{inbox_path}/solve"), None))
        .await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["item"]["status"], "solved");

    // Others can't see the inbox; a turned-off chat box is gone for visitors.
    let (mallory, _) = h.signed_in("mallory@example.com").await;
    let (s, _, _) = h
        .send(get(&format!("{base}/visitor-conversations"), &mallory))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let mut off = widget(json!(["https://shop.example.com"]), 50.0);
    off["enabled"] = json!(false);
    let (s, _, b) = h
        .send(as_alice(
            "PUT",
            &format!("{base}/chat-widgets/{}", id(&w)),
            Some(off),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (s, _, _) = h.send(say("Hello?")).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // The daily cap: once reached, messages wait for a person.
    let (_, _, w2) = h
        .send(as_alice(
            "POST",
            &format!("{base}/chat-widgets"),
            Some(widget(json!([]), 0.0001)),
        ))
        .await;
    let key2 = w2["public_key"].as_str().unwrap_or_default().to_owned();
    let (_, _, v2) = h
        .send(public(
            "POST",
            &format!("/api/v1/public/chat/{key2}/conversations"),
            None,
            Some(json!({})),
        ))
        .await;
    let path2 = format!(
        "/api/v1/public/chat/{key2}/conversations/{}/messages",
        v2["conversation_id"].as_str().unwrap_or_default()
    );
    let token2 = v2["token"].as_str().unwrap_or_default().to_owned();
    let say2 = || public("POST", &path2, Some(&token2), Some(json!({ "body": "Hi" })));
    let (s, _, _) = h.send(say2()).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, b) = h.send(say2()).await;
    assert_eq!(s, StatusCode::CONFLICT, "{b}");
    assert!(b.to_string().contains("daily_cap_reached"), "{b}");
    let actions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE tenant_id = $1::uuid
            AND action IN ('chat_widget.created', 'visitor_conversation.replied',
                           'visitor_conversation.handed_back', 'visitor_conversation.solved')",
    )
    .bind(&tenant)
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(actions, 5);

    // The owner was told each time a visitor waited for a person; nobody else was.
    let (s, _, list) = h.send(get("/api/v1/notifications", &alice)).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    let waiting = list["items"].as_array().map_or(0, |l| {
        l.iter().filter(|n| n["kind"] == "visitor_waiting").count()
    });
    assert!(waiting >= 2, "{list}");
    assert!(list["unread"].as_i64().unwrap_or(0) >= 2, "{list}");
    assert!(
        list["items"][0]["link"]
            .as_str()
            .is_some_and(|l| l.contains("/customer-chat/"))
    );
    let (_, _, staff_list) = h.send(get("/api/v1/notifications", &staff)).await;
    assert_eq!(
        staff_list["unread"], 0,
        "only the organization's owners: {staff_list}"
    );
    let first = list["items"][0]["id"].clone();
    let (s, _, _) = h
        .send(as_alice(
            "POST",
            "/api/v1/notifications/read",
            Some(json!({ "ids": [first] })),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = h
        .send(as_alice(
            "POST",
            "/api/v1/notifications/read",
            Some(json!({})),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, list) = h.send(get("/api/v1/notifications?limit=0", &alice)).await;
    assert_eq!(
        (
            list["unread"].as_i64(),
            list["items"].as_array().map(Vec::len)
        ),
        (Some(0), Some(0))
    );

    // Unread ones are emailed after two minutes, unless email is off.
    let (_, _, on) = h.send(get("/api/v1/notifications/settings", &alice)).await;
    assert_eq!(on["email"], true);
    sqlx::query(
        "UPDATE notifications SET read_at = NULL, created_at = now() - interval '5 minutes'",
    )
    .execute(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    let sent = tenancy::notifications::email_unread(&h.owner, "https://dhabok.example")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(sent >= 2, "{sent}");
    let (s, _, off) = h
        .send(as_alice(
            "PUT",
            "/api/v1/notifications/settings",
            Some(json!({ "email": false })),
        ))
        .await;
    assert_eq!((s, off["email"].as_bool()), (StatusCode::OK, Some(false)));
    sqlx::query("UPDATE notifications SET emailed_at = NULL")
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let sent = tenancy::notifications::email_unread(&h.owner, "https://dhabok.example")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(sent, 0, "email switched off");
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn help_page_and_contact_form() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let anonymous = |method: &str, path: &str, body: Option<Value>| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("origin", ORIGIN)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap_or_default()
    };

    // Default questions in both languages, for anyone.
    let (s, _, help) = h.send(anonymous("GET", "/api/v1/help", None)).await;
    assert_eq!(s, StatusCode::OK, "{help}");
    assert!(
        help["faq"].as_array().is_some_and(|f| f.len() >= 5),
        "{help}"
    );
    assert!(help["faq"][0]["question"]["bn-BD"].is_string());
    assert!(help["chat_key"].is_null());

    // Staff change them; bad input is refused.
    let mut changed = help.clone();
    changed["contact_email"] = json!("not-an-email");
    let (s, _, b) = h
        .send(admin("PUT", "/api/v1/admin/help", Some(changed.clone())))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    changed["contact_email"] = json!("help@dhabok.example");
    changed["chat_key"] = json!("k".repeat(43));
    let (s, _, b) = h
        .send(admin("PUT", "/api/v1/admin/help", Some(changed)))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (_, _, help) = h.send(anonymous("GET", "/api/v1/help", None)).await;
    assert_eq!(help["contact_email"], "help@dhabok.example");
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (s, _, _) = h
        .send(authed(
            "PUT",
            "/api/v1/admin/help",
            Some(help.clone()),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "customers can't");

    // The contact form: checked, kept for staff, signed-in senders linked.
    let message = |email: &str| json!({ "name": "Karim", "email": email, "topic": "billing", "message": "My payment failed." });
    let (s, _, b) = h
        .send(anonymous(
            "POST",
            "/api/v1/help/contact",
            Some(message("nope")),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, b) = h
        .send(anonymous(
            "POST",
            "/api/v1/help/contact",
            Some(message("karim@example.com")),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{b}");
    let (s, _, b) = h
        .send(authed(
            "POST",
            "/api/v1/help/contact",
            Some(message("alice@example.com")),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{b}");
    let (s, _, list) = h
        .send(admin("GET", "/api/v1/admin/support-requests", None))
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list.as_array().map_or(0, Vec::len), 2, "{list}");
    assert!(
        list.as_array()
            .is_some_and(|l| l.iter().any(|r| r["user_id"].is_string())),
        "{list}"
    );
    let first = list[0]["id"].as_str().unwrap_or_default().to_owned();
    let (s, _, _) = h
        .send(admin(
            "POST",
            &format!("/api/v1/admin/support-requests/{first}/handled"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, list) = h
        .send(admin("GET", "/api/v1/admin/support-requests", None))
        .await;
    assert_eq!(list[1]["status"], "handled", "open ones first: {list}");
    let (s, _, _) = h
        .send(authed(
            "GET",
            "/api/v1/admin/support-requests",
            None,
            &alice,
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Growth counts for staff: the two accounts made in this test.
    let (s, _, g) = h
        .send(admin(
            "GET",
            "/api/v1/admin/monitoring/growth?days=30",
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{g}");
    assert_eq!(
        (g["days"].as_i64(), g["signed_up"].as_i64()),
        (Some(30), Some(2)),
        "{g}"
    );
    assert_eq!(g["verified"], 2, "{g}");
    assert!(g["median_minutes_to_first_result"].is_null(), "{g}");
    let (s, _, _) = h
        .send(authed(
            "GET",
            "/api/v1/admin/monitoring/growth",
            None,
            &alice,
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

/// A stand-in for Azure Speech: listening answers "Heard <language>",
/// speaking answers fake MP3 bytes naming the voice. Both check the key.
async fn fake_speech() -> String {
    use axum::extract::Query;
    use axum::response::IntoResponse as _;
    use axum::routing::post as axum_post;
    fn key_ok(headers: &HeaderMap) -> bool {
        headers
            .get("Ocp-Apim-Subscription-Key")
            .and_then(|v| v.to_str().ok())
            == Some(FAKE_AZURE_KEY)
    }
    async fn listen(
        headers: HeaderMap,
        Query(q): Query<HashMap<String, String>>,
        body: axum::body::Bytes,
    ) -> axum::response::Response {
        if !key_ok(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        assert!(
            headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with("audio/wav")),
        );
        assert_eq!(&body[0..4], b"RIFF");
        let language = q.get("language").cloned().unwrap_or_default();
        axum::Json(
            json!({ "RecognitionStatus": "Success", "DisplayText": format!("Heard {language}") }),
        )
        .into_response()
    }
    async fn speak(headers: HeaderMap, body: String) -> axum::response::Response {
        if !key_ok(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        assert!(body.starts_with("<speak"), "{body}");
        let voice = body
            .split("name='")
            .nth(1)
            .and_then(|r| r.split('\'').next())
            .unwrap_or_default()
            .to_owned();
        (
            [(header::CONTENT_TYPE, "audio/mpeg")],
            format!("ID3 {voice}"),
        )
            .into_response()
    }
    let app = axum::Router::new()
        .route(
            "/speech/recognition/conversation/cognitiveservices/v1",
            axum_post(listen),
        )
        .route("/cognitiveservices/v1", axum_post(speak));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

/// `seconds` of silence as 16 kHz, 16-bit, mono WAV.
fn test_wav(seconds: u32) -> Vec<u8> {
    let data = seconds * 32_000;
    let mut w = Vec::new();
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&16_000u32.to_le_bytes());
    w.extend_from_slice(&32_000u32.to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    w.resize(44 + data as usize, 0);
    w
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn people_speak_to_dhabok_and_hear_answers() {
    let h = Harness::new().await;
    let endpoint = fake_speech().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (_, _, org) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Shop" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    let tenant = id(&org);
    let voice = format!("/api/v1/tenants/{tenant}/voice");
    let listen = |path: &str, wav: Vec<u8>, session: &str, csrf: &str| {
        Request::builder()
            .method("POST")
            .uri(path)
            .header("origin", ORIGIN)
            .header(header::COOKIE, format!("dhabok_session={session}"))
            .header("x-csrf-token", csrf)
            .header(header::CONTENT_TYPE, "audio/wav")
            .body(Body::from(wav))
            .unwrap_or_default()
    };

    // Nothing set up yet.
    let (s, _, status) = h.send(get(&voice, &alice)).await;
    assert_eq!(s, StatusCode::OK, "{status}");
    assert_eq!(
        status,
        json!({ "listen": false, "speak": false, "max_seconds": 30 })
    );
    let (s, _, body) = h
        .send(listen(
            &format!("{voice}/transcribe?language=bn"),
            test_wav(2),
            &alice,
            &alice_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "voice_not_set_up");

    // Staff add an Azure Speech resource: speech addresses only, no API version.
    let (s, _, body) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_speech", "name": "Speech", "endpoint": "https://acme.openai.azure.com", "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_speech", "name": "Speech", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{provider}");
    let model = |deployment: &str, kind: &str, price: &str, default: bool| {
        json!({
            "provider_id": id(&provider), "deployment": deployment, "name": deployment,
            "kind": kind, "enabled": true, "is_default": default,
            "input_price": price, "output_price": "0", "max_output_tokens": 16,
        })
    };
    // A speech resource can't answer chat.
    let (s, _, body) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(model("gpt", "chat", "1", false)),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["error"]["details"]["fields"][0]["code"],
        "provider_kind"
    );
    let mut models = HashMap::new();
    for (deployment, kind, price, default) in [
        ("en-US", "speech_to_text", "277.78", true),
        ("bn-IN", "speech_to_text", "277.78", false),
        ("en-US-AvaNeural", "text_to_speech", "16", true),
        ("bn-BD-NabanitaNeural", "text_to_speech", "16", false),
    ] {
        let (s, _, m) = h
            .send(admin(
                "POST",
                "/api/v1/admin/ai/models",
                Some(model(deployment, kind, price, default)),
            ))
            .await;
        assert_eq!(s, StatusCode::CREATED, "{m}");
        models.insert(deployment, id(&m));
    }
    let (_, _, status) = h.send(get(&voice, &alice)).await;
    assert_eq!(
        status,
        json!({ "listen": true, "speak": true, "max_seconds": 30 })
    );

    // Staff test both kinds.
    let (_, _, test) = h
        .send(admin(
            "POST",
            &format!(
                "/api/v1/admin/ai/models/{}/test",
                models["bn-BD-NabanitaNeural"]
            ),
            None,
        ))
        .await;
    assert_eq!(test["ok"], true, "{test}");
    assert!(
        test["reply"]
            .as_str()
            .is_some_and(|r| r.ends_with("KB of audio")),
        "{test}"
    );
    let (_, _, test) = h
        .send(admin(
            "POST",
            &format!("/api/v1/admin/ai/models/{}/test", models["bn-IN"]),
            None,
        ))
        .await;
    assert_eq!(test["ok"], true, "{test}");
    assert_eq!(test["reply"], "Heard bn-IN");

    // Speaking Bangla is heard by the Bangla model; anything else by the default.
    let (s, _, heard) = h
        .send(listen(
            &format!("{voice}/transcribe?language=bn"),
            test_wav(2),
            &alice,
            &alice_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{heard}");
    assert_eq!(heard["text"], "Heard bn-IN");
    let (_, _, heard) = h
        .send(listen(
            &format!("{voice}/transcribe"),
            test_wav(1),
            &alice,
            &alice_csrf,
        ))
        .await;
    assert_eq!(heard["text"], "Heard en-US");
    // Only short 16 kHz mono WAV.
    let (s, _, body) = h
        .send(listen(
            &format!("{voice}/transcribe"),
            b"not audio".to_vec(),
            &alice,
            &alice_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["details"]["fields"][0]["code"], "invalid");
    let (s, _, body) = h
        .send(listen(
            &format!("{voice}/transcribe"),
            test_wav(31),
            &alice,
            &alice_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["details"]["fields"][0]["code"], "too_long");

    // Answers are read in the voice of their language.
    let (s, headers, audio) = h
        .send_text(authed(
            "POST",
            &format!("{voice}/speak"),
            Some(json!({ "text": "**আপনার** পরিকল্পনা তৈরি।" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{audio}");
    assert_eq!(headers[header::CONTENT_TYPE], "audio/mpeg");
    assert_eq!(audio, "ID3 bn-BD-NabanitaNeural");
    let (_, _, audio) = h
        .send_text(authed(
            "POST",
            &format!("{voice}/speak"),
            Some(json!({ "text": "Your plan is ready." })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    assert_eq!(audio, "ID3 en-US-AvaNeural");
    let (s, _, _) = h
        .send(authed(
            "POST",
            &format!("{voice}/speak"),
            Some(json!({ "text": "  ** " })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // Every call was charged: 3 s heard and 2 answers read.
    let (_, _, credits) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/credits"), &alice))
        .await;
    let usage: Vec<&Value> = credits["entries"]
        .as_array()
        .map(|e| e.iter().filter(|e| e["kind"] == "usage").collect())
        .unwrap_or_default();
    assert_eq!(usage.len(), 4, "{credits}");
    assert_ne!(credits["balance"], "100.0000");

    // Other people can't use the organization's voice.
    let (bob, bob_csrf) = h.signed_in("bob@example.com").await;
    let (s, _, _) = h.send(get(&voice, &bob)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, _) = h
        .send(listen(
            &format!("{voice}/transcribe"),
            test_wav(1),
            &bob,
            &bob_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    h.drop().await;
}

/// GP's price on the fake DSE site, in paisa (tests move it).
static GP_PAISA: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(23_210);

/// A stand-in for the DSE home page (GP and ACI in its ticker) and Finnhub
/// (AAPL only; key `finnhub-test-key`).
async fn fake_markets() -> String {
    use axum::extract::Query;
    use axum::response::IntoResponse as _;
    use axum::routing::get as axum_get;
    async fn home() -> axum::response::Response {
        let gp = GP_PAISA.load(std::sync::atomic::Ordering::SeqCst);
        let ticker = format!(
            r#"[{{\"code\":\"GP\",\"price\":\"{}.{:02}\",\"change\":-0.13,\"delta\":-0.3}},{{\"code\":\"ACI\",\"price\":\"201.50\",\"change\":1.2,\"delta\":2.4}}]"#,
            gp / 100,
            gp % 100
        );
        axum::response::Html(format!(
            r#"<html><script>self.__next_f.push([1,"x:{{\"tickerInitial\":{ticker},\"y\":1}}"])</script></html>"#
        ))
        .into_response()
    }
    fn key_ok(headers: &HeaderMap) -> bool {
        headers.get("X-Finnhub-Token").and_then(|v| v.to_str().ok()) == Some("finnhub-test-key")
    }
    async fn quote(
        headers: HeaderMap,
        Query(q): Query<HashMap<String, String>>,
    ) -> axum::response::Response {
        if !key_ok(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        if q.get("symbol").map(String::as_str) == Some("AAPL") {
            axum::Json(json!({ "c": 190.5, "dp": 1.25, "pc": 188.1 })).into_response()
        } else {
            axum::Json(json!({ "c": 0, "dp": null })).into_response()
        }
    }
    async fn news(headers: HeaderMap) -> axum::response::Response {
        if !key_ok(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        axum::Json(json!([
            { "headline": "Apple shares rise", "source": "Wire", "url": "https://news.example/apple", "datetime": 1_765_000_000 },
            { "headline": "", "source": "x", "url": "https://x", "datetime": 0 },
            { "headline": "Not https", "source": "x", "url": "http://x", "datetime": 0 }
        ]))
        .into_response()
    }
    let app = axum::Router::new()
        .route("/", axum_get(home))
        .route("/api/v1/quote", axum_get(quote))
        .route("/api/v1/company-news", axum_get(news));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn markets_research_alerts_and_practice_trading() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Traders" })),
        ))
        .await;
    let tenant = org["id"].as_str().unwrap_or_default().to_owned();
    let base = format!("/api/v1/tenants/{tenant}/markets");

    // The module first.
    let (s, _, body) = h.send(get(&base, &alice)).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "module_not_enabled");
    let (s, _, _) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/markets"),
            None,
        ))
        .await;
    assert!(s.is_success(), "{s}");
    let (s, _, list) = h.send(get(&base, &alice)).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(
        list.as_array().map(Vec::len),
        Some(1),
        "only the DSE is on: {list}"
    );
    assert_eq!(list[0]["market"], "dse");
    assert_eq!(list[0]["currency"], "BDT");
    assert_eq!(list[0]["practice_cash"], "1000000");

    // Staff switch on US stocks: a key is needed.
    let (_, _, sources) = h.send(admin("GET", "/api/v1/admin/markets", None)).await;
    assert_eq!(sources.as_array().map(Vec::len), Some(2), "{sources}");
    assert_eq!(sources[1]["key_set"], false);
    let (s, _, body) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/markets/us",
            Some(json!({ "enabled": true, "practice_cash": "10000" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, _, body) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/markets/us",
            Some(
                json!({ "enabled": true, "practice_cash": "10000", "api_key": "finnhub-test-key" }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let (_, _, sources) = h.send(admin("GET", "/api/v1/admin/markets", None)).await;
    assert_eq!(sources[1]["key_set"], true);
    assert!(!sources.to_string().contains("finnhub-test-key"));
    let (_, _, test) = h
        .send(admin(
            "POST",
            "/api/v1/admin/markets/dse/test",
            Some(json!({})),
        ))
        .await;
    assert_eq!(
        test,
        json!({ "ok": true, "prices": 2, "sample": "GP 232.1000", "error": null })
    );
    let (_, _, test) = h
        .send(admin(
            "POST",
            "/api/v1/admin/markets/us/test",
            Some(json!({ "symbol": "aapl" })),
        ))
        .await;
    assert_eq!(test["sample"], "AAPL 190.5000", "{test}");
    let (_, _, list) = h.send(get(&base, &alice)).await;
    assert_eq!(list.as_array().map(Vec::len), Some(2));

    // Watchlist: real symbols only.
    let (s, _, item) = h
        .send(as_alice(
            "POST",
            &format!("{base}/dse/watchlist"),
            Some(json!({ "symbol": " gp " })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{item}");
    assert_eq!(item["symbol"], "GP");
    assert_eq!(item["quote"]["price"], "232.1");
    let (s, _, body) = h
        .send(as_alice(
            "POST",
            &format!("{base}/dse/watchlist"),
            Some(json!({ "symbol": "NOPE" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["details"]["fields"][0]["code"], "unknown");
    let (s, _, body) = h
        .send(as_alice(
            "POST",
            &format!("{base}/dse/watchlist"),
            Some(json!({ "symbol": "bad code" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["details"]["fields"][0]["code"], "invalid");
    let (_, _, watch) = h.send(get(&format!("{base}/dse/watchlist"), &alice)).await;
    assert_eq!(watch.as_array().map(Vec::len), Some(1), "{watch}");
    assert_eq!(watch[0]["quote"]["change_pct"], "-0.13");

    // A US symbol, with news.
    let (s, _, aapl) = h
        .send(get(&format!("{base}/us/symbols/AAPL"), &alice))
        .await;
    assert_eq!(s, StatusCode::OK, "{aapl}");
    assert_eq!(aapl["quote"]["price"], "190.5");
    assert_eq!(aapl["news"].as_array().map(Vec::len), Some(1), "{aapl}");
    assert_eq!(aapl["news"][0]["headline"], "Apple shares rise");

    // Alerts.
    let (s, _, body) = h
        .send(as_alice(
            "POST",
            &format!("{base}/dse/alerts"),
            Some(json!({ "symbol": "GP", "direction": "above", "target": "0" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, _, alert) = h
        .send(as_alice(
            "POST",
            &format!("{base}/dse/alerts"),
            Some(json!({ "symbol": "GP", "direction": "above", "target": "240" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{alert}");
    assert_eq!(alert["status"], "active");
    let (_, _, below) = h
        .send(as_alice(
            "POST",
            &format!("{base}/dse/alerts"),
            Some(json!({ "symbol": "GP", "direction": "below", "target": "200.5" })),
        ))
        .await;

    // Practice trading with play money.
    let practice = format!("{base}/dse/practice");
    let (_, _, account) = h.send(get(&practice, &alice)).await;
    assert_eq!(account["cash"], "1000000", "{account}");
    let trade = |side: &str, quantity: i64| {
        as_alice(
            "POST",
            &format!("{practice}/trades"),
            Some(json!({ "symbol": "GP", "side": side, "quantity": quantity })),
        )
    };
    let (s, _, account) = h.send(trade("buy", 100)).await;
    assert_eq!(s, StatusCode::OK, "{account}");
    assert_eq!(account["cash"], "976790");
    assert_eq!(
        account["holdings"][0],
        json!({ "symbol": "GP", "quantity": 100, "average_price": "232.1" })
    );
    let (s, _, body) = h.send(trade("sell", 200)).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "not_enough_shares");
    let (s, _, body) = h.send(trade("buy", 10_000)).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "not_enough_cash");
    let (_, _, account) = h.send(trade("sell", 40)).await;
    assert_eq!(account["holdings"][0]["quantity"], 60);
    assert_eq!(account["trades"].as_array().map(Vec::len), Some(2));
    let (s, _, body) = h.send(trade("short", 1)).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // GP rises past 240: the worker fires the "above" alert only.
    GP_PAISA.store(24_500, std::sync::atomic::Ordering::SeqCst);
    sqlx::query("UPDATE market_quotes SET fetched_at = now() - interval '2 minutes'")
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let http = ai::azure::http_client(Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e}"));
    let endpoints = markets::Endpoints {
        dse: h.markets_base.clone(),
        finnhub: h.markets_base.clone(),
    };
    let env = dhabok_api::market_data::MarketEnv {
        pool: &h.pool,
        admin_pool: &h.admin_pool,
        secrets: &secrets,
        http: &http,
        endpoints: &endpoints,
    };
    assert_eq!(
        dhabok_api::market_data::alerts_pass(env).await.ok(),
        Some(1)
    );
    assert_eq!(
        dhabok_api::market_data::alerts_pass(env).await.ok(),
        Some(0),
        "fires once"
    );
    let (_, _, alerts) = h.send(get(&format!("{base}/dse/alerts"), &alice)).await;
    let fired: Vec<&Value> = alerts
        .as_array()
        .map(|a| a.iter().filter(|a| a["status"] == "fired").collect())
        .unwrap_or_default();
    assert_eq!(fired.len(), 1, "{alerts}");
    assert_eq!(fired[0]["fired_price"], "245");
    let (_, _, notes) = h.send(get("/api/v1/notifications", &alice)).await;
    assert_eq!(notes["items"][0]["kind"], "price_alert", "{notes}");
    assert_eq!(notes["items"][0]["title"], "GP ▲ 245 (≥ 240)");
    assert_eq!(
        notes["items"][0]["link"],
        format!("/orgs/{tenant}/markets?m=dse")
    );
    let (s, _) = (
        h.send(as_alice(
            "DELETE",
            &format!(
                "{base}/dse/alerts/{}",
                below["id"].as_str().unwrap_or_default()
            ),
            None,
        ))
        .await
        .0,
        (),
    );
    assert_eq!(s, StatusCode::NO_CONTENT);

    // A reset starts again; old trades stay but don't count.
    let (_, _, account) = h
        .send(as_alice("POST", &format!("{practice}/reset"), None))
        .await;
    assert_eq!(account["cash"], "1000000", "{account}");
    assert_eq!(account["holdings"], json!([]));
    assert_eq!(account["trades"], json!([]));
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM practice_trades")
        .fetch_one(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(kept, 2);

    // Other people see nothing; a switched-off market is gone.
    let (bob, _) = h.signed_in("bob@example.com").await;
    let (s, _, _) = h.send(get(&format!("{base}/dse/watchlist"), &bob)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    h.send(admin(
        "PUT",
        "/api/v1/admin/markets/dse",
        Some(json!({ "enabled": false, "practice_cash": "1000000" })),
    ))
    .await;
    let (s, _, _) = h.send(get(&format!("{base}/dse/watchlist"), &alice)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    h.drop().await;
}

/// A stand-in for an Azure OpenAI resource with chat, listening, speaking
/// and picture deployments (v1 API). Chat: a message with "goal" asks to
/// start a goal, "price" asks for GP's price, "draw" asks for a picture,
/// "markets" opens the Markets page; a photo is described; an action's
/// result is answered with "Done: …". Listening answers which model and
/// language it got; speaking returns "ID3 <voice>"; pictures are "PNG".
async fn fake_kotha() -> String {
    use axum::response::IntoResponse as _;
    use axum::routing::post as axum_post;
    fn key_ok(headers: &HeaderMap) -> bool {
        headers.get("api-key").and_then(|v| v.to_str().ok()) == Some(FAKE_AZURE_KEY)
    }
    fn reply(message: Value) -> axum::response::Response {
        axum::Json(json!({
            "choices": [{ "message": message, "finish_reason": "stop" }],
            "usage": { "prompt_tokens": 200, "completion_tokens": 40 }
        }))
        .into_response()
    }
    fn call(name: &str, args: Value) -> axum::response::Response {
        reply(
            json!({ "role": "assistant", "content": null, "tool_calls": [{
            "id": "call_1", "type": "function",
            "function": { "name": name, "arguments": args.to_string() } }] }),
        )
    }
    async fn chat(
        headers: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        if !key_ok(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        assert!(
            body["messages"][0]["content"]
                .as_str()
                .is_some_and(|c| c.contains("Kotha ko"))
        );
        let messages = body["messages"].as_array().cloned().unwrap_or_default();
        let last = messages.last().cloned().unwrap_or_default();
        if last["role"] == "tool" {
            return reply(json!({ "role": "assistant",
                "content": format!("Done: {}", last["content"].as_str().unwrap_or_default()) }));
        }
        if let Some(parts) = last["content"].as_array() {
            assert_eq!(parts[1]["type"], "image_url");
            return reply(json!({ "role": "assistant", "content": "I see a photo." }));
        }
        let text = last["content"].as_str().unwrap_or_default().to_lowercase();
        let tools: Vec<String> = body["tools"]
            .as_array()
            .map(|t| {
                t.iter()
                    .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let offered = |n: &str| tools.iter().any(|t| t == n);
        if text.contains("goal") && offered("start_goal") {
            return call(
                "start_goal",
                json!({ "goal": "Write a Facebook post about our sale" }),
            );
        }
        if text.contains("price") && offered("share_price") {
            return call("share_price", json!({ "market": "dse", "symbol": "gp" }));
        }
        if text.contains("draw") && offered("make_picture") {
            return call(
                "make_picture",
                json!({ "description": "A boat", "shape": "landscape" }),
            );
        }
        if text.contains("markets") {
            return call("open_page", json!({ "page": "markets" }));
        }
        reply(json!({ "role": "assistant",
            "content": format!("Hello from {} ({} actions)", body["model"].as_str().unwrap_or_default(), tools.len()) }))
    }
    async fn listen(headers: HeaderMap, body: axum::body::Bytes) -> axum::response::Response {
        if !key_ok(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let text = String::from_utf8_lossy(&body);
        let field = |name: &str| {
            text.split(&format!("name=\"{name}\"\r\n\r\n"))
                .nth(1)
                .and_then(|r| r.split("\r\n").next())
                .unwrap_or("-")
                .to_owned()
        };
        assert!(text.contains("filename=\"speech.wav\""));
        axum::Json(
            json!({ "text": format!("heard by {} in {}", field("model"), field("language")) }),
        )
        .into_response()
    }
    async fn speak(
        headers: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        if !key_ok(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        assert_eq!(body["response_format"], "mp3");
        (
            [(header::CONTENT_TYPE, "audio/mpeg")],
            format!(
                "ID3 {} {}",
                body["model"].as_str().unwrap_or_default(),
                body["voice"].as_str().unwrap_or_default()
            ),
        )
            .into_response()
    }
    async fn draw(
        headers: HeaderMap,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        if !key_ok(&headers) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        // The test picture is square; Kotha ko's boat is landscape.
        let png = if body["size"] == "1536x1024" {
            "UE5H"
        } else {
            "U1FS"
        };
        axum::Json(json!({ "data": [{ "b64_json": png }] })).into_response()
    }
    let app = axum::Router::new()
        .route("/openai/v1/chat/completions", axum_post(chat))
        .route("/openai/v1/audio/transcriptions", axum_post(listen))
        .route("/openai/v1/audio/speech", axum_post(speak))
        .route("/openai/v1/images/generations", axum_post(draw));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn kotha_ko_talks_listens_draws_and_works() {
    let h = Harness::new().await;
    let endpoint = fake_kotha().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (_, _, org) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Shop" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    let tenant = id(&org);
    let base = format!("/api/v1/tenants/{tenant}/kotha-ko");
    let say = |body: Value| {
        authed(
            "POST",
            &format!("{base}/messages"),
            Some(body),
            &alice,
            Some(&alice_csrf),
        )
    };
    let turn = |text: &str| json!({ "messages": [{ "role": "user", "text": text }] });

    // Nothing set up.
    let (s, _, status) = h.send(get(&base, &alice)).await;
    assert_eq!(s, StatusCode::OK, "{status}");
    assert_eq!(status["listen"], false);
    assert_eq!(status["pictures"], false);
    assert_eq!(status["can_start_goals"], false);
    let (s, _, body) = h.send(say(turn("hi"))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["details"]["reason"], "assistant_not_set_up");

    // One Azure OpenAI resource holds every kind.
    let (s, _, provider) = h
        .send(admin("POST", "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY }))))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{provider}");
    let model = |deployment: &str, kind: &str, default: bool, voice: Option<&str>| {
        json!({
            "provider_id": id(&provider), "deployment": deployment, "name": deployment,
            "kind": kind, "enabled": true, "is_default": default, "voice": voice,
            "input_price": "1", "output_price": "4", "max_output_tokens": 4000,
        })
    };
    // Only speaking models have a voice, and only a known one.
    let (s, _, body) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(model("gpt-5-mini", "chat", true, Some("coral"))),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["details"]["fields"][0]["field"], "voice");
    let (s, _, body) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(model("tts", "text_to_speech", true, Some("robot"))),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let mut models = HashMap::new();
    for (deployment, kind, default, voice) in [
        ("gpt-5-mini", "chat", true, None),
        ("gpt-5", "chat", false, None),
        ("gpt-4o-mini-transcribe", "speech_to_text", true, None),
        ("whisper", "speech_to_text", false, None),
        ("gpt-4o-mini-tts", "text_to_speech", true, Some("nova")),
        ("gpt-image-1", "image", true, None),
    ] {
        let (s, _, m) = h
            .send(admin(
                "POST",
                "/api/v1/admin/ai/models",
                Some(model(deployment, kind, default, voice)),
            ))
            .await;
        assert_eq!(s, StatusCode::CREATED, "{m}");
        models.insert(deployment, id(&m));
    }
    let (_, _, list) = h.send(get("/api/v1/admin/ai/models", &staff)).await;
    assert!(
        list.as_array()
            .is_some_and(|l| l.iter().any(|m| m["voice"] == "nova")),
        "{list}"
    );
    // Staff test the new kinds.
    for (deployment, reply) in [
        ("gpt-4o-mini-tts", "KB of audio"),
        ("whisper", "heard by whisper in -"),
        ("gpt-image-1", "A picture of 1 KB"),
    ] {
        let (_, _, test) = h
            .send(admin(
                "POST",
                &format!("/api/v1/admin/ai/models/{}/test", models[deployment]),
                None,
            ))
            .await;
        assert_eq!(test["ok"], true, "{test}");
        assert!(
            test["reply"].as_str().is_some_and(|r| r.contains(reply)),
            "{test}"
        );
    }
    // The picture test drew one picture: 1,000 units at $1 per 1,000.
    let (_, _, list) = h.send(get("/api/v1/admin/ai/models", &staff)).await;
    let image = list
        .as_array()
        .and_then(|l| l.iter().find(|m| m["deployment"] == "gpt-image-1").cloned())
        .unwrap_or_default();
    assert_eq!(image["usage"]["cost_usd"], "0.001", "{image}");

    // The person sees what they may pick.
    let (_, _, status) = h.send(get(&base, &alice)).await;
    assert_eq!(status["listen"], true);
    assert_eq!(status["speak"], true);
    assert_eq!(status["pictures"], true);
    assert_eq!(status["models"]["chat"][0]["name"], "gpt-5-mini");
    assert_eq!(status["models"]["chat"].as_array().map(Vec::len), Some(2));
    assert_eq!(status["models"]["listen"].as_array().map(Vec::len), Some(2));
    assert_eq!(status["markets"], json!([]));

    // Talk, with the default model, then another.
    let (s, _, r) = h.send(say(turn("hi"))).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(
        r["reply"], "Hello from gpt-5-mini (4 actions)",
        "my_goals, waiting_for_me, make_picture, open_page"
    );
    assert_eq!(r["model_name"], "gpt-5-mini");
    let (_, _, r) = h
        .send(say(
            json!({ "messages": [{ "role": "user", "text": "hi" }], "model_id": models["gpt-5"] }),
        ))
        .await;
    assert_eq!(r["model_name"], "gpt-5");
    let (s, _, body) = h
        .send(say(json!({ "messages": [{ "role": "user", "text": "hi" }], "model_id": models["whisper"] })))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // The last turn must be the person's.
    let (s, _, _) = h
        .send(say(
            json!({ "messages": [{ "role": "assistant", "text": "hi" }] }),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // It opens pages and draws.
    let (_, _, r) = h.send(say(turn("open markets"))).await;
    assert_eq!(r["actions"][0]["kind"], "page");
    assert_eq!(r["actions"][0]["href"], format!("/orgs/{tenant}/markets"));
    let (_, _, r) = h.send(say(turn("draw a boat"))).await;
    assert_eq!(r["actions"][0]["kind"], "picture", "{r}");
    assert_eq!(r["actions"][0]["image"], "data:image/png;base64,UE5H");
    assert!(r["reply"].as_str().is_some_and(|t| t.starts_with("Done:")));

    // It looks at photos; only image data URLs.
    let (_, _, r) = h
        .send(say(json!({ "messages": [{ "role": "user", "text": "what is this?" }], "photo": "data:image/jpeg;base64,/9j/AA==" })))
        .await;
    assert_eq!(r["reply"], "I see a photo.");
    let (s, _, _) = h
        .send(say(json!({ "messages": [{ "role": "user", "text": "x" }], "photo": "https://example.com/a.png" })))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // With the modules, it starts goals (waiting for confirmation) and looks up prices.
    for module in ["workforce", "markets"] {
        let (s, _, _) = h
            .send(admin(
                "PUT",
                &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
                None,
            ))
            .await;
        assert!(s.is_success(), "{s}");
    }
    let (_, _, status) = h.send(get(&base, &alice)).await;
    assert_eq!(status["can_start_goals"], true);
    assert_eq!(status["markets"], json!(["dse"]));
    let (_, _, r) = h.send(say(turn("Start a goal for our sale post"))).await;
    assert_eq!(r["actions"][0]["kind"], "goal", "{r}");
    assert!(
        r["actions"][0]["href"]
            .as_str()
            .is_some_and(|h| h.contains("/objectives/"))
    );
    assert!(
        r["reply"].as_str().is_some_and(|t| t.contains("planning")),
        "{r}"
    );
    let (_, _, r) = h.send(say(turn("GP price?"))).await;
    assert!(
        r["reply"]
            .as_str()
            .is_some_and(|t| t.contains("\"symbol\":\"GP\"")),
        "{r}"
    );

    // Listening and speaking with the Azure OpenAI models, picked or default.
    let voice = format!("/api/v1/tenants/{tenant}/voice");
    let listen = |path: String| {
        Request::builder()
            .method("POST")
            .uri(path)
            .header("origin", ORIGIN)
            .header(header::COOKIE, format!("dhabok_session={alice}"))
            .header("x-csrf-token", &alice_csrf)
            .header(header::CONTENT_TYPE, "audio/wav")
            .body(Body::from(test_wav(1)))
            .unwrap_or_default()
    };
    let (_, _, heard) = h.send(listen(format!("{voice}/transcribe"))).await;
    assert_eq!(heard["text"], "heard by gpt-4o-mini-transcribe in -");
    let (_, _, heard) = h
        .send(listen(format!(
            "{voice}/transcribe?language=bn&model_id={}",
            models["whisper"]
        )))
        .await;
    assert_eq!(heard["text"], "heard by whisper in bn");
    let (s, _, audio) = h
        .send(authed(
            "POST",
            &format!("{voice}/speak"),
            Some(json!({ "text": "হ্যালো" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    assert_eq!(s, StatusCode::OK);
    let _ = audio;

    // Every reply round and picture was charged to the organization.
    let purposes: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT purpose FROM ai_usage WHERE tenant_id = $1::uuid ORDER BY 1",
    )
    .bind(&tenant)
    .fetch_all(&h.owner)
    .await
    .unwrap_or_default();
    assert_eq!(purposes, ["assistant", "image", "voice"]);
}

/// The picture address Meta was asked to fetch last.
static META_IMAGE_URL: Mutex<Option<String>> = Mutex::new(None);
/// Messages the stand-in for Meta was asked to send: (account, recipient, text).
static META_SENT: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());

fn meta_sent() -> Vec<(String, String, String)> {
    META_SENT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// A tiny file that passes as an MP4 (an `ftyp` box first).
const FAKE_MP4: &[u8] = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isomfake video bytes";

/// Google's (`YouTube`) part of the stand-in (under `/yt`).
fn fake_youtube(
    method: &axum::http::Method,
    path: &str,
    query: &HashMap<String, String>,
    headers: &HeaderMap,
    token: &str,
    body: &str,
) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    let ok = |v: Value| axum::Json(v).into_response();
    let refused = || {
        (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({ "error": { "code": 401 } })),
        )
            .into_response()
    };
    match (method.as_str(), path) {
        ("POST", "oauth/token") => {
            let f: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
                .into_owned()
                .collect();
            if f.get("client_secret").map(String::as_str) != Some("g-secret") {
                return refused();
            }
            match f.get("grant_type").map(String::as_str) {
                Some("authorization_code") if f.get("code").map(String::as_str) == Some("good") => {
                    ok(
                        json!({ "access_token": "yt-access-1", "refresh_token": "yt-refresh", "expires_in": 3600 }),
                    )
                }
                Some("refresh_token")
                    if f.get("refresh_token").map(String::as_str) == Some("yt-refresh") =>
                {
                    ok(json!({ "access_token": "yt-access-2", "expires_in": 3600 }))
                }
                _ => (
                    StatusCode::BAD_REQUEST,
                    axum::Json(json!({ "error": "invalid_grant" })),
                )
                    .into_response(),
            }
        }
        _ if !token.starts_with("yt-access-") => refused(),
        ("GET", "channels") if query.get("mine").map(String::as_str) == Some("true") => {
            ok(json!({ "items": [{ "id": "UC1", "snippet": { "title": "Shop TV" } }] }))
        }
        ("POST", "upload/videos")
            if query.get("uploadType").map(String::as_str) == Some("resumable") =>
        {
            let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            assert_eq!(v["snippet"]["title"], "Eid collection");
            assert_eq!(
                headers
                    .get("x-upload-content-type")
                    .and_then(|h| h.to_str().ok()),
                Some("video/mp4")
            );
            let host = headers
                .get(header::HOST)
                .and_then(|h| h.to_str().ok())
                .unwrap_or_default();
            (
                StatusCode::OK,
                [(
                    header::LOCATION,
                    format!("http://{host}/yt/upload/session1"),
                )],
                "",
            )
                .into_response()
        }
        ("PUT", "upload/session1") => {
            assert_eq!(body.as_bytes(), FAKE_MP4);
            ok(json!({ "id": "vid1" }))
        }
        ("GET", "videos") if query.get("id").map(String::as_str) == Some("vid1") => ok(json!({
            "items": [{ "statistics": { "likeCount": "9", "commentCount": "3", "viewCount": "120" } }]
        })),
        _ => refused(),
    }
}

/// `TikTok`'s part of the stand-in (under `/tt`).
fn fake_tiktok(
    method: &axum::http::Method,
    path: &str,
    token: &str,
    body: &str,
) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    let ok = |v: Value| axum::Json(v).into_response();
    let ok_data =
        |data: Value| ok(json!({ "data": data, "error": { "code": "ok", "message": "" } }));
    let refused = || {
        (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({ "error": { "code": "access_token_invalid", "message": "" } })),
        )
            .into_response()
    };
    match (method.as_str(), path) {
        ("POST", "v2/oauth/token/") => {
            let f: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
                .into_owned()
                .collect();
            if f.get("code").map(String::as_str) == Some("good")
                && f.get("client_secret").map(String::as_str) == Some("tt-secret")
            {
                ok(
                    json!({ "access_token": "tt-access", "refresh_token": "tt-refresh",
                           "open_id": "tt1", "expires_in": 86_400 }),
                )
            } else {
                (
                    StatusCode::BAD_REQUEST,
                    axum::Json(json!({ "error": "invalid_grant" })),
                )
                    .into_response()
            }
        }
        _ if token != "tt-access" => refused(),
        ("GET", "v2/user/info/") => {
            ok_data(json!({ "user": { "open_id": "tt1", "display_name": "Shop BD" } }))
        }
        ("POST", "v2/post/publish/creator_info/query/") => {
            ok_data(json!({ "privacy_level_options": ["SELF_ONLY", "PUBLIC_TO_EVERYONE"] }))
        }
        ("POST", "v2/post/publish/video/init/") => {
            let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            assert_eq!(v["post_info"]["privacy_level"], "PUBLIC_TO_EVERYONE");
            assert_eq!(v["source_info"]["source"], "PULL_FROM_URL");
            assert!(
                v["source_info"]["video_url"]
                    .as_str()
                    .is_some_and(|u| u.contains("/api/v1/public/social-media/"))
            );
            ok_data(json!({ "publish_id": "p_1" }))
        }
        _ => refused(),
    }
}

/// LinkedIn's part of the stand-in (under `/li`).
fn fake_linkedin(
    method: &axum::http::Method,
    path: &str,
    headers: &HeaderMap,
    token: &str,
    body: &str,
) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    let ok = |v: Value| axum::Json(v).into_response();
    let refused = || {
        (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({ "status": 401 })),
        )
            .into_response()
    };
    match (method.as_str(), path) {
        ("POST", "oauth/v2/accessToken") => {
            let f: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
                .into_owned()
                .collect();
            if f.get("code").map(String::as_str) == Some("good")
                && f.get("client_secret").map(String::as_str) == Some("li-secret")
            {
                ok(json!({ "access_token": "li-token", "expires_in": 5_184_000 }))
            } else {
                (
                    StatusCode::BAD_REQUEST,
                    axum::Json(json!({ "error": "invalid_request" })),
                )
                    .into_response()
            }
        }
        ("GET", "v2/userinfo") if token == "li-token" => {
            ok(json!({ "sub": "liuser1", "name": "Nusrat Jahan" }))
        }
        ("POST", "rest/posts") if token == "li-token" => {
            assert!(headers.get("linkedin-version").is_some());
            let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            assert_eq!(v["author"], "urn:li:person:liuser1");
            assert_eq!(v["lifecycleState"], "PUBLISHED");
            (
                StatusCode::CREATED,
                [("x-restli-id", "urn:li:share:7001")],
                "",
            )
                .into_response()
        }
        _ => refused(),
    }
}

/// X's part of the stand-in (under `/x`).
fn fake_x(
    method: &axum::http::Method,
    path: &str,
    query: &HashMap<String, String>,
    headers: &HeaderMap,
    token: &str,
    body: &str,
) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    use base64::Engine as _;
    let ok = |v: Value| axum::Json(v).into_response();
    let refused = || {
        (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({ "title": "Unauthorized" })),
        )
            .into_response()
    };
    match (method.as_str(), path) {
        ("POST", "2/oauth2/token") => {
            let basic = format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode("x-client:x-secret")
            );
            if headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                != Some(basic.as_str())
            {
                return refused();
            }
            let f: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
                .into_owned()
                .collect();
            let grant = f.get("grant_type").map(String::as_str);
            match grant {
                Some("authorization_code")
                    if f.get("code").map(String::as_str) == Some("good")
                        && f.get("code_verifier").is_some_and(|v| v.len() >= 43) =>
                {
                    ok(
                        json!({ "access_token": "x-access-1", "refresh_token": "x-refresh-1", "expires_in": 7200 }),
                    )
                }
                Some("refresh_token")
                    if f.get("refresh_token").map(String::as_str) == Some("x-refresh-1") =>
                {
                    ok(
                        json!({ "access_token": "x-access-2", "refresh_token": "x-refresh-2", "expires_in": 7200 }),
                    )
                }
                _ => (
                    StatusCode::BAD_REQUEST,
                    axum::Json(json!({ "error": "invalid_grant" })),
                )
                    .into_response(),
            }
        }
        _ if !token.starts_with("x-access-") => refused(),
        ("GET", "2/users/me") => {
            ok(json!({ "data": { "id": "xuser1", "username": "shopbd", "name": "Shop" } }))
        }
        ("POST", "2/tweets") => {
            let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            assert!(v["text"].as_str().is_some_and(|t| t.chars().count() <= 280));
            ok(json!({ "data": { "id": "1900", "text": v["text"] } }))
        }
        ("GET", "2/tweets/1900")
            if query.get("tweet.fields").map(String::as_str) == Some("public_metrics") =>
        {
            // Only the refreshed token reads results (the first one ran out).
            if token != "x-access-2" {
                return refused();
            }
            ok(json!({ "data": { "id": "1900", "public_metrics": {
                "like_count": 5, "reply_count": 2, "retweet_count": 1, "quote_count": 1 } } }))
        }
        _ => refused(),
    }
}

/// A stand-in for Meta's Graph API (and LinkedIn and X, under `/li` and `/x`).
async fn fake_meta() -> String {
    use axum::http::{Method, Uri};
    use axum::response::IntoResponse as _;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    fn bearer(headers: &HeaderMap) -> String {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or_default()
            .to_owned()
    }
    fn form(body: &str) -> HashMap<String, String> {
        url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect()
    }
    async fn graph(
        method: Method,
        uri: Uri,
        headers: HeaderMap,
        body: String,
    ) -> axum::response::Response {
        let path = uri.path().trim_start_matches('/').to_owned();
        let query: HashMap<String, String> = uri.query().map(form).unwrap_or_default();
        let token = bearer(&headers);
        if let Some(rest) = path.strip_prefix("li/") {
            return fake_linkedin(&method, rest, &headers, &token, &body);
        }
        if let Some(rest) = path.strip_prefix("x/") {
            return fake_x(&method, rest, &query, &headers, &token, &body);
        }
        if let Some(rest) = path.strip_prefix("yt/") {
            return fake_youtube(&method, rest, &query, &headers, &token, &body);
        }
        if let Some(rest) = path.strip_prefix("tt/") {
            return fake_tiktok(&method, rest, &token, &body);
        }
        // The site's signed picture/video address, when the stand-in plays the site.
        if path.starts_with("api/v1/public/social-media/") {
            use axum::response::IntoResponse as _;
            return ([(header::CONTENT_TYPE, "video/mp4")], FAKE_MP4.to_vec()).into_response();
        }
        let ok = |v: Value| axum::Json(v).into_response();
        let expired = || {
            (
                StatusCode::BAD_REQUEST,
                axum::Json(json!({ "error": { "code": 190, "message": "expired" } })),
            )
                .into_response()
        };
        if path == "oauth/access_token" {
            return match (
                query.get("code").map(String::as_str),
                query.get("fb_exchange_token").map(String::as_str),
            ) {
                (Some("good"), _)
                    if query.get("client_secret").map(String::as_str) == Some("meta-secret") =>
                {
                    ok(json!({ "access_token": "short-user" }))
                }
                (_, Some("short-user")) => ok(json!({ "access_token": "long-user" })),
                _ => expired(),
            };
        }
        if path == "me/accounts" {
            if token != "long-user" {
                return expired();
            }
            return ok(json!({ "data": [{
                "id": "page1", "name": "Shop Page", "access_token": "page-token",
                "instagram_business_account": { "id": "ig1", "username": "shop" }
            }] }));
        }
        let record = |account: &str, to: &str, text: &str| {
            META_SENT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((account.to_owned(), to.to_owned(), text.to_owned()));
        };
        if token == "long-user" {
            return match (method.as_str(), path.as_str()) {
                ("GET", "me/businesses") => ok(json!({ "data": [{ "id": "biz1",
                    "owned_whatsapp_business_accounts": { "data": [{ "id": "waba1",
                        "phone_numbers": { "data": [{ "id": "wa1",
                            "display_phone_number": "+880 1711-000000", "verified_name": "Shop" }] } }] } }] })),
                ("POST", "waba1/subscribed_apps") => ok(json!({ "success": true })),
                ("POST", "wa1/messages") => {
                    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    assert_eq!(v["messaging_product"], "whatsapp");
                    record(
                        "wa1",
                        v["to"].as_str().unwrap_or_default(),
                        v["text"]["body"].as_str().unwrap_or_default(),
                    );
                    ok(json!({ "messages": [{ "id": "wamid.out" }] }))
                }
                _ => expired(),
            };
        }
        if token != "page-token" {
            return expired();
        }
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if method == Method::POST && path == "page1/subscribed_apps" {
            return ok(json!({ "success": true }));
        }
        if method == Method::POST && path == "me/messages" {
            let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let text = v["message"]["text"].as_str().unwrap_or_default();
            if text.contains("LATE") {
                return (
                    StatusCode::BAD_REQUEST,
                    axum::Json(json!({ "error": { "code": 551, "message": "window" } })),
                )
                    .into_response();
            }
            record(
                "page1",
                v["recipient"]["id"].as_str().unwrap_or_default(),
                text,
            );
            return ok(
                json!({ "recipient_id": v["recipient"]["id"], "message_id": format!("mid.out{n}") }),
            );
        }
        let parts: Vec<&str> = path.split('/').collect();
        match (method.as_str(), parts.as_slice()) {
            ("POST", ["page1", "feed" | "photos"]) => {
                let f = form(&body);
                if f.get("message").is_some_and(|m| m.contains("EXPIRE")) {
                    return expired();
                }
                if let Some(u) = f.get("url") {
                    *META_IMAGE_URL
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(u.clone());
                }
                ok(json!({ "id": format!("page1_{n}"), "post_id": format!("page1_{n}") }))
            }
            ("POST", ["ig1", "media"]) => {
                let f = form(&body);
                *META_IMAGE_URL
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    f.get("image_url").cloned();
                ok(json!({ "id": format!("container{n}") }))
            }
            ("POST", ["ig1", "media_publish"]) => ok(json!({ "id": format!("igmedia{n}") })),
            ("GET", [id]) if id.starts_with("igmedia") => {
                if query.get("fields").is_some_and(|f| f.contains("permalink")) {
                    ok(json!({ "permalink": format!("https://instagram.example/p/{id}") }))
                } else {
                    ok(json!({ "like_count": 7, "comments_count": 1 }))
                }
            }
            ("GET", [id]) if id.starts_with("page1_") => ok(json!({
                "shares": { "count": 2 },
                "reactions": { "summary": { "total_count": 11 } },
                "comments": { "summary": { "total_count": 1 } }
            })),
            ("GET", [id, "comments"]) if id.starts_with("igmedia") => ok(json!({ "data": [
                { "id": format!("igc-{id}"), "text": "Love it", "username": "karim", "timestamp": "2026-12-10T10:00:00+0000" }
            ] })),
            ("GET", [id, "comments"]) => ok(json!({ "data": [
                { "id": format!("c-{id}"), "message": "Price koto?", "from": { "name": "Rahim" }, "created_time": "2026-12-10T10:00:00+0000" }
            ] })),
            ("POST", [_, "comments" | "replies"]) => ok(json!({ "id": format!("reply{n}") })),
            _ => (
                StatusCode::NOT_FOUND,
                axum::Json(json!({ "error": { "code": 803, "message": "unknown" } })),
            )
                .into_response(),
        }
    }
    let app = axum::Router::new().fallback(graph);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", addr.port())
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn social_connects_posts_with_approval_publishes_and_replies() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (bob, _) = h.signed_in("bob@example.com").await;
    let (_, _, org) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Shop" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    let tenant = id(&org);
    let base = format!("/api/v1/tenants/{tenant}/social");
    let me = |method: &'static str, path: &str, body: Option<Value>| {
        authed(
            method,
            &format!("{base}{path}"),
            body,
            &alice,
            Some(&alice_csrf),
        )
    };

    // The module first.
    let (s, _, body) = h.send(get(&base, &alice)).await;
    assert_eq!(body["error"]["code"], "module_not_enabled", "{s}");
    let (s, _, _) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/social"),
            None,
        ))
        .await;
    assert!(s.is_success(), "{s}");
    let (s, _, page) = h.send(get(&base, &alice)).await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert_eq!(page["meta_available"], false);
    assert_eq!(page["rights"]["publish"], true);
    let (s, _, body) = h.send(me("POST", "/connect/meta", None)).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    // Staff set up the Meta app; the secret is never shown.
    let (s, _, body) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/social-apps/meta",
            Some(json!({ "app_id": "meta-app-1", "enabled": true })),
        ))
        .await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "the first save needs the secret: {body}"
    );
    let (s, _, body) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/social-apps/myspace",
            Some(json!({ "app_id": "x", "app_secret": "y" })),
        ))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{body}");
    let (s, _, body) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/social-apps/meta",
            Some(json!({ "app_id": "meta-app-1", "app_secret": "meta-secret", "enabled": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (_, _, apps) = h.send(get("/api/v1/admin/social-apps", &staff)).await;
    assert!(apps.to_string().contains("meta-app-1"));
    assert!(!apps.to_string().contains("meta-secret"));
    assert!(
        apps["meta_redirect_uri"]
            .as_str()
            .unwrap_or_default()
            .ends_with("/api/v1/connections/meta/callback")
    );

    // Connecting: only the person who started may finish.
    let (s, _, start) = h.send(me("POST", "/connect/meta", None)).await;
    assert_eq!(s, StatusCode::OK, "{start}");
    let url = start["url"].as_str().unwrap_or_default().to_owned();
    assert!(
        url.starts_with(&format!("{}/dialog/oauth", h.social_base)),
        "{url}"
    );
    let state = url::Url::parse(&url)
        .ok()
        .and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "state")
                .map(|(_, v)| v.into_owned())
        })
        .unwrap_or_default();
    let callback = |code: &str| {
        format!(
            "/api/v1/connections/meta/callback?code={code}&state={}",
            urlencoding(&state)
        )
    };
    let (s, headers, _) = h.send(get(&callback("good"), &bob)).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(
        headers[header::LOCATION]
            .to_str()
            .unwrap_or_default()
            .ends_with("meta=failed")
    );
    let (_, headers, _) = h.send(get(&callback("bad"), &alice)).await;
    assert!(
        headers[header::LOCATION]
            .to_str()
            .unwrap_or_default()
            .ends_with("meta=failed")
    );
    let (_, headers, _) = h.send(get(&callback("good"), &alice)).await;
    assert!(
        headers[header::LOCATION]
            .to_str()
            .unwrap_or_default()
            .ends_with("meta=connected"),
        "{headers:?}"
    );
    let (_, _, page) = h.send(get(&base, &alice)).await;
    let accounts = page["accounts"].as_array().cloned().unwrap_or_default();
    // The Page, its Instagram account, and the business's WhatsApp number.
    assert_eq!(accounts.len(), 3, "{page}");
    let account = |platform: &str| {
        accounts
            .iter()
            .find(|a| a["platform"] == platform)
            .map(id)
            .unwrap_or_default()
    };
    let (fb, ig) = (account("facebook"), account("instagram"));
    assert!(accounts.iter().any(|a| a["name"] == "@shop"));
    // WhatsApp takes messages only, no posts.
    let (s, _, body) = h
        .send(me(
            "POST",
            "/posts",
            Some(json!({ "account_ids": [account("whatsapp")], "body": "Hello" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // Instagram needs a picture; only real pictures are kept.
    let (s, _, body) = h
        .send(me(
            "POST",
            "/posts",
            Some(json!({ "account_ids": [fb, ig], "body": "Eid sale!" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["details"]["fields"][0]["field"], "media_id");
    let (s, _, body) = h
        .send(upload_file(
            &format!("{base}/media"),
            b"<svg onload=alert(1)>",
            &alice,
            &alice_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let png = b"\x89PNG\r\n\x1a\nfake picture bytes".to_vec();
    let (s, _, media) = h
        .send(upload_file(
            &format!("{base}/media"),
            &png,
            &alice,
            &alice_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{media}");
    let media_id = id(&media);
    let (s, _, pic) = h
        .send_text(get(&format!("{base}/media/{media_id}"), &alice))
        .await;
    assert_eq!(s, StatusCode::OK, "{pic}");
    let (s, _, _) = h
        .send_text(get(&format!("{base}/media/{media_id}"), &bob))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "another person can't see it");

    // A post waits for approval, and the owner is told.
    let (s, _, created) = h
        .send(me("POST", "/posts", Some(json!({ "account_ids": [fb, ig], "body": "Eid sale! 20% off", "media_id": media_id }))))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{created}");
    let posts = created["posts"].as_array().cloned().unwrap_or_default();
    assert_eq!(posts.len(), 2);
    assert!(posts.iter().all(|p| p["status"] == "pending"));
    let (_, _, waiting) = h
        .send(get(&format!("{base}/posts?filter=pending"), &alice))
        .await;
    assert_eq!(waiting["posts"].as_array().map(Vec::len), Some(2));
    let (_, _, notes) = h.send(get("/api/v1/notifications", &alice)).await;
    assert!(notes.to_string().contains("post_waiting"), "{notes}");

    // Approve one, decline the other; a declined post can't be approved.
    let fb_post = posts
        .iter()
        .find(|p| p["platform"] == "facebook")
        .map(id)
        .unwrap_or_default();
    let ig_post = posts
        .iter()
        .find(|p| p["platform"] == "instagram")
        .map(id)
        .unwrap_or_default();
    let decide = |post: &str, decision: &str| {
        me(
            "POST",
            &format!("/posts/{post}/decision"),
            Some(json!({ "decision": decision })),
        )
    };
    let (s, _, body) = h.send(decide(&ig_post, "approve")).await;
    assert_eq!(body["status"], "approved", "{s} {body}");
    let (_, _, body) = h.send(decide(&fb_post, "decline")).await;
    assert_eq!(body["status"], "declined");
    let (s, _, _) = h.send(decide(&fb_post, "approve")).await;
    assert_eq!(s, StatusCode::CONFLICT);

    // Facebook posts automatically from now on.
    let (s, _, _) = h
        .send(me(
            "PATCH",
            &format!("/accounts/{fb}"),
            Some(json!({ "auto_post": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, _, created) = h
        .send(me(
            "POST",
            "/posts",
            Some(json!({ "account_ids": [fb], "body": "New stock arrived" })),
        ))
        .await;
    assert_eq!(created["posts"][0]["status"], "approved", "{created}");
    let later = (time::OffsetDateTime::now_utc() + time::Duration::days(1))
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default();
    let (_, _, scheduled) = h
        .send(me(
            "POST",
            "/posts",
            Some(json!({ "account_ids": [fb], "body": "Tomorrow", "scheduled_at": later })),
        ))
        .await;
    assert_eq!(scheduled["posts"][0]["status"], "approved", "{scheduled}");

    // The worker publishes what is due (not tomorrow's).
    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let http = ai::azure::http_client(Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e}"));
    let endpoints = social::Endpoints::at(&h.social_base);
    let env = dhabok_api::social_runner::SocialEnv {
        pool: &h.pool,
        admin_pool: &h.admin_pool,
        secrets: &secrets,
        http: &http,
        endpoints: &endpoints,
        public_url: ORIGIN,
    };
    assert_eq!(dhabok_api::social_runner::publish_pass(env).await, 2);
    assert_eq!(dhabok_api::social_runner::publish_pass(env).await, 0);
    let (_, _, published) = h
        .send(get(&format!("{base}/posts?filter=published"), &alice))
        .await;
    let published = published["posts"].as_array().cloned().unwrap_or_default();
    assert_eq!(published.len(), 2, "{published:?}");
    assert!(published.iter().any(|p| {
        p["external_url"]
            .as_str()
            .is_some_and(|u| u.starts_with("https://instagram.example/p/"))
    }));

    // Meta fetched the picture through a signed address that needs no session.
    let image_url = META_IMAGE_URL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_default();
    let path = image_url
        .strip_prefix(ORIGIN)
        .unwrap_or_default()
        .to_owned();
    assert!(
        path.starts_with("/api/v1/public/social-media/"),
        "{image_url}"
    );
    let req = Request::builder()
        .uri(&path)
        .body(Body::empty())
        .unwrap_or_default();
    let (s, headers, _) = h.send_text(req).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/png");
    let req = Request::builder()
        .uri("/api/v1/public/social-media/forged")
        .body(Body::empty())
        .unwrap_or_default();
    let (s, _, _) = h.send_text(req).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Results and comments come back; replies go out.
    assert_eq!(dhabok_api::social_runner::sync_pass(env).await, 2);
    assert_eq!(
        dhabok_api::social_runner::sync_pass(env).await,
        0,
        "not again within 15 minutes"
    );
    let (_, _, published) = h
        .send(get(&format!("{base}/posts?filter=published"), &alice))
        .await;
    assert!(
        published.to_string().contains("\"likes\":11"),
        "{published}"
    );
    let (_, _, comments) = h.send(get(&format!("{base}/comments"), &alice)).await;
    let comments = comments["comments"].as_array().cloned().unwrap_or_default();
    assert_eq!(comments.len(), 2, "{comments:?}");
    let rahim = comments
        .iter()
        .find(|c| c["author"] == "Rahim")
        .map(id)
        .unwrap_or_default();
    let (s, _, sent) = h
        .send(me(
            "POST",
            &format!("/comments/{rahim}/reply"),
            Some(json!({ "body": "500 taka. Inbox us!" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{sent}");
    assert_eq!(sent["comment"]["reply_status"], "sent");
    let (s, _, _) = h
        .send(me(
            "POST",
            &format!("/comments/{rahim}/reply"),
            Some(json!({ "body": "again" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);

    // A refused token marks the account for reconnecting.
    let (_, _, created) = h
        .send(me(
            "POST",
            "/posts",
            Some(json!({ "account_ids": [fb], "body": "EXPIRE now" })),
        ))
        .await;
    assert_eq!(created["posts"][0]["status"], "approved");
    assert_eq!(dhabok_api::social_runner::publish_pass(env).await, 1);
    let (_, _, page) = h.send(get(&base, &alice)).await;
    let fb_status = page["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["platform"] == "facebook")
        .map(|a| a["status"].clone());
    assert_eq!(fb_status, Some(json!("reconnect")), "{page}");
    let (_, _, problems) = h
        .send(get(&format!("{base}/posts?filter=problems"), &alice))
        .await;
    assert_eq!(
        problems["posts"][0]["error_code"], "reconnect",
        "{problems}"
    );

    // Another organization sees none of it.
    let (s, _, _) = h.send(get(&format!("{base}/posts"), &bob)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    h.drop().await;
}

fn urlencoding(raw: &str) -> String {
    url::form_urlencoded::byte_serialize(raw.as_bytes()).collect()
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn inbox_takes_messenger_and_whatsapp_messages() {
    let h = Harness::new().await;
    let endpoint = fake_azure().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let as_alice = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &alice, Some(&alice_csrf))
    };
    let (_, _, org) = h
        .send(as_alice(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Inbox Shop" })),
        ))
        .await;
    let tenant = id(&org);
    for module in ["agents", "social"] {
        let (s, _, b) = h
            .send(admin(
                "PUT",
                &format!("/api/v1/admin/tenants/{tenant}/modules/{module}"),
                None,
            ))
            .await;
        assert!(s.is_success(), "{b}");
    }
    let (_, _, provider) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY })),
        ))
        .await;
    let (s, _, b) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(json!({
                "provider_id": id(&provider), "deployment": "gpt-5-mini", "name": "gpt-5-mini",
                "enabled": true, "is_default": true, "input_price": "0.25", "output_price": "2",
                "max_output_tokens": 4000,
            })),
        ))
        .await;
    assert!(s.is_success(), "{b}");
    let (_, _, workspaces) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/workspaces"), &alice))
        .await;
    let base = format!("/api/v1/tenants/{tenant}/workspaces/{}", id(&workspaces[0]));
    let (s, _, agent) = h
        .send(as_alice(
            "POST",
            &format!("{base}/agents"),
            Some(json!({ "name": "Helper", "instructions": "Help shop customers." })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{agent}");
    let (s, _, widget) = h
        .send(as_alice(
            "POST",
            &format!("{base}/chat-widgets"),
            Some(
                json!({ "agent_id": id(&agent), "name": "Shop help", "greeting": "Hi!",
                          "allowed_origins": [], "daily_credit_cap": 50.0 }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{widget}");

    // Staff save the Meta app; Admin shows the webhook and its verify token.
    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/social-apps/meta",
            Some(json!({ "app_id": "meta-app-1", "app_secret": "meta-secret", "enabled": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (_, _, apps) = h.send(get("/api/v1/admin/social-apps", &staff)).await;
    let verify = apps["meta_verify_token"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(verify, social::messaging::verify_token("meta-secret"));
    assert!(
        apps["meta_webhook_url"]
            .as_str()
            .unwrap_or_default()
            .ends_with("/api/v1/webhooks/meta")
    );
    let check = |token: &str| {
        Request::builder()
            .uri(format!(
                "/api/v1/webhooks/meta?hub.mode=subscribe&hub.verify_token={token}&hub.challenge=1158201444"
            ))
            .body(Body::empty())
            .unwrap_or_default()
    };
    let (s, _, challenge) = h.send(check(&verify)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(challenge, json!(1_158_201_444));
    let (s, _, _) = h.send(check("wrong-token-wrong-token-wrong-tok")).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Alice connects the Page and the WhatsApp number.
    let social_base = format!("/api/v1/tenants/{tenant}/social");
    let (s, _, start) = h
        .send(as_alice(
            "POST",
            &format!("{social_base}/connect/meta"),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{start}");
    let state = url::Url::parse(start["url"].as_str().unwrap_or_default())
        .ok()
        .and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "state")
                .map(|(_, v)| v.into_owned())
        })
        .unwrap_or_default();
    let (_, headers, _) = h
        .send(get(
            &format!(
                "/api/v1/connections/meta/callback?code=good&state={}",
                urlencoding(&state)
            ),
            &alice,
        ))
        .await;
    assert!(
        headers[header::LOCATION]
            .to_str()
            .unwrap_or_default()
            .ends_with("meta=connected")
    );
    let (_, _, page) = h.send(get(&social_base, &alice)).await;
    assert_eq!(page["chat_boxes"][0]["name"], "Shop help", "{page}");
    let account = |platform: &str| {
        page["accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| a["platform"] == platform)
            .map(id)
            .unwrap_or_default()
    };
    let (fb, wa) = (account("facebook"), account("whatsapp"));
    // Messages come in only once a chat box answers them.
    let webhook = |body: &Value, secret: &str| {
        let bytes = body.to_string().into_bytes();
        Request::builder()
            .method("POST")
            .uri("/api/v1/webhooks/meta")
            .header(header::CONTENT_TYPE, "application/json")
            .header(
                "x-hub-signature-256",
                social::messaging::sign(secret, &bytes),
            )
            .body(Body::from(bytes))
            .unwrap_or_default()
    };
    let messenger = |mid: &str, text: &str| {
        json!({ "object": "page", "entry": [{ "id": "page1", "messaging": [
            { "sender": { "id": "U77" }, "recipient": { "id": "page1" },
              "message": { "mid": mid, "text": text } }] }] })
    };
    let inbox_path = format!("{base}/visitor-conversations");
    let (s, _, _) = h
        .send(webhook(&messenger("m0", "Before"), "meta-secret"))
        .await;
    assert_eq!(s, StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        h.send(get(&inbox_path, &alice)).await.2["conversations"],
        json!([])
    );
    let (s, _, b) = h
        .send(as_alice(
            "PATCH",
            &format!("{social_base}/accounts/{fb}"),
            Some(json!({ "chat_widget_id": Uuid::now_v7() })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    for account in [&fb, &wa] {
        let (s, _, b) = h
            .send(as_alice(
                "PATCH",
                &format!("{social_base}/accounts/{account}"),
                Some(json!({ "chat_widget_id": id(&widget) })),
            ))
            .await;
        assert_eq!(s, StatusCode::NO_CONTENT, "{b}");
    }

    // Unsigned deliveries are refused; signed ones come in and are answered.
    let (s, _, _) = h
        .send(webhook(&messenger("m1", "Hi"), "not-the-secret"))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = h
        .send(webhook(&messenger("m1", "Do you deliver?"), "meta-secret"))
        .await;
    assert_eq!(s, StatusCode::OK);
    let mut conversation = Value::Null;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let list = h.send(get(&inbox_path, &alice)).await.2;
        if let Some(c) = list["conversations"].as_array().and_then(|c| c.first()) {
            let (_, _, full) = h
                .send(get(
                    &format!("{base}/visitor-conversations/{}", id(c)),
                    &alice,
                ))
                .await;
            if full["messages"].as_array().map_or(0, Vec::len) == 2 {
                conversation = full;
                break;
            }
        }
    }
    assert_eq!(
        conversation["item"]["channel"], "facebook",
        "{conversation}"
    );
    assert_eq!(conversation["messages"][0]["body"], "Do you deliver?");
    assert_eq!(conversation["messages"][1]["author"], "agent");
    assert_eq!(conversation["messages"][1]["delivery"], "pending");
    // The same delivery again is stored once.
    let (s, _, _) = h
        .send(webhook(&messenger("m1", "Do you deliver?"), "meta-secret"))
        .await;
    assert_eq!(s, StatusCode::OK);

    // The worker sends the answer back through the Page.
    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let http = ai::azure::http_client(Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e}"));
    let endpoints = social::Endpoints::at(&h.social_base);
    let env = dhabok_api::social_runner::SocialEnv {
        pool: &h.pool,
        admin_pool: &h.admin_pool,
        secrets: &secrets,
        http: &http,
        endpoints: &endpoints,
        public_url: ORIGIN,
    };
    assert_eq!(dhabok_api::social_runner::send_pass(env).await, 1);
    assert_eq!(dhabok_api::social_runner::send_pass(env).await, 0);
    assert!(
        meta_sent()
            .iter()
            .any(|(a, to, text)| a == "page1" && to == "U77" && text.contains("DO YOU DELIVER?")),
        "{:?}",
        meta_sent()
    );
    let conv_path = format!(
        "{base}/visitor-conversations/{}",
        conversation["item"]["id"].as_str().unwrap_or_default()
    );
    let (_, _, full) = h.send(get(&conv_path, &alice)).await;
    assert_eq!(full["messages"].as_array().map_or(0, Vec::len), 2, "{full}");
    assert_eq!(full["messages"][1]["delivery"], "sent");

    // A person's answer after the 24-hour window fails, and says why.
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{conv_path}/reply"),
            Some(json!({ "body": "Sorry, LATE answer" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(dhabok_api::social_runner::send_pass(env).await, 1);
    let (_, _, full) = h.send(get(&conv_path, &alice)).await;
    assert_eq!(full["messages"][2]["delivery"], "failed", "{full}");
    assert_eq!(full["messages"][2]["delivery_error"], "outside_window");

    // WhatsApp: the person's name and number come along; a person answers.
    let whatsapp = json!({ "object": "whatsapp_business_account", "entry": [{ "id": "waba1", "changes": [{
        "field": "messages", "value": {
            "metadata": { "phone_number_id": "wa1" },
            "contacts": [{ "wa_id": "8801700000001", "profile": { "name": "Rahim" } }],
            "messages": [{ "from": "8801700000001", "id": "wamid.in1", "type": "text",
                           "text": { "body": "I want a person" } }] } }] }] });
    let (s, _, _) = h.send(webhook(&whatsapp, "meta-secret")).await;
    assert_eq!(s, StatusCode::OK);
    let mut wa_item = Value::Null;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let list = h.send(get(&inbox_path, &alice)).await.2;
        if let Some(c) = list["conversations"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["channel"] == "whatsapp")
        {
            wa_item = c.clone();
            break;
        }
    }
    assert_eq!(wa_item["visitor_name"], "Rahim", "{wa_item}");
    assert_eq!(wa_item["visitor_contact"], "+8801700000001");
    let (s, _, b) = h
        .send(as_alice(
            "POST",
            &format!("{base}/visitor-conversations/{}/reply", id(&wa_item)),
            Some(json!({ "body": "Hello Rahim, this is Alice." })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    // The worker may also send the team member's earlier answer.
    assert!(dhabok_api::social_runner::send_pass(env).await >= 1);
    assert!(
        meta_sent().iter().any(|(a, to, text)| a == "wa1"
            && to == "8801700000001"
            && text == "Hello Rahim, this is Alice."),
        "{:?}",
        meta_sent()
    );
    let (fb_count,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM visitor_messages WHERE external_id = 'm1'")
            .fetch_one(&h.owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(fb_count, 1);
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn social_posts_to_linkedin_and_x() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (_, _, org) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Posting Shop" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    let tenant = id(&org);
    let base = format!("/api/v1/tenants/{tenant}/social");
    let me = |method: &'static str, path: &str, body: Option<Value>| {
        authed(
            method,
            &format!("{base}{path}"),
            body,
            &alice,
            Some(&alice_csrf),
        )
    };
    let (s, _, b) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/social"),
            None,
        ))
        .await;
    assert!(s.is_success(), "{b}");

    // Not set up yet.
    let (s, _, page) = h.send(get(&base, &alice)).await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert_eq!(
        (
            page["linkedin_available"].clone(),
            page["x_available"].clone()
        ),
        (json!(false), json!(false))
    );
    let (s, _, b) = h.send(me("POST", "/connect/x", None)).await;
    assert_eq!(s, StatusCode::CONFLICT, "{b}");
    let (s, _, _) = h.send(me("POST", "/connect/myspace", None)).await;
    assert!(s.is_client_error());

    for (provider, client, secret) in [
        ("linkedin", "li-client", "li-secret"),
        ("x", "x-client", "x-secret"),
    ] {
        let (s, _, b) = h
            .send(admin(
                "PUT",
                &format!("/api/v1/admin/social-apps/{provider}"),
                Some(json!({ "app_id": client, "app_secret": secret, "enabled": true })),
            ))
            .await;
        assert_eq!(s, StatusCode::OK, "{b}");
    }
    let (_, _, apps) = h.send(get("/api/v1/admin/social-apps", &staff)).await;
    assert!(
        apps["x_redirect_uri"]
            .as_str()
            .unwrap_or_default()
            .ends_with("/api/v1/connections/x/callback")
    );
    assert!(
        apps["linkedin_redirect_uri"]
            .as_str()
            .unwrap_or_default()
            .ends_with("/api/v1/connections/linkedin/callback")
    );

    // Connect both.
    for (provider, prefix) in [
        (
            "linkedin",
            format!("{}/li/oauth/v2/authorization", h.social_base),
        ),
        ("x", format!("{}/x/i/oauth2/authorize", h.social_base)),
    ] {
        let (s, _, start) = h
            .send(me("POST", &format!("/connect/{provider}"), None))
            .await;
        assert_eq!(s, StatusCode::OK, "{start}");
        let url = start["url"].as_str().unwrap_or_default().to_owned();
        assert!(url.starts_with(&prefix), "{url}");
        if provider == "x" {
            assert!(url.contains("code_challenge="), "{url}");
        }
        let state = url::Url::parse(&url)
            .ok()
            .and_then(|u| {
                u.query_pairs()
                    .find(|(k, _)| k == "state")
                    .map(|(_, v)| v.into_owned())
            })
            .unwrap_or_default();
        let (_, headers, _) = h
            .send(get(
                &format!(
                    "/api/v1/connections/{provider}/callback?code=bad&state={}",
                    urlencoding(&state)
                ),
                &alice,
            ))
            .await;
        assert!(
            headers[header::LOCATION]
                .to_str()
                .unwrap_or_default()
                .ends_with(&format!("{provider}=failed"))
        );
        let (_, headers, _) = h
            .send(get(
                &format!(
                    "/api/v1/connections/{provider}/callback?code=good&state={}",
                    urlencoding(&state)
                ),
                &alice,
            ))
            .await;
        assert!(
            headers[header::LOCATION]
                .to_str()
                .unwrap_or_default()
                .ends_with(&format!("{provider}=connected")),
            "{headers:?}"
        );
    }
    let (_, _, page) = h.send(get(&base, &alice)).await;
    let accounts = page["accounts"].as_array().cloned().unwrap_or_default();
    let account = |platform: &str| {
        accounts
            .iter()
            .find(|a| a["platform"] == platform)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(account("linkedin")["name"], "Nusrat Jahan", "{page}");
    assert_eq!(account("x")["name"], "@shopbd");
    let (li, x) = (id(&account("linkedin")), id(&account("x")));

    // X takes 280 characters at most.
    let (s, _, b) = h
        .send(me(
            "POST",
            "/posts",
            Some(json!({ "account_ids": [x], "body": "a".repeat(281) })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, created) = h
        .send(me(
            "POST",
            "/posts",
            Some(json!({ "account_ids": [li, x], "body": "New arrivals this week!" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{created}");
    for p in created["posts"].as_array().into_iter().flatten() {
        let (s, _, b) = h
            .send(me(
                "POST",
                &format!("/posts/{}/decision", id(p)),
                Some(json!({ "decision": "approve" })),
            ))
            .await;
        assert!(s.is_success(), "{b}");
    }

    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let http = ai::azure::http_client(Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e}"));
    let endpoints = social::Endpoints::at(&h.social_base);
    let env = dhabok_api::social_runner::SocialEnv {
        pool: &h.pool,
        admin_pool: &h.admin_pool,
        secrets: &secrets,
        http: &http,
        endpoints: &endpoints,
        public_url: ORIGIN,
    };
    assert_eq!(dhabok_api::social_runner::publish_pass(env).await, 2);
    let (_, _, posts) = h.send(get(&format!("{base}/posts"), &alice)).await;
    let posts = posts["posts"].as_array().cloned().unwrap_or_default();
    let url_of = |platform: &str| {
        posts
            .iter()
            .find(|p| p["platform"] == platform)
            .map(|p| (p["status"].clone(), p["external_url"].clone()))
            .unwrap_or_default()
    };
    assert_eq!(
        url_of("linkedin"),
        (
            json!("published"),
            json!("https://www.linkedin.com/feed/update/urn:li:share:7001/")
        ),
        "{posts:?}"
    );
    assert_eq!(
        url_of("x"),
        (json!("published"), json!("https://x.com/i/web/status/1900"))
    );

    // The X token ran out: the worker refreshes it, keeps the new one, and
    // reads the post's results.
    let stale = social::x::Tokens {
        access: "x-access-1".into(),
        refresh: "x-refresh-1".into(),
        expires_at: 0,
    };
    let sealed = secrets
        .seal(
            stale.to_text().as_bytes(),
            &tenancy::social::token_context(
                Uuid::parse_str(&tenant).unwrap_or_default(),
                "x",
                "xuser1",
            ),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    sqlx::query("UPDATE social_accounts SET token_sealed = $1 WHERE platform = 'x'")
        .bind(&sealed)
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    dhabok_api::social_runner::sync_pass(env).await;
    let (likes, shares, kept): (i64, i64, Vec<u8>) = sqlx::query_as(
        "SELECT p.likes, p.shares, a.token_sealed FROM social_posts p
           JOIN social_accounts a ON a.id = p.account_id WHERE a.platform = 'x'",
    )
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((likes, shares), (5, 2));
    let kept = secrets
        .open(
            &kept,
            &tenancy::social::token_context(
                Uuid::parse_str(&tenant).unwrap_or_default(),
                "x",
                "xuser1",
            ),
        )
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|t| social::x::Tokens::parse(&t));
    assert_eq!(kept.map(|t| t.refresh), Some("x-refresh-2".to_owned()));
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn social_posts_videos_to_youtube_and_tiktok() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (_, _, org) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Video Shop" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    let tenant = id(&org);
    let base = format!("/api/v1/tenants/{tenant}/social");
    let me = |method: &'static str, path: &str, body: Option<Value>| {
        authed(
            method,
            &format!("{base}{path}"),
            body,
            &alice,
            Some(&alice_csrf),
        )
    };
    let (s, _, b) = h
        .send(admin(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/social"),
            None,
        ))
        .await;
    assert!(s.is_success(), "{b}");
    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/connectors/google",
            Some(json!({ "client_id": "g-client", "client_secret": "g-secret", "enabled": true })),
        ))
        .await;
    assert!(s.is_success(), "{b}");
    let (s, _, b) = h
        .send(admin(
            "PUT",
            "/api/v1/admin/social-apps/tiktok",
            Some(json!({ "app_id": "tt-key", "app_secret": "tt-secret", "enabled": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (_, _, page) = h.send(get(&base, &alice)).await;
    assert_eq!(
        (
            page["youtube_available"].clone(),
            page["tiktok_available"].clone()
        ),
        (json!(true), json!(true))
    );

    for (provider, prefix) in [
        ("youtube", format!("{}/yt/o/oauth2/v2/auth", h.social_base)),
        ("tiktok", format!("{}/tt/v2/auth/authorize/", h.social_base)),
    ] {
        let (s, _, start) = h
            .send(me("POST", &format!("/connect/{provider}"), None))
            .await;
        assert_eq!(s, StatusCode::OK, "{start}");
        let url = start["url"].as_str().unwrap_or_default().to_owned();
        assert!(url.starts_with(&prefix), "{url}");
        let state = url::Url::parse(&url)
            .ok()
            .and_then(|u| {
                u.query_pairs()
                    .find(|(k, _)| k == "state")
                    .map(|(_, v)| v.into_owned())
            })
            .unwrap_or_default();
        let (_, headers, _) = h
            .send(get(
                &format!(
                    "/api/v1/connections/{provider}/callback?code=good&state={}",
                    urlencoding(&state)
                ),
                &alice,
            ))
            .await;
        assert!(
            headers[header::LOCATION]
                .to_str()
                .unwrap_or_default()
                .ends_with(&format!("{provider}=connected")),
            "{headers:?}"
        );
    }
    let (_, _, page) = h.send(get(&base, &alice)).await;
    let accounts = page["accounts"].as_array().cloned().unwrap_or_default();
    let account = |platform: &str| {
        accounts
            .iter()
            .find(|a| a["platform"] == platform)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(account("youtube")["name"], "Shop TV", "{page}");
    assert_eq!(account("tiktok")["name"], "Shop BD");
    let (yt, tt) = (id(&account("youtube")), id(&account("tiktok")));

    // YouTube needs a video; videos are checked by their first bytes.
    let png = b"\x89PNG\r\n\x1a\nfake picture bytes".to_vec();
    let (_, _, picture) = h
        .send(upload_file(
            &format!("{base}/media"),
            &png,
            &alice,
            &alice_csrf,
        ))
        .await;
    let (s, _, b) = h
        .send(me(
            "POST",
            "/posts",
            Some(json!({ "account_ids": [yt], "body": "Eid", "media_id": id(&picture) })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    assert_eq!(
        b["error"]["details"]["fields"][0]["code"], "video_required",
        "{b}"
    );
    let (s, _, video) = h
        .send(upload_file(
            &format!("{base}/media"),
            FAKE_MP4,
            &alice,
            &alice_csrf,
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{video}");
    let (s, _, created) = h
        .send(me(
            "POST",
            "/posts",
            Some(
                json!({ "account_ids": [yt, tt], "body": "Eid collection\nNew colours in store.",
                          "media_id": id(&video) }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{created}");
    for p in created["posts"].as_array().into_iter().flatten() {
        let (s, _, b) = h
            .send(me(
                "POST",
                &format!("/posts/{}/decision", id(p)),
                Some(json!({ "decision": "approve" })),
            ))
            .await;
        assert!(s.is_success(), "{b}");
    }

    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let http = ai::azure::http_client(Duration::from_secs(10)).unwrap_or_else(|e| panic!("{e}"));
    let endpoints = social::Endpoints::at(&h.social_base);
    // The stand-in also serves the site's signed picture/video address.
    let env = dhabok_api::social_runner::SocialEnv {
        pool: &h.pool,
        admin_pool: &h.admin_pool,
        secrets: &secrets,
        http: &http,
        endpoints: &endpoints,
        public_url: &h.social_base,
    };
    assert_eq!(dhabok_api::social_runner::publish_pass(env).await, 2);
    let (_, _, posts) = h.send(get(&format!("{base}/posts"), &alice)).await;
    let posts = posts["posts"].as_array().cloned().unwrap_or_default();
    let of = |platform: &str| {
        posts
            .iter()
            .find(|p| p["platform"] == platform)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(of("youtube")["status"], "published", "{posts:?}");
    assert_eq!(
        of("youtube")["external_url"],
        "https://www.youtube.com/watch?v=vid1"
    );
    assert_eq!(of("tiktok")["status"], "published", "{posts:?}");
    dhabok_api::social_runner::sync_pass(env).await;
    let (_, _, posts) = h.send(get(&format!("{base}/posts"), &alice)).await;
    let yt_post = posts["posts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["platform"] == "youtube")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(
        (yt_post["likes"].clone(), yt_post["comments"].clone()),
        (json!(9), json!(3))
    );
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn shop_sells_with_cash_card_and_bkash() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (_, _, org) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Rahim Fashion" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    let tenant = id(&org);
    let base = format!("/api/v1/tenants/{tenant}/shop");
    let me = |method: &'static str, path: &str, body: Option<Value>| {
        authed(
            method,
            &format!("{base}{path}"),
            body,
            &alice,
            Some(&alice_csrf),
        )
    };
    let public = |method: &str, path: &str, body: Option<Value>| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("origin", ORIGIN)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap_or_default()
    };

    // The module is off until Dhabok switches it on.
    let (s, _, _) = h.send(get(&base, &alice)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, b) = h
        .send(authed(
            "PUT",
            &format!("/api/v1/admin/tenants/{tenant}/modules/shop"),
            None,
            &staff,
            Some(&staff_csrf),
        ))
        .await;
    assert!(s.is_success(), "{b}");
    let (s, _, page) = h.send(get(&base, &alice)).await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert!(page["shop"].is_null());
    assert_eq!(page["rights"]["manage"], true);

    // Settings: at least one way to pay; secrets are never returned.
    let (s, _, b) = h
        .send(me(
            "PUT",
            "",
            Some(json!({ "name": "Rahim Fashion", "cod_enabled": false })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, b) = h
        .send(me(
            "PUT",
            "",
            Some(
                json!({ "name": "Rahim Fashion", "cod_enabled": true, "bkash_enabled": true,
                          "bkash_app_key": "bk-key", "bkash_app_secret": "bk-secret" }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, shop) = h
        .send(me(
            "PUT",
            "",
            Some(json!({
                "name": "Rahim Fashion", "about": "Panjabi and shirts", "open": true,
                "delivery_fee": "60", "contact_phone": "01711000000", "cod_enabled": true,
                "sslcommerz_enabled": true, "sslcommerz_store_id": FAKE_STORE_ID,
                "sslcommerz_store_password": FAKE_STORE_PASSWORD,
                "bkash_enabled": true, "bkash_app_key": "bk-key", "bkash_app_secret": "bk-secret",
                "bkash_username": "bk-user", "bkash_password": "bk-pass",
            })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{shop}");
    assert_eq!(shop["has_sslcommerz_secret"], true);
    assert_eq!(shop["has_bkash_secret"], true);
    assert_eq!(shop["delivery_fee"], "60.00");
    assert!(
        !shop.to_string().contains("bk-secret") && !shop.to_string().contains(FAKE_STORE_PASSWORD)
    );
    let key = shop["public_key"].as_str().unwrap_or_default().to_owned();

    // Products, one with counted stock and a picture.
    let (s, _, shirt) = h
        .send(me(
            "POST",
            "/products",
            Some(json!({ "name": "Eid panjabi", "price": "500", "stock": 2 })),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{shirt}");
    let (_, _, cap) = h
        .send(me(
            "POST",
            "/products",
            Some(json!({ "name": "Cap", "price": "120.50" })),
        ))
        .await;
    let (s, _, b) = h
        .send(me(
            "POST",
            "/products",
            Some(json!({ "name": "Free", "price": "0" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let png = b"\x89PNG\r\n\x1a\nfake picture bytes".to_vec();
    let req = Request::builder()
        .method("PUT")
        .uri(format!("{base}/products/{}/image", id(&shirt)))
        .header("origin", ORIGIN)
        .header(header::COOKIE, format!("dhabok_session={alice}"))
        .header("x-csrf-token", &alice_csrf)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(Body::from(png.clone()))
        .unwrap_or_default();
    let (s, _, b) = h.send(req).await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{b}");

    // The storefront, with no session.
    let (s, _, front) = h
        .send(public("GET", &format!("/api/v1/public/shops/{key}"), None))
        .await;
    assert_eq!(s, StatusCode::OK, "{front}");
    assert_eq!(front["products"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        front["payment_methods"],
        json!(["cod", "sslcommerz", "bkash"])
    );
    let (s, _, _) = h
        .send(public(
            "GET",
            &format!("/api/v1/public/shops/{key}/products/{}/image", id(&shirt)),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = h
        .send(public(
            "GET",
            "/api/v1/public/shops/not-a-real-shop-key-xxxx",
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let order = |method: &str, items: Value| {
        public(
            "POST",
            &format!("/api/v1/public/shops/{key}/orders"),
            Some(
                json!({ "name": "Karim", "phone": "01811000000", "address": "Road 5, Dhanmondi",
                          "payment_method": method, "items": items }),
            ),
        )
    };
    // More than in stock.
    let (s, _, b) = h
        .send(order(
            "cod",
            json!([{ "product_id": id(&shirt), "quantity": 3 }]),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    // Cash on delivery: 500 + 2 × 120.50 + 60 delivery.
    let (s, _, cod) = h
        .send(order(
            "cod",
            json!([{ "product_id": id(&shirt), "quantity": 1 }, { "product_id": id(&cap), "quantity": 2 }]),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cod}");
    assert_eq!(
        (cod["number"].clone(), cod["total"].clone()),
        (json!(1), json!("801.00"))
    );
    let token = |v: &Value| v["buyer_token"].as_str().unwrap_or_default().to_owned();
    let (s, _, b) = h
        .send(public(
            "POST",
            &format!("/api/v1/public/shop-orders/{}/pay", token(&cod)),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{b}");

    // Card (SSLCommerz): a forged validation id doesn't pay; the real one does.
    let (_, _, card) = h
        .send(order(
            "sslcommerz",
            json!([{ "product_id": id(&shirt), "quantity": 1 }]),
        ))
        .await;
    assert_eq!(card["total"], "560.00", "{card}");
    let (s, _, start) = h
        .send(public(
            "POST",
            &format!("/api/v1/public/shop-orders/{}/pay", token(&card)),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{start}");
    assert!(
        start["redirect_url"]
            .as_str()
            .is_some_and(|u| u.contains("sslcommerz.test"))
    );
    let cb = format!("/api/v1/payments/callbacks/shop/{}/sslcommerz", id(&card));
    let (s, headers, _) = h
        .send(provider_form(&format!("{cb}/success"), "val_id=FORGED"))
        .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(
        headers[header::LOCATION]
            .to_str()
            .unwrap_or_default()
            .ends_with("payment=failed")
    );
    let (s, headers, _) = h
        .send(provider_form(
            &format!("{cb}/success"),
            &format!("val_id=VAL-{}", id(&card)),
        ))
        .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let location = headers[header::LOCATION]
        .to_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(
        location,
        format!("{ORIGIN}/shop/{key}/orders/{}?payment=paid", token(&card))
    );
    let (_, _, seen) = h
        .send(public(
            "GET",
            &format!("/api/v1/public/shop-orders/{}", token(&card)),
            None,
        ))
        .await;
    assert_eq!(seen["payment_status"], "paid", "{seen}");
    assert_eq!(seen["shop_name"], "Rahim Fashion");

    // bKash: only this order's payment counts; executing it pays.
    let (_, _, bk) = h
        .send(order(
            "bkash",
            json!([{ "product_id": id(&cap), "quantity": 1 }]),
        ))
        .await;
    let (s, _, start) = h
        .send(public(
            "POST",
            &format!("/api/v1/public/shop-orders/{}/pay", token(&bk)),
            None,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{start}");
    let back = format!("/api/v1/payments/callbacks/shop/{}/bkash", id(&bk));
    let (_, headers, _) = h
        .send(public(
            "GET",
            &format!("{back}?paymentID=BKsomeoneelse&status=success"),
            None,
        ))
        .await;
    assert!(
        headers[header::LOCATION]
            .to_str()
            .unwrap_or_default()
            .ends_with("payment=failed")
    );
    let (_, headers, _) = h
        .send(public(
            "GET",
            &format!("{back}?paymentID=BK{}&status=success", id(&bk)),
            None,
        ))
        .await;
    assert!(
        headers[header::LOCATION]
            .to_str()
            .unwrap_or_default()
            .ends_with("payment=paid"),
        "{headers:?}"
    );

    // The organization sees the orders and moves them along.
    let (_, _, list) = h.send(get(&format!("{base}/orders"), &alice)).await;
    let orders = list["orders"].as_array().cloned().unwrap_or_default();
    assert_eq!(orders.len(), 3, "{list}");
    let bk_view = orders
        .iter()
        .find(|o| o["id"] == bk["id"])
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(bk_view["payment_status"], "paid");
    assert!(
        bk_view["payment_reference"]
            .as_str()
            .is_some_and(|r| r.starts_with("TRX"))
    );
    let (_, _, page) = h.send(get(&base, &alice)).await;
    assert_eq!(page["new_orders"], 3);
    let stock = |page: &Value| {
        page["products"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["id"] == shirt["id"])
            .map(|p| p["stock"].clone())
            .unwrap_or(Value::Null)
    };
    assert_eq!(stock(&page), json!(0));
    let (s, _, b) = h
        .send(me(
            "PUT",
            &format!("/orders/{}", id(&cod)),
            Some(json!({ "status": "cancelled" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (_, _, page) = h.send(get(&base, &alice)).await;
    assert_eq!(stock(&page), json!(1));
    let (s, _, _) = h
        .send(me(
            "PUT",
            &format!("/orders/{}", id(&cod)),
            Some(json!({ "status": "shipped" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT);

    // Another organization's member sees nothing.
    let (bob, _) = h.signed_in("bob@example.com").await;
    let (s, _, _) = h.send(get(&base, &bob)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn shop_keeps_products_in_step_with_shopify_and_woocommerce() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (_, _, org) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Rahim" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    let tenant = org["id"].as_str().unwrap_or_default().to_owned();
    let base = format!("/api/v1/tenants/{tenant}/shop");
    let me = |method: &'static str, path: &str, body: Option<Value>| {
        authed(
            method,
            &format!("{base}{path}"),
            body,
            &alice,
            Some(&alice_csrf),
        )
    };
    h.send(authed(
        "PUT",
        &format!("/api/v1/admin/tenants/{tenant}/modules/shop"),
        None,
        &staff,
        Some(&staff_csrf),
    ))
    .await;
    let (s, _, b) = h
        .send(me(
            "PUT",
            "",
            Some(json!({ "name": "Rahim", "cod_enabled": true, "open": true })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");

    // Shopify: only *.myshopify.com, a token needed the first time.
    let (s, _, _) = h
        .send(me(
            "PUT",
            "/connections/shopify",
            Some(json!({ "store_url": "evil.com", "secret": "shpat_good" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _, _) = h
        .send(me(
            "PUT",
            "/connections/shopify",
            Some(json!({ "store_url": "rahim.myshopify.com" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _, c) = h
        .send(me(
            "PUT",
            "/connections/shopify",
            Some(
                json!({ "store_url": "https://Rahim.myshopify.com/admin", "secret": "shpat_good" }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["store_url"], "rahim.myshopify.com");
    assert!(!c.to_string().contains("shpat_good"));
    let (s, _, r) = h.send(me("POST", "/connections/shopify/sync", None)).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["products"], 2, "both pages are read");

    // WooCommerce: a wrong key is reported; the right one reads products.
    let (s, _, _) = h
        .send(me(
            "PUT",
            "/connections/woocommerce",
            Some(json!({ "store_url": h.pay_base, "api_key": "ck_test", "secret": "wrong" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, r) = h
        .send(me("POST", "/connections/woocommerce/sync", None))
        .await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{r}");
    assert_eq!(r["error"]["details"]["reason"], "credentials_rejected");
    let (_, _, page) = h.send(get(&base, &alice)).await;
    let woo = page["connections"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["provider"] == "woocommerce")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(woo["last_error"], "credentials_rejected", "{page}");
    h.send(me(
        "PUT",
        "/connections/woocommerce",
        Some(json!({ "store_url": h.pay_base, "api_key": "ck_test", "secret": "cs_test" })),
    ))
    .await;
    let (s, _, r) = h
        .send(me("POST", "/connections/woocommerce/sync", None))
        .await;
    assert_eq!(
        (s, r["products"].clone()),
        (StatusCode::OK, json!(1)),
        "{r}"
    );

    let (_, _, page) = h.send(get(&base, &alice)).await;
    let products = page["products"].as_array().cloned().unwrap_or_default();
    let named = |n: &str| {
        products
            .iter()
            .find(|p| p["name"] == n)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(named("Eid panjabi")["source"], "shopify", "{page}");
    assert_eq!(named("Eid panjabi")["description"], "Cotton & silk");
    assert_eq!(
        (
            named("Eid panjabi")["price"].clone(),
            named("Eid panjabi")["stock"].clone()
        ),
        (json!("1500.00"), json!(5))
    );
    assert_eq!(named("Saree")["stock"], 2);
    assert_eq!(named("Saree")["description"], "Jamdani");

    // The worker syncs saved connections; a product gone from the store is
    // hidden, not deleted.
    h.send(me(
        "PUT",
        "/connections/shopify",
        Some(json!({ "store_url": "rahim.myshopify.com", "secret": "shpat_onepage" })),
    ))
    .await;
    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let env = dhabok_api::shop_sync::SyncEnv {
        pool: &h.pool,
        secrets: &secrets,
        test_base: Some(&h.pay_base),
    };
    assert!(dhabok_api::shop_sync::sync_pass(env).await >= 1);
    let (_, _, page) = h.send(get(&base, &alice)).await;
    let cap = page["products"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["name"] == "Cap")
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(cap["active"], false, "{page}");
    h.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn shop_dropships_from_cj() {
    let h = Harness::new().await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (_, _, org) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Rahim" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    let tenant = org["id"].as_str().unwrap_or_default().to_owned();
    let base = format!("/api/v1/tenants/{tenant}/shop");
    let me = |method: &'static str, path: &str, body: Option<Value>| {
        authed(
            method,
            &format!("{base}{path}"),
            body,
            &alice,
            Some(&alice_csrf),
        )
    };
    h.send(authed(
        "PUT",
        &format!("/api/v1/admin/tenants/{tenant}/modules/shop"),
        None,
        &staff,
        Some(&staff_csrf),
    ))
    .await;
    h.send(me(
        "PUT",
        "",
        Some(json!({ "name": "Rahim", "cod_enabled": true, "open": true })),
    ))
    .await;

    // Not connected yet.
    let (s, _, _) = h
        .send(get(
            &format!("{base}/suppliers/cj/products?q=led+strip"),
            &alice,
        ))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // A wrong key is refused; the right one is checked with CJ and sealed.
    let (s, _, b) = h
        .send(me(
            "PUT",
            "/suppliers/cj",
            Some(json!({ "api_key": "CJ-wrong-key", "usd_rate": "122.50" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (s, _, b) = h
        .send(me(
            "PUT",
            "/suppliers/cj",
            Some(
                json!({ "api_key": "CJ-good-key-123", "usd_rate": "122.50", "markup_percent": 40 }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(
        (b["usd_rate"].clone(), b["ship_to"].clone()),
        (json!("122.50"), json!("BD"))
    );
    assert!(!b.to_string().contains("CJ-good-key"));

    // Search: cost and a price before shipping ($3 × ৳122.50 × 1.4 = ৳514.50 → ৳520).
    let (s, _, r) = h
        .send(get(
            &format!("{base}/suppliers/cj/products?q=led+strip"),
            &alice,
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let found = r["products"][0].clone();
    assert_eq!(
        (
            found["cost"].clone(),
            found["price_before_shipping"].clone()
        ),
        (json!("3.00"), json!("520.00"))
    );
    let image = found["image_url"].as_str().unwrap_or_default().to_owned();

    // Pictures come through the API, from CJ only.
    let (s, headers, _) = h
        .send(get(
            &format!("{base}/suppliers/cj/picture?url={}", urlencoding(&image)),
            &alice,
        ))
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("image/jpeg")
    );
    let (s, _, _) = h
        .send(get(
            &format!(
                "{base}/suppliers/cj/picture?url={}",
                urlencoding("https://example.com/x.jpg")
            ),
            &alice,
        ))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Add it: the first variant, the cheapest shipping to Bangladesh,
    // ($3 + $2) × ৳122.50 × 1.4 = ৳857.50 → ৳860, with its picture.
    let (s, _, p) = h
        .send(me(
            "POST",
            "/suppliers/cj/import",
            Some(json!({ "supplier_product_id": "P1" })),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{p}");
    assert_eq!(
        (p["name"].clone(), p["price"].clone(), p["active"].clone()),
        (json!("LED strip"), json!("860.00"), json!(true))
    );
    assert_eq!(p["description"], "5 m & remote");
    assert_eq!(p["has_image"], true);
    assert_eq!(
        (
            p["supply"]["cost"].clone(),
            p["supply"]["shipping"].clone(),
            p["supply"]["logistic_name"].clone()
        ),
        (json!("3.00"), json!("2.00"), json!("YunExpress"))
    );
    let v1 = p["id"].as_str().unwrap_or_default().to_owned();
    let (s, _, _) = h
        .send(me(
            "POST",
            "/suppliers/cj/import",
            Some(json!({ "supplier_product_id": "P1" })),
        ))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "already in the shop");

    // A variant CJ has none of is added hidden.
    let (s, _, p2) = h
        .send(me(
            "POST",
            "/suppliers/cj/import",
            Some(
                json!({ "supplier_product_id": "P1", "supplier_variant_id": "V2", "price": "999" }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{p2}");
    assert_eq!(
        (p2["price"].clone(), p2["active"].clone()),
        (json!("999.00"), json!(false))
    );
    assert_eq!(p2["supply"]["last_error"], "out_of_stock");
    let v2 = p2["id"].as_str().unwrap_or_default().to_owned();

    // The daily check: cost went up and V2 is back in stock.
    CJ_COST_CENTS.store(350, std::sync::atomic::Ordering::SeqCst);
    CJ_V2_STOCK.store(5, std::sync::atomic::Ordering::SeqCst);
    sqlx::query("UPDATE shop_supplies SET checked_at = now() - interval '25 hours'")
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let secrets = infrastructure::crypto::SecretBox::from_key_text(&"5a".repeat(32))
        .unwrap_or_else(|e| panic!("{e}"));
    let env = dhabok_api::dropship::DropEnv {
        pool: &h.pool,
        secrets: &secrets,
        test_base: Some(&h.pay_base),
    };
    assert_eq!(dhabok_api::dropship::check_pass(env).await, 2);
    let (_, _, page) = h.send(get(&base, &alice)).await;
    let product = |id: &str| {
        page["products"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    };
    // ($3.50 + $2) × ৳122.50 × 1.4 = ৳943.25 → ৳950.
    assert_eq!(
        (
            product(&v1)["price"].clone(),
            product(&v1)["supply"]["cost"].clone()
        ),
        (json!("950.00"), json!("3.50")),
        "{page}"
    );
    assert_eq!(
        product(&v2)["active"],
        true,
        "shown again once back in stock"
    );
    assert_eq!(product(&v2)["supply"]["supplier_stock"], 5);
    assert_eq!(page["suppliers"][0]["products"], 2);

    // A buyer orders two (cash on delivery); the order goes to CJ.
    let public = |method: &str, path: &str, body: Option<Value>| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("origin", ORIGIN)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap_or_default()
    };
    let key = page["shop"]["public_key"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let (s, _, placed) = h
        .send(public(
            "POST",
            &format!("/api/v1/public/shops/{key}/orders"),
            Some(
                json!({ "name": "Karim", "phone": "01811000000", "address": "Road 5, Dhanmondi",
                         "payment_method": "cod", "items": [{ "product_id": v1, "quantity": 2 }] }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{placed}");
    let (_, _, list) = h.send(get(&format!("{base}/orders"), &alice)).await;
    let order = list["orders"][0].clone();
    assert_eq!(
        (
            order["supplied_lines"].clone(),
            order["supplier_order"].clone()
        ),
        (json!(1), Value::Null),
        "{list}"
    );
    let order_id = order["id"].as_str().unwrap_or_default().to_owned();
    let send = |body: Value| {
        me(
            "POST",
            &format!("/orders/{order_id}/supplier/cj"),
            Some(body),
        )
    };
    let (s, _, _) = h.send(send(json!({ "city": "" }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "a city is needed");
    let (s, _, sent) = h
        .send(send(json!({ "city": "Dhaka", "zip": "1209" })))
        .await;
    assert_eq!(s, StatusCode::OK, "{sent}");
    assert_eq!(
        (
            sent["status"].clone(),
            sent["supplier_order"]["status"].clone(),
            sent["supplier_order"]["supplier_order_id"].clone()
        ),
        (json!("confirmed"), json!("placed"), json!("CJORD1"))
    );
    let body = CJ_ORDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .last()
        .cloned()
        .unwrap_or(Value::Null);
    assert_eq!(body["orderNumber"], format!("DHB-{order_id}"));
    assert_eq!(
        (
            body["shippingCountry"].clone(),
            body["shippingCity"].clone()
        ),
        (json!("Bangladesh"), json!("Dhaka"))
    );
    assert_eq!(body["logisticName"], "YunExpress");
    assert_eq!(body["products"], json!([{ "vid": "V1", "quantity": 2 }]));
    let (s, _, b) = h.send(send(json!({ "city": "Dhaka" }))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{b}");
    assert_eq!(b["error"]["details"]["reason"], "already_sent");

    // Tracking: CJ shipped it; the order moves on and the buyer sees the
    // tracking number.
    sqlx::query("UPDATE shop_supplier_orders SET checked_at = now() - interval '7 hours'")
        .execute(&h.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(dhabok_api::dropship::tracking_pass(env).await, 1);
    let (_, _, list) = h.send(get(&format!("{base}/orders"), &alice)).await;
    assert_eq!(
        (
            list["orders"][0]["status"].clone(),
            list["orders"][0]["supplier_order"]["track_number"].clone()
        ),
        (json!("shipped"), json!("YT2612345")),
        "{list}"
    );
    let buyer = placed["buyer_token"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let (_, _, mine) = h
        .send(public(
            "GET",
            &format!("/api/v1/public/shop-orders/{buyer}"),
            None,
        ))
        .await;
    assert_eq!(
        (mine["status"].clone(), mine["track_number"].clone()),
        (json!("shipped"), json!("YT2612345")),
        "{mine}"
    );

    // On its own: orders with a city go to CJ and are paid from the
    // balance there, within the limits.
    let (s, _, saved) = h
        .send(me(
            "PUT",
            "/suppliers/cj",
            Some(
                json!({ "usd_rate": "122.50", "markup_percent": 40, "auto_send": true,
                         "auto_pay": true, "pay_order_limit": "20.00", "pay_day_limit": "15.00",
                         "auto_add": true, "auto_add_max_price": "100.00" }),
            ),
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    assert_eq!(
        (saved["auto_send"].clone(), saved["pay_day_limit"].clone()),
        (json!(true), json!("15.00")),
        "{saved}"
    );
    let (s, _, bad) = h
        .send(me(
            "PUT",
            "/suppliers/cj",
            Some(json!({ "usd_rate": "122.50", "pay_order_limit": "lots" })),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    let order_with = |city: Option<&str>| {
        public(
            "POST",
            &format!("/api/v1/public/shops/{key}/orders"),
            Some(
                json!({ "name": "Karim", "phone": "01811000000", "address": "Road 5",
                         "city": city, "zip": "1209", "payment_method": "cod",
                         "items": [{ "product_id": v1, "quantity": 1 }] }),
            ),
        )
    };
    let (s, _, _) = h.send(order_with(None)).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(
        dhabok_api::dropship::forward_pass(env).await,
        0,
        "no city, left for a person"
    );
    let (s, _, _) = h.send(order_with(Some("Dhaka"))).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(dhabok_api::dropship::forward_pass(env).await, 1);
    assert_eq!(dhabok_api::dropship::forward_pass(env).await, 0, "once");
    let (_, _, list) = h.send(get(&format!("{base}/orders"), &alice)).await;
    let auto = list["orders"][0].clone();
    assert_eq!(
        (
            auto["city"].clone(),
            auto["status"].clone(),
            auto["supplier_order"]["amount"].clone(),
            auto["supplier_order"]["pay_status"].clone()
        ),
        (
            json!("Dhaka"),
            json!("confirmed"),
            json!("11.00"),
            json!("paid")
        ),
        "{list}"
    );
    assert_eq!(
        CJ_PAID
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone(),
        vec!["CJORD1".to_owned()]
    );
    // The next one would take the day over $15: a person pays for it.
    h.send(order_with(Some("Dhaka"))).await;
    assert_eq!(dhabok_api::dropship::forward_pass(env).await, 1);
    let (_, _, list) = h.send(get(&format!("{base}/orders"), &alice)).await;
    assert_eq!(
        (
            list["orders"][0]["supplier_order"]["status"].clone(),
            list["orders"][0]["supplier_order"]["pay_status"].clone(),
            list["orders"][0]["supplier_order"]["pay_error"].clone()
        ),
        (json!("placed"), json!("failed"), json!("over_day_limit")),
        "{list}"
    );
    assert_eq!(
        CJ_PAID
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1
    );
    let tenant_id: Uuid = tenant.parse().unwrap_or_default();
    assert_eq!(
        tenancy::dropship::trusted_kinds(&h.pool, tenant_id)
            .await
            .unwrap_or_default(),
        vec!["supplier_add".to_owned()],
        "agents add products without asking"
    );

    // Agents and Kotha ko use the same supplier, as the person.
    let (_, _, me_now) = h.send(get("/api/v1/auth/session", &alice)).await;
    let alice_id: Uuid = me_now["user"]["id"]
        .as_str()
        .and_then(|i| i.parse().ok())
        .unwrap_or_default();
    let tool = dhabok_api::dropship::AgentTool {
        env,
        storage: None,
        actor: alice_id,
        tenant_id: tenant.parse().unwrap_or_default(),
    };
    let found =
        dhabok_api::dropship::agent_tool(tool, "supplier_search", r#"{"words":"led strip"}"#).await;
    assert_eq!(found.error, None, "{}", found.text);
    assert!(
        found.text.contains("\"P1\"") && found.text.contains("520.00"),
        "{}",
        found.text
    );
    let again =
        dhabok_api::dropship::agent_tool(tool, "supplier_add", r#"{"supplier_product_id":"P1"}"#)
            .await;
    assert_eq!(again.error, Some("already_added"), "{}", again.text);
    let nobody = dhabok_api::dropship::AgentTool {
        actor: Uuid::nil(),
        ..tool
    };
    let refused =
        dhabok_api::dropship::agent_tool(nobody, "supplier_search", r#"{"words":"led strip"}"#)
            .await;
    assert!(refused.error.is_some(), "no person, no shop rights");
    let seeded: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM tools WHERE key IN ('supplier_search', 'supplier_add') AND enabled),
                (SELECT count(*) FROM capabilities WHERE key IN ('commerce.find_products', 'commerce.add_products')
                    AND tenant_id IS NULL AND cardinality(tool_ids) = 1),
                (SELECT count(*) FROM department_templates WHERE name->>'en' = 'Dropshipping')",
    )
    .fetch_one(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(seeded, (2, 2, 1));

    CJ_COST_CENTS.store(300, std::sync::atomic::Ordering::SeqCst);
    CJ_V2_STOCK.store(0, std::sync::atomic::Ordering::SeqCst);
    h.drop().await;
}

/// A stand-in Azure OpenAI realtime model. Records the event types it was
/// sent.
async fn fake_realtime(seen: Arc<Mutex<Vec<String>>>) -> String {
    use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
    use axum::extract::{Query as Q, State as St};
    use axum::response::IntoResponse as _;
    use base64::Engine as _;
    async fn talk(mut ws: WebSocket, seen: Arc<Mutex<Vec<String>>>) {
        let say = |v: Value| WsMessage::text(v.to_string());
        let audio = base64::engine::general_purpose::STANDARD.encode(vec![1u8; 4_800]);
        let mut replied = false;
        while let Some(Ok(msg)) = ws.recv().await {
            let WsMessage::Text(t) = msg else { continue };
            let v: Value = serde_json::from_str(t.as_str()).unwrap_or(Value::Null);
            let mut kind = v["type"].as_str().unwrap_or_default().to_owned();
            if v["item"]["content"][0]["type"] == "input_image" {
                kind = "input_image".to_owned();
            }
            if let Ok(mut s) = seen.lock()
                && s.last() != Some(&kind)
            {
                s.push(kind.clone());
            }
            let out: Vec<Value> = match kind.as_str() {
                "session.update" => {
                    let session = &v["session"];
                    let ok = session["type"] == "realtime"
                        && session["audio"]["output"]["voice"] == "cedar"
                        && session["audio"]["input"]["transcription"]["model"]
                            == "gpt-4o-mini-transcribe"
                        && session["tools"]
                            .as_array()
                            .is_some_and(|t| t.iter().any(|t| t["name"] == "open_page"));
                    if ok {
                        vec![json!({ "type": "session.updated" })]
                    } else {
                        vec![json!({ "type": "error", "error": { "code": "bad_session" } })]
                    }
                }
                "input_audio_buffer.append" if !replied => {
                    replied = true;
                    vec![
                        json!({ "type": "input_audio_buffer.speech_started" }),
                        json!({ "type": "input_audio_buffer.speech_stopped" }),
                        json!({ "type": "conversation.item.input_audio_transcription.completed", "transcript": " Open my goals " }),
                        json!({ "type": "response.function_call_arguments.done", "call_id": "c1", "name": "open_page", "arguments": "{\"page\":\"goals\"}" }),
                        json!({ "type": "response.done", "response": { "status": "completed", "usage": {
                            "input_tokens": 1000, "output_tokens": 20,
                            "input_token_details": { "audio_tokens": 400 }, "output_token_details": { "audio_tokens": 0 } } } }),
                    ]
                }
                "response.create" => vec![
                    json!({ "type": "response.output_audio.delta", "item_id": "i2", "delta": audio }),
                    json!({ "type": "response.output_audio_transcript.delta", "delta": "Opening your goals." }),
                    json!({ "type": "response.done", "response": { "status": "completed", "usage": {
                        "input_tokens": 1000, "output_tokens": 1000,
                        "input_token_details": { "audio_tokens": 0 }, "output_token_details": { "audio_tokens": 1000 } } } }),
                ],
                _ => Vec::new(),
            };
            for e in out {
                if ws.send(say(e)).await.is_err() {
                    return;
                }
            }
        }
    }
    async fn upgrade(
        St(seen): St<Arc<Mutex<Vec<String>>>>,
        headers: HeaderMap,
        Q(q): Q<HashMap<String, String>>,
        ws: WebSocketUpgrade,
    ) -> axum::response::Response {
        if headers.get("api-key").and_then(|v| v.to_str().ok()) != Some(FAKE_AZURE_KEY) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        if q.get("model").map(String::as_str) != Some("gpt-realtime") {
            return StatusCode::NOT_FOUND.into_response();
        }
        ws.on_upgrade(move |socket| talk(socket, seen))
    }
    let app = axum::Router::new()
        .route("/openai/v1/realtime", axum::routing::get(upgrade))
        .with_state(seen);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn kotha_ko_talks_live_with_a_realtime_model() {
    use futures_util::{SinkExt as _, StreamExt as _};
    use tokio_tungstenite::tungstenite::{Message as WsMessage, client::IntoClientRequest as _};
    let h = Harness::new().await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let endpoint = fake_realtime(seen.clone()).await;
    let (staff, staff_csrf) = h.signed_in("owner@example.com").await;
    admin::bootstrap::grant_platform_owner(&h.owner, "owner@example.com")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    h.enroll(&staff, &staff_csrf).await;
    let admin = |method: &'static str, path: &str, body: Option<Value>| {
        authed(method, path, body, &staff, Some(&staff_csrf))
    };
    let id = |v: &Value| v["id"].as_str().unwrap_or_default().to_owned();
    let (alice, alice_csrf) = h.signed_in("alice@example.com").await;
    let (_, _, org) = h
        .send(authed(
            "POST",
            "/api/v1/tenants",
            Some(json!({ "name": "Shop" })),
            &alice,
            Some(&alice_csrf),
        ))
        .await;
    let tenant = id(&org);
    let path = format!("/api/v1/tenants/{tenant}/kotha-ko/live");

    // The API on a real port, as browsers reach it.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let addr = listener.local_addr().unwrap_or_else(|e| panic!("{e}"));
    let app = h.app.clone();
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await;
    });
    let connect = |origin: &'static str| {
        let mut req = format!("ws://{addr}{path}?language=en")
            .into_client_request()
            .unwrap_or_else(|e| panic!("{e}"));
        req.headers_mut()
            .insert("origin", origin.parse().unwrap_or_else(|e| panic!("{e:?}")));
        req.headers_mut().insert(
            "cookie",
            format!("dhabok_session={alice}")
                .parse()
                .unwrap_or_else(|e| panic!("{e:?}")),
        );
        tokio_tungstenite::connect_async(req)
    };
    let refused = |r: Result<_, tokio_tungstenite::tungstenite::Error>| match r {
        Err(tokio_tungstenite::tungstenite::Error::Http(res)) => res.status().as_u16(),
        Ok(_) => 101,
        Err(_) => 0,
    };

    // Other sites can't open it; nothing is set up yet.
    assert_eq!(
        refused(connect("https://evil.example").await.map(|_| ())),
        403
    );
    assert_eq!(refused(connect(ORIGIN).await.map(|_| ())), 409);
    let (_, _, status) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/kotha-ko"), &alice))
        .await;
    assert_eq!(status["live"], false, "{status}");

    // Staff add a realtime model (Azure OpenAI only) with audio prices.
    let (_, _, provider) = h
        .send(admin("POST", "/api/v1/admin/ai/providers",
            Some(json!({ "kind": "azure_openai", "name": "Azure", "endpoint": endpoint, "api_key": FAKE_AZURE_KEY }))))
        .await;
    let model = |deployment: &str, kind: &str, voice: Option<&str>| {
        json!({
            "provider_id": id(&provider), "deployment": deployment, "name": deployment,
            "kind": kind, "enabled": true, "is_default": true, "voice": voice,
            "input_price": "4", "output_price": "16", "audio_input_price": "32", "audio_output_price": "64",
            "max_output_tokens": 4000,
        })
    };
    let (s, _, body) = h
        .send(admin(
            "POST",
            "/api/v1/admin/ai/models",
            Some(model("gpt-realtime", "realtime", Some("nova"))),
        ))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    for (deployment, kind, voice) in [
        ("gpt-realtime", "realtime", Some("cedar")),
        ("gpt-4o-mini-transcribe", "speech_to_text", None),
    ] {
        let (s, _, m) = h
            .send(admin(
                "POST",
                "/api/v1/admin/ai/models",
                Some(model(deployment, kind, voice)),
            ))
            .await;
        assert_eq!(s, StatusCode::CREATED, "{m}");
    }
    let (_, _, list) = h.send(get("/api/v1/admin/ai/models", &staff)).await;
    let rt = list
        .as_array()
        .and_then(|l| l.iter().find(|m| m["kind"] == "realtime").cloned())
        .unwrap_or_default();
    assert_eq!(
        (rt["audio_input_price"].clone(), rt["voice"].clone()),
        (json!("32"), json!("cedar")),
        "{rt}"
    );
    let (_, _, status) = h
        .send(get(&format!("/api/v1/tenants/{tenant}/kotha-ko"), &alice))
        .await;
    assert_eq!(status["live"], true, "{status}");

    // A live conversation: audio in, a page opened, audio out.
    let (mut ws, _) = connect(ORIGIN).await.unwrap_or_else(|e| panic!("{e}"));
    // Only one at a time.
    assert_eq!(refused(connect(ORIGIN).await.map(|_| ())), 409);
    let mut texts: Vec<Value> = Vec::new();
    let mut audio = 0usize;
    let mut sent = false;
    let mut interrupted = false;
    let wait = async {
        while let Some(Ok(msg)) = ws.next().await {
            match msg {
                WsMessage::Text(t) => {
                    let v: Value = serde_json::from_str(t.as_str()).unwrap_or(Value::Null);
                    if v["type"] == "ready" && !sent {
                        sent = true;
                        // The camera: a picture, and one too soon after it (dropped).
                        for _ in 0..2 {
                            let look = json!({ "type": "look", "image": "data:image/jpeg;base64,/9j/4AAQSkZJRg==" });
                            let _ = ws.send(WsMessage::text(look.to_string())).await;
                        }
                        let _ = ws.send(WsMessage::Binary(vec![0u8; 4_800].into())).await;
                    }
                    let done_speaking = v["type"] == "done" && audio > 0;
                    texts.push(v);
                    if done_speaking && !interrupted {
                        // The person spoke over the reply after 50 ms, then stopped.
                        interrupted = true;
                        let _ = ws
                            .send(WsMessage::text(
                                json!({ "type": "heard", "ms": 50 }).to_string(),
                            ))
                            .await;
                        let _ = ws
                            .send(WsMessage::text(json!({ "type": "stop" }).to_string()))
                            .await;
                    }
                }
                WsMessage::Binary(b) => audio += b.len(),
                WsMessage::Close(_) => break,
                _ => {}
            }
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(20), wait)
        .await
        .unwrap_or_else(|_| panic!("the live conversation stalled: {texts:?}"));
    let kinds: Vec<&str> = texts.iter().filter_map(|v| v["type"].as_str()).collect();
    for k in [
        "ready",
        "listening",
        "thinking",
        "you",
        "action",
        "say",
        "done",
        "ended",
    ] {
        assert!(kinds.contains(&k), "{k} missing: {texts:?}");
    }
    assert_eq!(audio, 4_800);
    let you = texts
        .iter()
        .find(|v| v["type"] == "you")
        .cloned()
        .unwrap_or_default();
    assert_eq!(you["text"], "Open my goals");
    let action = texts
        .iter()
        .find(|v| v["type"] == "action")
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        action["action"]["href"],
        format!("/orgs/{tenant}/objectives"),
        "{action}"
    );
    let ended = texts
        .iter()
        .find(|v| v["type"] == "ended")
        .cloned()
        .unwrap_or_default();
    assert_eq!(ended["reason"], "stopped");
    // The model was told the action's result, asked to go on, and told what
    // was heard of the reply.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let got = seen.lock().map(|s| s.clone()).unwrap_or_default();
    for k in [
        "session.update",
        "input_image",
        "input_audio_buffer.append",
        "conversation.item.create",
        "response.create",
        "conversation.item.truncate",
    ] {
        assert!(got.iter().any(|g| g == k), "{k} not sent: {got:?}");
    }
    assert_eq!(
        got.iter().filter(|g| *g == "input_image").count(),
        1,
        "{got:?}"
    );

    // Two replies charged: text at $4/$16, audio at $32/$64 per million.
    // (600×4 + 400×32 + 20×16)/1e6 = 0.01552; (1000×4 + 1000×64)/1e6 = 0.068.
    let costs: Vec<String> = sqlx::query_scalar(
        "SELECT trim_scale(cost_usd)::text FROM ai_usage WHERE purpose = 'assistant' ORDER BY created_at",
    )
    .fetch_all(&h.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(costs, vec!["0.01552".to_owned(), "0.068".to_owned()]);
    // The seat is free again.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let (ws2, _) = connect(ORIGIN).await.unwrap_or_else(|e| panic!("{e}"));
    drop(ws2);
    h.drop().await;
}
