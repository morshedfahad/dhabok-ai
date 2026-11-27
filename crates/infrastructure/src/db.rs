//! PostgreSQL connection pool and migrations.

use std::time::Duration;

use async_trait::async_trait;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

use crate::health::{CheckError, DependencyCheck};

/// Embedded SQLx migrations from the repository's `migrations/` folder.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// Creates a pool that connects lazily, so the API can start (and report
/// "not ready") while the database is still coming up.
///
/// # Errors
/// Returns an error if the connection URL is malformed.
pub fn connect_lazy(database_url: &str, max_connections: u32) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(3))
        .connect_lazy(database_url)
}

/// The non-superuser role the application runs as. Row-level security applies
/// to it (migration `20261127000004_tenancy.sql` creates it).
pub const APP_ROLE: &str = "dhabok_app";

/// Creates a lazy pool whose connections switch to [`APP_ROLE`], so
/// row-level security is enforced even when the login user is a superuser.
/// Use this for serving requests and workers; use [`connect_lazy`] only for
/// migrations and test setup.
///
/// # Errors
/// Returns an error if the connection URL is malformed.
pub fn connect_app_lazy(database_url: &str, max_connections: u32) -> Result<PgPool, sqlx::Error> {
    use sqlx::Executor as _;
    PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(3))
        .after_connect(|conn, _meta| {
            Box::pin(async move {
                conn.execute("SET ROLE dhabok_app").await?;
                Ok(())
            })
        })
        .connect_lazy(database_url)
}

/// Applies all pending migrations. Already-applied migrations are skipped,
/// so running this twice is a no-op.
///
/// # Errors
/// Returns an error if a migration fails or a previously applied migration
/// was changed.
pub async fn run_migrations(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    MIGRATOR.run(pool).await
}

/// Readiness check for PostgreSQL.
pub struct PostgresCheck {
    pool: PgPool,
}

impl PostgresCheck {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl DependencyCheck for PostgresCheck {
    fn name(&self) -> &'static str {
        "postgres"
    }

    async fn check(&self) -> Result<(), CheckError> {
        sqlx::query("SELECT 1")
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(|e| CheckError(format!("query failed: {}", sanitize(&e))))
    }
}

/// SQLx errors can include the connection target; keep only the error kind.
fn sanitize(err: &sqlx::Error) -> &'static str {
    match err {
        sqlx::Error::PoolTimedOut => "pool timed out",
        sqlx::Error::Io(_) => "connection error",
        sqlx::Error::Tls(_) => "tls error",
        sqlx::Error::Database(_) => "database error",
        _ => "unavailable",
    }
}
