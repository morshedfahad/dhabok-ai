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
    pool: PgPool,
    app: Router,
    mail: Capture,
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
        owner.close().await;
        // Serve as the restricted application role, as in production.
        let pool = infrastructure::db::connect_app_lazy(&format!("{base}/{name}"), 5)
            .unwrap_or_else(|e| panic!("{e}"));

        let auth = AuthState {
            accounts: Accounts::new(
                pool.clone(),
                Arc::new(OfflineList),
                AccountsConfig::new(ORIGIN),
            ),
            pool: pool.clone(),
            limiter: Arc::new(MemoryRateLimiter::default()),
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
            pool,
            app: app::build(state, &http),
            mail: Capture::default(),
        }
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

    async fn post(&self, path: &str, body: Value) -> (StatusCode, HeaderMap, Value) {
        self.send(post(path, &body, &[("origin", ORIGIN)])).await
    }

    /// Runs the outbox once and returns the last token link sent.
    async fn last_token(&self) -> String {
        identity::email::process_due(&self.pool, &self.mail, 50)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let mails = self.mail.0.lock().map(|v| v.clone()).unwrap_or_default();
        let body = mails
            .last()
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
