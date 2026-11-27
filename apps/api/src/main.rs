//! `dhabok-api` binary.
//!
//! Usage:
//! - `dhabok-api` or `dhabok-api serve`: run the HTTP server.
//! - `dhabok-api migrate`: apply database migrations and exit.
//! - `dhabok-api healthcheck`: exit 0 if the local server answers
//!   `/api/v1/health`. Used by the container health check, because the
//!   runtime image has no shell or curl.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use dhabok_api::app;
use dhabok_api::config::AppConfig;
use dhabok_api::state::AppState;
use infrastructure::DependencyCheck;
use infrastructure::cache::RedisCheck;
use infrastructure::db::{self, PostgresCheck};
use infrastructure::mail::{SmtpCheck, SmtpMailSender};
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
        other => Err(format!(
            "unknown command {other:?}; use `serve` or `migrate`"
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
    let pool = db::connect_lazy(config.database_url.expose(), 2)
        .map_err(|_| "DATABASE_URL is not a valid PostgreSQL URL".to_owned())?;
    db::run_migrations(&pool)
        .await
        .map_err(|e| format!("migration failed: {e}"))?;
    tracing::info!("migrations are up to date");
    Ok(())
}

async fn serve(config: AppConfig) -> Result<(), String> {
    let pool = db::connect_lazy(
        config.database_url.expose(),
        config.database_max_connections,
    )
    .map_err(|_| "DATABASE_URL is not a valid PostgreSQL URL".to_owned())?;
    let redis = RedisCheck::new(config.redis_url.expose())
        .map_err(|_| "REDIS_URL is not a valid Redis URL".to_owned())?;
    let storage = S3ObjectStore::new(&config.storage)
        .map_err(|_| "object storage configuration is invalid".to_owned())?;
    let mail = SmtpMailSender::new(&config.smtp)
        .map_err(|_| "SMTP configuration is invalid".to_owned())?;

    let checks: Vec<Arc<dyn DependencyCheck>> = vec![
        Arc::new(PostgresCheck::new(pool)),
        Arc::new(redis),
        Arc::new(StorageCheck::new(storage)),
        Arc::new(SmtpCheck::new(mail)),
    ];
    let state = AppState::new(checks, Duration::from_secs(2));
    let router = app::build(state, &config.http);

    let listener = tokio::net::TcpListener::bind(config.http.bind_addr)
        .await
        .map_err(|e| format!("could not bind {}: {e}", config.http.bind_addr))?;
    tracing::info!(
        addr = %config.http.bind_addr,
        environment = config.environment.as_str(),
        "dhabok-api listening"
    );
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|e| format!("server error: {e}"))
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
