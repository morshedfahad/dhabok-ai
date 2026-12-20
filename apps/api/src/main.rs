//! `dhabok-api` binary.
//!
//! Usage:
//! - `dhabok-api` or `dhabok-api serve`: run the HTTP server.
//! - `dhabok-api migrate`: apply database migrations and exit.
//! - `dhabok-api worker`: background jobs: email (the durable outbox,
//!   ADR-005), alerts, retention, knowledge vectors, workflows, planning and
//!   objectives' tasks.
//! - `dhabok-api create-platform-owner --email <address>`: give an existing,
//!   verified account the platform owner role (first admin).
//! - `dhabok-api healthcheck`: exit 0 if the local server answers
//!   `/api/v1/health`. Used by the container health check, because the
//!   runtime image has no shell or curl.

use std::future::Future;
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use dhabok_api::app;
use dhabok_api::auth::{AuthState, CookieSettings};
use dhabok_api::config::{AppConfig, BreachCheck};
use dhabok_api::state::AppState;
use identity::accounts::{Accounts, AccountsConfig};
use identity::password::{HibpRange, OfflineList, SharedBreachChecker};
use infrastructure::DependencyCheck;
use infrastructure::cache::RedisCheck;
use infrastructure::db::{self, PostgresCheck};
use infrastructure::mail::SmtpMailSender;
use infrastructure::ratelimit::RedisRateLimiter;
use infrastructure::storage::{S3ObjectStore, StorageCheck};
use infrastructure::telemetry;

#[tokio::main]
async fn main() -> ExitCode {
    let command = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "serve".to_owned());

    if command == "healthcheck" {
        return healthcheck().await;
    }

    let config = match AppConfig::from_env() {
        Ok(config) => config,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };

    let _telemetry = match telemetry::init(&config.telemetry) {
        Ok(guard) => guard,
        Err(err) => {
            eprintln!("telemetry setup failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    let result = match command.as_str() {
        "serve" => serve(config).await,
        "migrate" => migrate(&config).await,
        "worker" => worker(&config).await,
        "create-platform-owner" => create_platform_owner(&config).await,
        other => Err(format!(
            "unknown command {other:?}; use `serve`, `migrate`, `worker` or `create-platform-owner --email <address>`"
        )),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!(error = %err, "exiting with an error");
            ExitCode::FAILURE
        }
    }
}

/// Sends `GET /api/v1/health` to the local server and checks for a 200.
async fn healthcheck() -> ExitCode {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let port = std::env::var("API_BIND_ADDR")
        .ok()
        .and_then(|a| a.parse::<std::net::SocketAddr>().ok())
        .map_or(8080, |a| a.port());
    let attempt = async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
        stream
            .write_all(
                b"GET /api/v1/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
            )
            .await?;
        let mut buf = [0_u8; 16];
        let n = stream.read(&mut buf).await?;
        Ok::<bool, std::io::Error>(buf[..n].starts_with(b"HTTP/1.1 200"))
    };
    match tokio::time::timeout(Duration::from_secs(3), attempt).await {
        Ok(Ok(true)) => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

async fn migrate(config: &AppConfig) -> Result<(), String> {
    let pool = db::connect_lazy(config.database.owner()?, 2)
        .map_err(|_| "DATABASE_URL is not a valid PostgreSQL URL".to_owned())?;
    db::run_migrations(&pool)
        .await
        .map_err(|e| format!("migration failed: {e}"))?;
    tracing::info!("migrations are up to date");
    Ok(())
}

/// `create-platform-owner --email <address>`: gives an existing, verified
/// account the `platform_owner` role. Runs on the owner connection, because
/// there is no signed-in staff member yet. Recorded in the platform audit log.
async fn create_platform_owner(config: &AppConfig) -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let email = match args.as_slice() {
        [flag, email] if flag == "--email" && email.contains('@') => email.clone(),
        _ => return Err("usage: dhabok-api create-platform-owner --email <address>".to_owned()),
    };
    let pool = db::connect_lazy(config.database.owner()?, 2)
        .map_err(|_| "DATABASE_URL is not a valid PostgreSQL URL".to_owned())?;
    match admin::bootstrap::grant_platform_owner(&pool, &email).await {
        Ok(admin::bootstrap::OwnerGrant::Granted(id)) => {
            tracing::info!(user_id = %id, "platform owner role granted");
            println!(
                "{email} is now a platform owner. At their next admin sign-in they must set up two-step verification."
            );
            Ok(())
        }
        Ok(admin::bootstrap::OwnerGrant::AlreadyOwner(_)) => {
            println!("{email} is already a platform owner. Nothing changed.");
            Ok(())
        }
        Err(admin::AdminError::NotFound) => Err(format!(
            "no account with the email {email}. Sign up on the site and confirm the email first."
        )),
        Err(admin::AdminError::Conflict(reason)) => Err(format!("{email}: {reason}")),
        Err(err) => Err(format!("could not grant the role: {err}")),
    }
}

