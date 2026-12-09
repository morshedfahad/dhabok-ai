//! Adversarial tenant and workspace isolation tests (threats TEN-1 to TEN-4),
//! against a freshly migrated database, using the restricted application role
//! so row-level security is live.
//!
//! ```text
//! pnpm infra:up
//! cargo test -p tenancy --test isolation -- --ignored
//! ```

use std::collections::HashMap;
use std::sync::OnceLock;

use identity::session::CurrentUser;
use sqlx::PgPool;
use tenancy::invitations::{self, NewInvitation};
use tenancy::{RequestMeta, TenancyError, members, teams, tenants, workspaces};
use uuid::Uuid;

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

struct Db {
    server: PgPool,
    name: String,
    /// Owner connection: migrations and test setup only.
    owner: PgPool,
    /// Application connection: runs as `dhabok_app`, row-level security on.
    app: PgPool,
}

impl Db {
    async fn new() -> Self {
        let url = database_url();
        let server = infrastructure::db::connect_lazy(&url, 2).unwrap_or_else(|e| panic!("{e}"));
        let name = format!("dhabok_tenancy_{}", Uuid::now_v7().simple());
        // Audited: generated UUID in hex.
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}")))
            .execute(&server)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let base = url.rsplit_once('/').map(|(b, _)| b).unwrap_or_default();
        let db_url = format!("{base}/{name}");
        let owner = infrastructure::db::connect_lazy(&db_url, 2).unwrap_or_else(|e| panic!("{e}"));
        infrastructure::db::run_migrations_serialized(&server, &owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let app =
            infrastructure::db::connect_app_lazy(&db_url, 5).unwrap_or_else(|e| panic!("{e}"));
        Self {
            server,
            name,
            owner,
            app,
        }
    }

    async fn drop(self) {
        self.app.close().await;
        self.owner.close().await;
        let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
            "DROP DATABASE IF EXISTS {} WITH (FORCE)",
            self.name
        )))
        .execute(&self.server)
        .await;
    }

    /// A verified user, created directly.
    async fn user(&self, email: &str, name: &str) -> CurrentUser {
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO users (id, email, display_name, email_verified_at) VALUES ($1, $2, $3, now())")
            .bind(id)
            .bind(email)
            .bind(name)
            .execute(&self.owner)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        CurrentUser {
            id,
            email: email.into(),
            display_name: name.into(),
            locale: "en".into(),
            email_verified: true,
        }
    }

    /// The plain token from the newest queued invitation email to `email`.
    async fn invitation_token(&self, email: &str) -> String {
        let link: String = sqlx::query_scalar(
            "SELECT payload->>'link' FROM system_email_outbox
              WHERE to_email = $1::citext AND template_key = 'invitation'
              ORDER BY created_at DESC LIMIT 1",
        )
        .bind(email)
        .fetch_one(&self.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
        link.split("token=").nth(1).unwrap_or_default().to_owned()
    }
}

fn meta() -> RequestMeta {
    RequestMeta {
        request_id: Some("test-request".into()),
        ip: None,
    }
}

fn not_found<T: std::fmt::Debug>(r: Result<T, TenancyError>) -> bool {
    matches!(r, Err(TenancyError::NotFound))
}

fn forbidden<T: std::fmt::Debug>(r: Result<T, TenancyError>) -> bool {
    matches!(r, Err(TenancyError::Forbidden))
}

