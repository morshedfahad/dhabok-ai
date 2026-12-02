-- Phase 2, slice 3: admin foundation.
--
-- 1. Two-step verification (TOTP + one-time recovery codes). Required for
--    platform staff before any admin endpoint answers.
-- 2. Platform permissions (`admin.*`) for the platform roles seeded in
--    migration 004, so the platform roles finally grant something.
-- 3. An append-only platform audit log for staff actions.
-- 4. A separate database role, `dhabok_admin`, used only by the admin module.
--    Like `dhabok_app` it is NOBYPASSRLS: it reads across tenants only through
--    the explicit policies below, and it can change only the columns granted
--    here (account and organization status, session revocation).
--
-- Additive only: no existing table, row or privilege of `dhabok_app` changes.

-- ---------- two-step verification ----------
-- The TOTP secret is sealed with the master key (AES-256-GCM, bound to the
-- user ID), never stored in clear. `last_used_step` stops a code being
-- replayed inside its 30-second window.
CREATE TABLE user_mfa_totp (
    user_id        uuid PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    secret_sealed  bytea NOT NULL,
    confirmed_at   timestamptz,
    last_used_step bigint NOT NULL DEFAULT 0,
    created_at     timestamptz NOT NULL DEFAULT now()
);

-- One-time recovery codes. Only SHA-256 hashes are stored.
CREATE TABLE mfa_recovery_codes (
    id         uuid PRIMARY KEY,
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    code_hash  bytea NOT NULL,
    used_at    timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (user_id, code_hash)
);

GRANT SELECT, INSERT, UPDATE, DELETE ON user_mfa_totp, mfa_recovery_codes TO dhabok_app;

-- ---------- platform permissions ----------
-- Which side of the product a permission belongs to. Platform roles hold only
-- platform permissions; tenant roles only tenant ones.
ALTER TABLE permissions
    ADD COLUMN scope text NOT NULL DEFAULT 'tenant' CHECK (scope IN ('platform', 'tenant'));

INSERT INTO permissions (key, scope) VALUES
    ('admin.access', 'platform'),
    ('admin.users.read', 'platform'),
    ('admin.users.manage', 'platform'),
    ('admin.tenants.read', 'platform'),
    ('admin.tenants.manage', 'platform'),
    ('admin.roles.read', 'platform'),
    ('admin.roles.manage', 'platform'),
    ('admin.settings.read', 'platform'),
    ('admin.settings.manage', 'platform'),
    ('admin.audit.read', 'platform');

-- Defaults. Platform owners can change these from the Admin Portal later
-- (admin.roles.manage); only owners can grant staff roles.
INSERT INTO role_permissions (role_key, permission_key)
SELECT 'platform_owner', key FROM permissions WHERE scope = 'platform';
INSERT INTO role_permissions (role_key, permission_key)
SELECT 'platform_admin', key FROM permissions
 WHERE scope = 'platform' AND key <> 'admin.roles.manage';
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('security_admin', 'admin.access'), ('security_admin', 'admin.users.read'),
    ('security_admin', 'admin.users.manage'), ('security_admin', 'admin.tenants.read'),
    ('security_admin', 'admin.roles.read'), ('security_admin', 'admin.settings.read'),
    ('security_admin', 'admin.audit.read'),
    ('support_operator', 'admin.access'), ('support_operator', 'admin.users.read'),
    ('support_operator', 'admin.tenants.read'), ('support_operator', 'admin.audit.read'),
    ('billing_admin', 'admin.access'), ('billing_admin', 'admin.tenants.read');

-- Who granted a staff role, for accountability.
ALTER TABLE platform_role_bindings ADD COLUMN granted_by text;

-- ---------- platform audit log ----------
CREATE TABLE platform_audit_events (
    id            uuid PRIMARY KEY,
    -- NULL for actions from the command line (see `actor_label`).
    actor_user_id uuid REFERENCES users (id) ON DELETE SET NULL,
    actor_label   text NOT NULL,
    action        text NOT NULL,
    target_type   text,
    target_id     text,
    details       jsonb NOT NULL DEFAULT '{}'::jsonb,
    request_id    text,
    ip            inet,
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX platform_audit_events_created_idx ON platform_audit_events (created_at DESC);
CREATE TRIGGER platform_audit_events_append_only BEFORE UPDATE OR DELETE ON platform_audit_events
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- ---------- admin database role ----------
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'dhabok_admin') THEN
        CREATE ROLE dhabok_admin NOLOGIN NOSUPERUSER NOBYPASSRLS NOCREATEDB NOCREATEROLE;
    END IF;
END
$$;
DO $$
BEGIN
    EXECUTE format('GRANT dhabok_admin TO %I', current_user);
END
$$;
GRANT USAGE ON SCHEMA public TO dhabok_admin;

-- Read: catalogue, staff roles, accounts, organizations and logs.
GRANT SELECT ON roles, permissions, role_permissions, platform_role_bindings,
    users, tenants, workspaces, memberships, security_events, audit_events
    TO dhabok_admin;
-- MFA status only, never the sealed secret or recovery code hashes.
GRANT SELECT (user_id, confirmed_at, created_at) ON user_mfa_totp TO dhabok_admin;
-- Sessions without their token and CSRF hashes.
GRANT SELECT (id, user_id, created_at, last_seen_at, idle_expires_at, expires_at, revoked_at, ip, user_agent)
    ON sessions TO dhabok_admin;

-- Write: only these columns.
GRANT UPDATE (status, updated_at) ON users TO dhabok_admin;
GRANT UPDATE (status) ON tenants TO dhabok_admin;
GRANT UPDATE (revoked_at) ON sessions TO dhabok_admin;
GRANT SELECT, INSERT ON platform_audit_events TO dhabok_admin;

-- Cross-tenant visibility for the admin role only. Policies are permissive,
-- so these add to the tenant policies for `dhabok_admin` and change nothing
-- for `dhabok_app`, which is not a member of `dhabok_admin`.
CREATE POLICY tenants_platform_read ON tenants FOR SELECT TO dhabok_admin USING (true);
CREATE POLICY tenants_platform_status ON tenants FOR UPDATE TO dhabok_admin USING (true) WITH CHECK (true);
CREATE POLICY memberships_platform_read ON memberships FOR SELECT TO dhabok_admin USING (true);
CREATE POLICY workspaces_platform_read ON workspaces FOR SELECT TO dhabok_admin USING (true);
CREATE POLICY audit_events_platform_read ON audit_events FOR SELECT TO dhabok_admin USING (true);