/// The `dhabok_app` and `dhabok_admin` pools: separate logins (staging and
/// production, checked on every connection), or the owner login switching
/// role (development and tests).
fn role_pools(
    config: &AppConfig,
    app_connections: u32,
    admin_connections: u32,
) -> Result<(sqlx::PgPool, sqlx::PgPool), String> {
    let invalid = |name: &str| format!("{name} is not a valid PostgreSQL URL");
    match config.database.serving(config.environment)? {
        dhabok_api::config::ServingLogins::Separate { app, admin } => Ok((
            db::connect_login_lazy(app, app_connections, db::APP_ROLE)
                .map_err(|_| invalid("APP_DATABASE_URL"))?,
            db::connect_login_lazy(admin, admin_connections, db::ADMIN_ROLE)
                .map_err(|_| invalid("ADMIN_DATABASE_URL"))?,
        )),
        dhabok_api::config::ServingLogins::Owner(owner) => Ok((
            db::connect_app_lazy(owner, app_connections).map_err(|_| invalid("DATABASE_URL"))?,
            db::connect_admin_lazy(owner, admin_connections)
                .map_err(|_| invalid("DATABASE_URL"))?,
        )),
    }
}

async fn serve(config: AppConfig) -> Result<(), String> {
    // Runs as the restricted `dhabok_app` role, so row-level security applies.
    // The admin module gets its own small pool on the `dhabok_admin` role.
    let (pool, admin_pool) = role_pools(&config, config.database_max_connections, 4)?;
    let secrets = infrastructure::crypto::SecretBox::from_key_text(config.master_key.expose())
        .map_err(|_| "DHABOK_MASTER_KEY is invalid".to_owned())?;
    let browser = config
        .browser
        .as_ref()
        .map(|(url, token)| ai::browser::BrowserWorker {
            url: url.clone(),
            token: token.expose().to_owned(),
        });
    let redis = RedisCheck::new(config.redis_url.expose())
        .map_err(|_| "REDIS_URL is not a valid Redis URL".to_owned())?;
    let storage = S3ObjectStore::new(&config.storage)
        .map_err(|_| "object storage configuration is invalid".to_owned())?;
    // Checks the environment's SMTP settings once; the Admin Portal can
    // replace them later (`settings::DynamicMailer`).
    SmtpMailSender::new(&config.smtp).map_err(|_| "SMTP configuration is invalid".to_owned())?;
    let mail = Arc::new(settings::DynamicMailer::new(
        pool.clone(),
        secrets.clone(),
        config.smtp.clone(),
    ));

    let checks: Vec<Arc<dyn DependencyCheck>> = vec![
        Arc::new(PostgresCheck::new(pool.clone())),
        Arc::new(redis),
        Arc::new(StorageCheck::new(storage.clone())),
        Arc::new(settings::DynamicSmtpCheck::new(mail)),
    ];
    let breach: SharedBreachChecker = match &config.auth.breach_check {
        BreachCheck::Offline => Arc::new(OfflineList),
        BreachCheck::Hibp { base_url } => Arc::new(
            HibpRange::new(base_url.clone())
                .map_err(|_| "could not build the breached-password client".to_owned())?,
        ),
    };
    let limiter = RedisRateLimiter::new(config.redis_url.expose())
        .map_err(|_| "REDIS_URL is not a valid Redis URL".to_owned())?;
    let auth = AuthState {
        accounts: Accounts::new(
            pool.clone(),
            breach,
            AccountsConfig::new(config.auth.app_base_url.clone()),
        ),
        pool: pool.clone(),
        admin_pool,
        mfa: identity::mfa::Mfa::new(pool.clone(), secrets.clone()),
        secrets,
        email_policy: admin::settings::EmailPolicy {
            fallback: config.smtp.clone(),
            allow_insecure: !config.environment.is_deployed(),
        },
        ai_http: ai::azure::http_client(Duration::from_secs(120))
            .map_err(|e| format!("could not set up the AI HTTP client: {e}"))?,
        ai_endpoints: ai::endpoint::EndpointPolicy::Strict,
        google: ai::google::Endpoints::google(),
        markets: markets::Endpoints::live(),
        social: social::Endpoints::live(),
        browser: browser.clone(),
        limiter: Arc::new(limiter),
        storage: Arc::new(storage),
        pay_http: payments::http_client()
            .map_err(|e| format!("could not set up the payments HTTP client: {e}"))?,
        pay_hosts: payments::Hosts::real(),
        store_test_base: None,
        public_url: config.auth.app_base_url.clone(),
        cookies: CookieSettings {
            secure: config.auth.cookie_secure,
        },
        allowed_origins: config.auth.allowed_origins.clone(),
        trust_forwarded_for: config.auth.trust_forwarded_for,
    };

    let state = AppState::new(checks, Duration::from_secs(2)).with_auth(auth);
    let router = app::build(state, &config.http);

    let listener = tokio::net::TcpListener::bind(config.http.bind_addr)
        .await
        .map_err(|e| format!("could not bind {}: {e}", config.http.bind_addr))?;
    tracing::info!(
        addr = %config.http.bind_addr,
        environment = config.environment.as_str(),
        "dhabok-api listening"
    );
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .map_err(|e| format!("server error: {e}"))
}