/// Two tenants: A (owned by alice) and B (owned by bob).
async fn two_tenants(
    db: &Db,
) -> (
    CurrentUser,
    tenants::TenantView,
    CurrentUser,
    tenants::TenantView,
) {
    let alice = db.user("alice@example.com", "Alice").await;
    let bob = db.user("bob@example.com", "Bob").await;
    let a = tenants::create(&db.app, alice.id, "Acme Trading", "en", &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let b = tenants::create(&db.app, bob.id, "Bengal Foods", "bn-BD", &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    (alice, a, bob, b)
}

// ---------- tests ----------

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn creating_a_tenant_makes_an_owner_a_default_workspace_and_an_audit_event() {
    let db = Db::new().await;
    let (alice, a, _, _) = two_tenants(&db).await;
    assert_eq!(a.slug, "acme-trading");
    assert_eq!(a.my_roles, vec!["tenant_owner"]);
    let ws = workspaces::list(&db.app, alice.id, a.id)
        .await
        .unwrap_or_default();
    assert_eq!(ws.len(), 1);
    assert!(ws[0].is_default);
    let log = tenants::audit_log(&db.app, alice.id, a.id, 10)
        .await
        .unwrap_or_default();
    assert_eq!(log[0].action, "tenant.created");
    assert_eq!(log[0].request_id.as_deref(), Some("test-request"));
    let mine = tenants::list_mine(&db.app, alice.id)
        .await
        .unwrap_or_default();
    assert_eq!(mine.len(), 1, "alice sees only her own tenant");
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn another_tenants_resources_are_not_found_by_id() {
    let db = Db::new().await;
    let (alice, a, bob, b) = two_tenants(&db).await;
    let a_ws = workspaces::list(&db.app, alice.id, a.id)
        .await
        .unwrap_or_default()[0]
        .id;
    let b_ws = workspaces::list(&db.app, bob.id, b.id)
        .await
        .unwrap_or_default()[0]
        .id;

    // Bob guesses Acme's IDs.
    assert!(not_found(tenants::get(&db.app, bob.id, a.id).await));
    assert!(not_found(workspaces::list(&db.app, bob.id, a.id).await));
    assert!(not_found(
        workspaces::get(&db.app, bob.id, a.id, a_ws).await
    ));
    assert!(not_found(members::list(&db.app, bob.id, a.id, None).await));
    assert!(not_found(teams::list(&db.app, bob.id, a.id, a_ws).await));
    assert!(not_found(
        tenants::audit_log(&db.app, bob.id, a.id, 10).await
    ));
    assert!(not_found(
        workspaces::create(&db.app, bob.id, a.id, "Intrusion", &meta()).await
    ));
    // Mixing his own tenant ID with Acme's workspace ID finds nothing either.
    assert!(not_found(
        workspaces::get(&db.app, bob.id, b.id, a_ws).await
    ));
    assert!(not_found(
        teams::create(&db.app, bob.id, b.id, a_ws, "x", &meta()).await
    ));
    // Inviting into another tenant is refused without revealing it.
    let invite = NewInvitation {
        email: "eve@example.com",
        role: "member",
        workspace_id: None,
    };
    assert!(not_found(
        invitations::create(&db.app, &bob, a.id, invite, "http://x", &meta()).await
    ));

    // And Bob's own data is intact.
    assert!(workspaces::get(&db.app, bob.id, b.id, b_ws).await.is_ok());
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn a_workspace_member_cannot_reach_another_workspace_in_the_same_tenant() {
    let db = Db::new().await;
    let (alice, a, _, _) = two_tenants(&db).await;
    let w1 = workspaces::list(&db.app, alice.id, a.id)
        .await
        .unwrap_or_default()[0]
        .id;
    let w2 = workspaces::create(&db.app, alice.id, a.id, "Finance", &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"))
        .id;
    teams::create(&db.app, alice.id, a.id, w2, "Payroll", &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));

    let carol = db.user("carol@example.com", "Carol").await;
    let invite = NewInvitation {
        email: "carol@example.com",
        role: "member",
        workspace_id: Some(w1),
    };
    invitations::create(&db.app, &alice, a.id, invite, "http://x", &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let token = db.invitation_token("carol@example.com").await;
    invitations::accept(&db.app, &carol, &token, &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));

    // Carol sees the tenant and workspace 1 only.
    assert!(tenants::get(&db.app, carol.id, a.id).await.is_ok());
    let visible: Vec<Uuid> = workspaces::list(&db.app, carol.id, a.id)
        .await
        .unwrap_or_default()
        .iter()
        .map(|w| w.id)
        .collect();
    assert_eq!(visible, vec![w1]);
    assert!(workspaces::get(&db.app, carol.id, a.id, w1).await.is_ok());
    assert!(not_found(
        workspaces::get(&db.app, carol.id, a.id, w2).await
    ));
    assert!(not_found(teams::list(&db.app, carol.id, a.id, w2).await));
    assert!(not_found(
        members::list(&db.app, carol.id, a.id, Some(w2)).await
    ));
    // Visible but not permitted: 403, not 404.
    assert!(forbidden(
        members::list(&db.app, carol.id, a.id, None).await
    ));
    assert!(forbidden(
        workspaces::create(&db.app, carol.id, a.id, "Mine", &meta()).await
    ));
    assert!(forbidden(
        teams::create(&db.app, carol.id, a.id, w1, "Rogue", &meta()).await
    ));
    assert!(forbidden(
        tenants::audit_log(&db.app, carol.id, a.id, 10).await
    ));
    let invite = NewInvitation {
        email: "dave@example.com",
        role: "member",
        workspace_id: Some(w1),
    };
    assert!(forbidden(
        invitations::create(&db.app, &carol, a.id, invite, "http://x", &meta()).await
    ));
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn invitations_are_single_use_expiring_and_bound_to_the_email() {
    let db = Db::new().await;
    let (alice, a, bob, _) = two_tenants(&db).await;
    let dina = db.user("dina@example.com", "Dina").await;

    let invite = NewInvitation {
        email: "Dina@Example.com",
        role: "auditor",
        workspace_id: None,
    };
    invitations::create(&db.app, &alice, a.id, invite, "http://x", &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let token = db.invitation_token("dina@example.com").await;

    // Someone else holding the link can't use it.
    assert!(matches!(
        invitations::accept(&db.app, &bob, &token, &meta()).await,
        Err(TenancyError::InvalidInvitation)
    ));
    // The invitee can, exactly once.
    let joined = invitations::accept(&db.app, &dina, &token, &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(joined.my_roles, vec!["auditor"]);
    assert!(matches!(
        invitations::accept(&db.app, &dina, &token, &meta()).await,
        Err(TenancyError::InvalidInvitation)
    ));
    // The auditor can read the audit log.
    assert!(
        tenants::audit_log(&db.app, dina.id, a.id, 50)
            .await
            .is_ok_and(|l| l.iter().any(|e| e.action == "member.joined"))
    );

    // Expired invitations are refused.
    let erin = db.user("erin@example.com", "Erin").await;
    let invite = NewInvitation {
        email: "erin@example.com",
        role: "member",
        workspace_id: None,
    };
    invitations::create(&db.app, &alice, a.id, invite, "http://x", &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let token = db.invitation_token("erin@example.com").await;
    sqlx::query("UPDATE invitations SET expires_at = now() - interval '1 second' WHERE email = 'erin@example.com'")
        .execute(&db.owner)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(
        invitations::accept(&db.app, &erin, &token, &meta()).await,
        Err(TenancyError::InvalidInvitation)
    ));

    // Revoked invitations are refused.
    let invite = NewInvitation {
        email: "erin@example.com",
        role: "member",
        workspace_id: None,
    };
    let inv = invitations::create(&db.app, &alice, a.id, invite, "http://x", &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let token = db.invitation_token("erin@example.com").await;
    invitations::revoke(&db.app, alice.id, a.id, inv.id, &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(
        invitations::accept(&db.app, &erin, &token, &meta()).await,
        Err(TenancyError::InvalidInvitation)
    ));
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn role_escalation_through_invitations_is_refused() {
    let db = Db::new().await;
    let (alice, a, _, _) = two_tenants(&db).await;
    let w1 = workspaces::list(&db.app, alice.id, a.id)
        .await
        .unwrap_or_default()[0]
        .id;
    let wes = db.user("wes@example.com", "Wes").await;
    let invite = NewInvitation {
        email: "wes@example.com",
        role: "workspace_admin",
        workspace_id: Some(w1),
    };
    invitations::create(&db.app, &alice, a.id, invite, "http://x", &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let token = db.invitation_token("wes@example.com").await;
    invitations::accept(&db.app, &wes, &token, &meta())
        .await
        .unwrap_or_else(|e| panic!("{e}"));

    // A workspace admin can invite into their workspace...
    let ok = NewInvitation {
        email: "new@example.com",
        role: "member",
        workspace_id: Some(w1),
    };
    assert!(
        invitations::create(&db.app, &wes, a.id, ok, "http://x", &meta())
            .await
            .is_ok()
    );
    // ...but not tenant-wide, and not as owner.
    let wide = NewInvitation {
        email: "x@example.com",
        role: "member",
        workspace_id: None,
    };
    assert!(forbidden(
        invitations::create(&db.app, &wes, a.id, wide, "http://x", &meta()).await
    ));
    let owner = NewInvitation {
        email: "x@example.com",
        role: "tenant_owner",
        workspace_id: Some(w1),
    };
    assert!(matches!(
        invitations::create(&db.app, &wes, a.id, owner, "http://x", &meta()).await,
        Err(TenancyError::Validation(_))
    ));
    // Platform roles can never be granted through a tenant invitation.
    let platform = NewInvitation {
        email: "x@example.com",
        role: "platform_admin",
        workspace_id: None,
    };
    assert!(matches!(
        invitations::create(&db.app, &alice, a.id, platform, "http://x", &meta()).await,
        Err(TenancyError::Validation(_))
    ));
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn row_level_security_hides_other_tenants_even_without_a_where_clause() {
    let db = Db::new().await;
    let (alice, a, _, b) = two_tenants(&db).await;
    let mut tx = tenancy::context::scoped(&db.app, alice.id, Some(a.id))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let tenants_seen: Vec<Uuid> = sqlx::query_scalar("SELECT tenant_id FROM workspaces")
        .fetch_all(&mut *tx)
        .await
        .unwrap_or_default();
    assert!(!tenants_seen.is_empty());
    assert!(
        tenants_seen.iter().all(|t| *t == a.id),
        "a bug that forgets WHERE tenant_id still can't see tenant B"
    );
    let audit_seen: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE tenant_id = $1")
            .bind(b.id)
            .fetch_one(&mut *tx)
            .await
            .unwrap_or(-1);
    assert_eq!(audit_seen, 0);
    // Writing into tenant B from tenant A's context is rejected.
    let write =
        sqlx::query("INSERT INTO workspaces (id, tenant_id, name, slug) VALUES ($1, $2, 'x', 'x')")
            .bind(Uuid::now_v7())
            .bind(b.id)
            .execute(&mut *tx)
            .await;
    assert!(write.is_err());
    drop(tx);

    // No context at all: nothing tenant-owned is visible.
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM workspaces")
        .fetch_one(&db.app)
        .await
        .unwrap_or(-1);
    assert_eq!(count, 0);
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn audit_log_is_append_only_for_the_application() {
    let db = Db::new().await;
    let (alice, a, _, _) = two_tenants(&db).await;
    let mut tx = tenancy::context::scoped(&db.app, alice.id, Some(a.id))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let update = sqlx::query("UPDATE audit_events SET action = 'tampered'")
        .execute(&mut *tx)
        .await;
    assert!(update.is_err(), "no UPDATE grant");
    drop(tx);
    let mut tx = tenancy::context::scoped(&db.app, alice.id, Some(a.id))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let delete = sqlx::query("DELETE FROM audit_events")
        .execute(&mut *tx)
        .await;
    assert!(delete.is_err(), "no DELETE grant");
    drop(tx);
    // Even the owner role is stopped by the trigger.
    let owner_update = sqlx::query("UPDATE audit_events SET action = 'tampered'")
        .execute(&db.owner)
        .await;
    assert!(owner_update.is_err());
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn every_tenant_owned_table_has_forced_row_level_security() {
    let db = Db::new().await;
    let missing: Vec<String> = sqlx::query_scalar(
        "SELECT c.relname::text FROM pg_class c
           JOIN pg_namespace n ON n.oid = c.relnamespace AND n.nspname = 'public'
          WHERE c.relkind = 'r'
            AND EXISTS (SELECT 1 FROM pg_attribute a WHERE a.attrelid = c.oid AND a.attname = 'tenant_id' AND NOT a.attisdropped)
            AND NOT (c.relrowsecurity AND c.relforcerowsecurity)
          ORDER BY 1",
    )
    .fetch_all(&db.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        missing.is_empty(),
        "tenant tables without forced RLS: {missing:?}"
    );
    db.drop().await;
}

#[tokio::test]
#[ignore = "needs PostgreSQL (pnpm infra:up)"]
async fn security_definer_functions_are_locked_down() {
    let db = Db::new().await;
    // Functions that run with their owner's rights must pin search_path
    // (no hijacking through a schema the caller controls) and must not be
    // callable by everyone (PUBLIC); each is granted to the roles that need it.
    let loose: Vec<String> = sqlx::query_scalar(
        "SELECT p.proname::text FROM pg_proc p
           JOIN pg_namespace n ON n.oid = p.pronamespace AND n.nspname = 'public'
          WHERE p.prosecdef
            AND (NOT coalesce(p.proconfig::text LIKE '%search_path=%', false)
                 OR p.proacl IS NULL
                 OR EXISTS (SELECT 1 FROM aclexplode(p.proacl) x
                             WHERE x.grantee = 0 AND x.privilege_type = 'EXECUTE'))
          ORDER BY 1",
    )
    .fetch_all(&db.owner)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        loose.is_empty(),
        "definer functions not locked down: {loose:?}"
    );
    db.drop().await;
}
