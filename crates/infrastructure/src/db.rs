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
    connect_as_lazy(database_url, max_connections, "SET ROLE dhabok_app")
}

/// The role the admin module runs as (migration `20261202000007_admin_foundation.sql`).
/// Also NOBYPASSRLS: it reads across tenants only through explicit policies
/// and writes only the columns that migration grants.
pub const ADMIN_ROLE: &str = "dhabok_admin";

/// Creates a lazy pool whose connections switch to [`ADMIN_ROLE`]. Only the
/// admin module (`/api/v1/admin/*`) uses it.
///
/// # Errors
/// Returns an error if the connection URL is malformed.
pub fn connect_admin_lazy(database_url: &str, max_connections: u32) -> Result<PgPool, sqlx::Error> {
    connect_as_lazy(database_url, max_connections, "SET ROLE dhabok_admin")
}

/// Checks that a connection's login is `role` itself and can't become more:
/// not a superuser, no BYPASSRLS or CREATEROLE, and not a member of any role
/// that is (including the database owner). Then no SQL run on the connection,
/// even injected, can switch back to the owner.
const LIMITED_LOGIN_CHECK: &str = "\
SELECT session_user = $1
   AND current_user = $1
   AND NOT EXISTS (
       SELECT 1 FROM pg_roles r
        WHERE (r.rolsuper OR r.rolbypassrls OR r.rolcreaterole
               OR r.oid = (SELECT datdba FROM pg_database WHERE datname = current_database()))
          AND pg_has_role(session_user, r.oid, 'MEMBER'))";

/// Creates a lazy pool that logs in directly as `role` (staging and
/// production: `APP_DATABASE_URL`, `ADMIN_DATABASE_URL`), so the process never
/// holds the owner's password. Every new connection is checked with
/// [`LIMITED_LOGIN_CHECK`]; a login that could become the owner or a
/// superuser is refused.
///
/// # Errors
/// Returns an error if the connection URL is malformed.
pub fn connect_login_lazy(
    database_url: &str,
    max_connections: u32,
    role: &'static str,
) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(3))
        .after_connect(move |conn, _meta| {
            Box::pin(async move {
                let limited: bool = sqlx::query_scalar(LIMITED_LOGIN_CHECK)
                    .bind(role)
                    .fetch_one(&mut *conn)
                    .await?;
                if limited {
                    Ok(())
                } else {
                    tracing::error!(
                        role,
                        "database login is not limited to its role; refusing it"
                    );
                    Err(sqlx::Error::Configuration(
                        format!("the database login for {role} is not limited to that role").into(),
                    ))
                }
            })
        })
        .connect_lazy(database_url)
}

fn connect_as_lazy(
    database_url: &str,
    max_connections: u32,
    set_role: &'static str,
) -> Result<PgPool, sqlx::Error> {
    use sqlx::Executor as _;
    PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(3))
        .after_connect(move |conn, _meta| {
            Box::pin(async move {
                conn.execute(set_role).await?;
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

/// Advisory-lock key that serialises migrations of several databases on one
/// PostgreSQL server ("dhabokmg" in ASCII).
const MIGRATE_LOCK_KEY: i64 = 0x6468_6162_6f6b_6d67;

/// Runs migrations on `target` while holding an advisory lock in the database
/// behind `lock_pool`. Use it when several databases on one server migrate at
/// the same time (parallel tests). Roles are shared by the whole server, and
/// SQLx's own lock only covers one database, so without this two databases can
/// both try to create `dhabok_app`. Advisory locks belong to a database, so
/// every caller must pass a `lock_pool` for the same database.
///
/// # Errors
/// Returns an error if the lock can't be taken or a migration fails.
pub async fn run_migrations_serialized(
    lock_pool: &PgPool,
    target: &PgPool,
) -> Result<(), sqlx::migrate::MigrateError> {
    let mut lock = lock_pool.acquire().await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(MIGRATE_LOCK_KEY)
        .execute(&mut *lock)
        .await?;
    let result = MIGRATOR.run(target).await;
    // Release even if a migration failed; closing the connection would too.
    let unlocked = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(MIGRATE_LOCK_KEY)
        .execute(&mut *lock)
        .await;
    result?;
    unlocked?;
    Ok(())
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