/// Tasks of objectives one worker runs at once.
const WORKFORCE_SLOTS: usize = 4;

/// Everything the worker's jobs share.
struct Shared {
    pool: sqlx::PgPool,
    admin_pool: sqlx::PgPool,
    secrets: infrastructure::crypto::SecretBox,
    ai_http: ai::HttpClient,
    tool_env: dhabok_api::workflow_runner::ToolEnv,
    mailer: settings::DynamicMailer,
    site_url: String,
    admin_url: String,
    markets: markets::Endpoints,
    social: social::Endpoints,
}

/// One pass of a job; returns how long to wait before the next.
type Pass = fn(Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>>;

/// The background jobs. Each runs in its own loop, so a slow model call
/// never holds up email. Several workers can run at once: work is claimed
/// with `SKIP LOCKED` and leases, so each item goes to one worker.
async fn worker(config: &AppConfig) -> Result<(), String> {
    // Knowledge vectors (step 6B) read the embedding model with the admin role.
    let (pool, admin_pool) = role_pools(config, 6, 4)?;
    let secrets = infrastructure::crypto::SecretBox::from_key_text(config.master_key.expose())
        .map_err(|_| "DHABOK_MASTER_KEY is invalid".to_owned())?;
    let browser = config
        .browser
        .as_ref()
        .map(|(url, token)| ai::browser::BrowserWorker {
            url: url.clone(),
            token: token.expose().to_owned(),
        });
    SmtpMailSender::new(&config.smtp).map_err(|_| "SMTP configuration is invalid".to_owned())?;
    // Follows the email settings saved in the Admin Portal, else the environment.
    let mailer = settings::DynamicMailer::new(pool.clone(), secrets.clone(), config.smtp.clone());
    let ai_http = ai::azure::http_client(Duration::from_secs(60))
        .map_err(|e| format!("could not set up the AI HTTP client: {e}"))?;
    let site_url = config.auth.app_base_url.clone();
    let admin_url = config
        .auth
        .admin_url
        .clone()
        .unwrap_or_else(|| site_url.clone());
    let shared = Arc::new(Shared {
        pool,
        admin_pool,
        secrets,
        ai_http,
        tool_env: dhabok_api::workflow_runner::ToolEnv {
            policy: ai::endpoint::EndpointPolicy::Strict,
            google: ai::google::Endpoints::google(),
            browser,
        },
        mailer,
        site_url,
        admin_url,
        markets: markets::Endpoints::live(),
        social: social::Endpoints::live(),
    });
    let jobs: [(&'static str, Pass); 15] = [
        ("email", email_pass),
        ("alerts", alerts_pass),
        ("retention", retention_pass),
        ("knowledge_vectors", vectors_pass),
        ("workflows", workflows_pass),
        ("planner", planner_pass),
        ("tasks", tasks_pass),
        ("price_alerts", price_alerts_pass),
        ("social_publish", social_publish_pass),
        ("social_sync", social_sync_pass),
        ("inbox_send", inbox_send_pass),
        ("shop_sync", shop_sync_pass),
        ("supplier_checks", supplier_check_pass),
        ("supplier_tracking", supplier_tracking_pass),
        ("supplier_orders", supplier_orders_pass),
    ];
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let mut running = tokio::task::JoinSet::new();
    for (name, pass) in jobs {
        running.spawn(supervise(name, pass, shared.clone(), stopped.clone()));
    }
    tracing::info!("worker started");
    shutdown_signal().await;
    let _ = stop.send(true);
    // Passes under way may finish; a task cut off here is picked up again
    // when its lease runs out.
    let drained = tokio::time::timeout(Duration::from_secs(25), async {
        while running.join_next().await.is_some() {}
    })
    .await;
    if drained.is_err() {
        tracing::warn!("worker stopped with jobs still running");
    }
    tracing::info!("worker stopped");
    Ok(())
}

/// Runs a job's passes until shut down. A pass that panics is logged and
/// the job goes on after a pause.
async fn supervise(
    name: &'static str,
    pass: Pass,
    shared: Arc<Shared>,
    mut stopped: tokio::sync::watch::Receiver<bool>,
) {
    loop {
        if *stopped.borrow() {
            break;
        }
        let wait = match tokio::spawn(pass(shared.clone())).await {
            Ok(wait) => wait,
            Err(e) => {
                tracing::error!(job = name, error = %e, "worker job crashed; restarting");
                Duration::from_secs(10)
            }
        };
        tokio::select! {
            _ = stopped.changed() => break,
            () = tokio::time::sleep(wait) => {}
        }
    }
}

fn email_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        match identity::email::process_due(&s.pool, &s.mailer, 20).await {
            Ok(report) if report.sent + report.retried + report.failed > 0 => {
                tracing::info!(
                    sent = report.sent,
                    retried = report.retried,
                    failed = report.failed,
                    "email pass"
                );
            }
            Ok(_) => {}
            Err(err) => tracing::warn!(error = %err, "email pass failed; retrying"),
        }
        Duration::from_secs(2)
    })
}

/// Monitoring alerts are checked every minute.
fn alerts_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        match tenancy::monitoring::fire_alerts(&s.pool, &s.site_url).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(alerts = n, "alerts fired"),
            Err(err) => tracing::warn!(error = %err, "alert check failed"),
        }
        match tenancy::team::warn_limits(&s.pool, &s.site_url).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(members = n, "member limit warnings sent"),
            Err(err) => tracing::warn!(error = %err, "member limit check failed"),
        }
        match tenancy::notifications::email_unread(&s.pool, &s.site_url).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(emails = n, "notification emails queued"),
            Err(err) => tracing::warn!(error = %err, "notification emails failed"),
        }
        match admin::monitoring::fire_alerts(&s.pool, &s.admin_url).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(alerts = n, "platform alerts fired"),
            Err(err) => tracing::warn!(error = %err, "platform alert check failed"),
        }
        Duration::from_secs(60)
    })
}

/// Price alerts are checked every 5 minutes.
fn price_alerts_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        let env = dhabok_api::market_data::MarketEnv {
            pool: &s.pool,
            admin_pool: &s.admin_pool,
            secrets: &s.secrets,
            http: &s.ai_http,
            endpoints: &s.markets,
        };
        match dhabok_api::market_data::alerts_pass(env).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(alerts = n, "price alerts fired"),
            Err(err) => tracing::warn!(error = %err, "price alert check failed"),
        }
        Duration::from_secs(300)
    })
}

/// Keeps shops in step with their Shopify and WooCommerce stores.
fn shop_sync_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        let env = dhabok_api::shop_sync::SyncEnv {
            pool: &s.pool,
            secrets: &s.secrets,
            test_base: None,
        };
        match dhabok_api::shop_sync::sync_pass(env).await {
            0 => Duration::from_secs(60),
            _ => Duration::from_secs(5),
        }
    })
}

/// Checks dropshipped products with their supplier once a day.
fn supplier_check_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        let env = dhabok_api::dropship::DropEnv {
            pool: &s.pool,
            secrets: &s.secrets,
            test_base: None,
        };
        match dhabok_api::dropship::check_pass(env).await {
            0 => Duration::from_secs(300),
            _ => Duration::from_secs(5),
        }
    })
}

/// Reads the supplier's tracking of sent dropshipping orders.
fn supplier_tracking_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        let env = dhabok_api::dropship::DropEnv {
            pool: &s.pool,
            secrets: &s.secrets,
            test_base: None,
        };
        match dhabok_api::dropship::tracking_pass(env).await {
            0 => Duration::from_secs(300),
            _ => Duration::from_secs(5),
        }
    })
}

/// Sends paid and cash-on-delivery orders to the supplier where the
/// organization turned that on (and pays for them, within its limits).
fn supplier_orders_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        let env = dhabok_api::dropship::DropEnv {
            pool: &s.pool,
            secrets: &s.secrets,
            test_base: None,
        };
        match dhabok_api::dropship::forward_pass(env).await {
            0 => Duration::from_secs(30),
            _ => Duration::from_secs(2),
        }
    })
}

fn social_env(s: &Shared) -> dhabok_api::social_runner::SocialEnv<'_> {
    dhabok_api::social_runner::SocialEnv {
        pool: &s.pool,
        admin_pool: &s.admin_pool,
        secrets: &s.secrets,
        http: &s.ai_http,
        endpoints: &s.social,
        public_url: &s.site_url,
    }
}

/// Publishes due social posts every 30 seconds (sooner while there are more).
fn social_publish_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        match dhabok_api::social_runner::publish_pass(social_env(&s)).await {
            0 => Duration::from_secs(30),
            n => {
                tracing::info!(posts = n, "social posts published or tried");
                Duration::from_secs(2)
            }
        }
    })
}

/// Sends answers to Facebook, Instagram and WhatsApp conversations.
fn inbox_send_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        match dhabok_api::social_runner::send_pass(social_env(&s)).await {
            0 => Duration::from_secs(3),
            n => {
                tracing::info!(answers = n, "inbox answers sent or tried");
                Duration::from_millis(200)
            }
        }
    })
}

/// Refreshes likes, shares and comments of recent posts every 15 minutes.
fn social_sync_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        let n = dhabok_api::social_runner::sync_pass(social_env(&s)).await;
        if n > 0 {
            tracing::info!(comments = n, "new social comments");
        }
        Duration::from_secs(15 * 60)
    })
}

/// Retention runs at start and then hourly.
fn retention_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        match identity::retention::purge_expired(&s.pool).await {
            Ok(p) => tracing::info!(
                sessions = p.sessions,
                tokens = p.tokens,
                emails = p.emails,
                "retention pass"
            ),
            Err(err) => tracing::warn!(error = %err, "retention pass failed"),
        }
        Duration::from_secs(3600)
    })
}

fn vectors_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        let outcome = dhabok_api::knowledge_vectors::index_pass(
            &s.pool,
            &s.admin_pool,
            &s.secrets,
            &s.ai_http,
            10,
        )
        .await;
        let (done, wait) = match outcome {
            Ok(0) => (0, 15),
            Ok(n) => (n, 2),
            // The provider failed: try again in a few minutes.
            Err(n) => (n, 300),
        };
        if done > 0 {
            tracing::info!(passages = done, "knowledge vectors pass");
        }
        Duration::from_secs(wait)
    })
}

/// Busy: straight on; idle: look again in a few seconds.
fn next(done: usize) -> Duration {
    Duration::from_secs(if done > 0 { 0 } else { 3 })
}

fn workflows_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        dhabok_api::workflow_runner::schedule_pass(&s.pool, 20).await;
        next(
            dhabok_api::workflow_runner::run_pass(
                &s.pool,
                &s.admin_pool,
                &s.secrets,
                &s.ai_http,
                &s.tool_env,
                10,
            )
            .await,
        )
    })
}

fn planner_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        dhabok_api::objective_runner::schedule_pass(&s.pool, 20).await;
        next(
            dhabok_api::objective_runner::run_pass(
                &s.pool,
                &s.admin_pool,
                &s.secrets,
                &s.ai_http,
                2,
            )
            .await,
        )
    })
}

fn tasks_pass(s: Arc<Shared>) -> Pin<Box<dyn Future<Output = Duration> + Send>> {
    Box::pin(async move {
        next(
            dhabok_api::task_runner::run_pass(
                &s.pool,
                &s.admin_pool,
                &s.secrets,
                &s.ai_http,
                &s.tool_env,
                WORKFORCE_SLOTS,
                20,
            )
            .await,
        )
    })
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    tracing::info!("shutdown signal received, draining connections");
}
