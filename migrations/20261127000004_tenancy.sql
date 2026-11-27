-- Phase 2, slice 2: tenants, workspaces, memberships, roles, teams,
-- invitations, audit and security events (ADR-001).
--
-- Defence in depth (threat TEN-3): the application connects, then switches to
-- the non-superuser role `dhabok_app`. Row-level security applies to that role
-- on every tenant-owned table, keyed on the transaction-local settings
-- `app.tenant_id` and `app.user_id`. Queries still filter by tenant explicitly.

-- ---------- application role ----------
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'dhabok_app') THEN
        CREATE ROLE dhabok_app NOLOGIN NOSUPERUSER NOBYPASSRLS NOCREATEDB NOCREATEROLE;
    END IF;
END
$$;
-- Let the connecting user switch to it.
DO $$
BEGIN
    EXECUTE format('GRANT dhabok_app TO %I', current_user);
END
$$;
GRANT USAGE ON SCHEMA public TO dhabok_app;

-- Helpers that read the request context. NULL when not set.
CREATE FUNCTION app_tenant_id() RETURNS uuid LANGUAGE sql STABLE AS
$$ SELECT nullif(current_setting('app.tenant_id', true), '')::uuid $$;
CREATE FUNCTION app_user_id() RETURNS uuid LANGUAGE sql STABLE AS
$$ SELECT nullif(current_setting('app.user_id', true), '')::uuid $$;

-- Rejects UPDATE and DELETE on append-only tables.
CREATE FUNCTION reject_change() RETURNS trigger LANGUAGE plpgsql AS
$$ BEGIN RAISE EXCEPTION '% is append-only', TG_TABLE_NAME; END $$;

-- ---------- catalogue (platform scope) ----------
CREATE TABLE roles (
    key         text PRIMARY KEY,
    kind        text NOT NULL CHECK (kind IN ('platform', 'tenant', 'bundle')),
    -- Where a binding of this role may apply.
    scope_level text NOT NULL CHECK (scope_level IN ('platform', 'tenant', 'workspace'))
);
CREATE TABLE permissions (key text PRIMARY KEY);
CREATE TABLE role_permissions (
    role_key       text NOT NULL REFERENCES roles (key),
    permission_key text NOT NULL REFERENCES permissions (key),
    PRIMARY KEY (role_key, permission_key)
);

-- The canonical role list (master spec §3). Module roles arrive with modules.
INSERT INTO roles (key, kind, scope_level) VALUES
    ('platform_owner', 'platform', 'platform'),
    ('platform_admin', 'platform', 'platform'),
    ('billing_admin', 'platform', 'platform'),
    ('security_admin', 'platform', 'platform'),
    ('support_operator', 'platform', 'platform'),
    ('tenant_owner', 'tenant', 'tenant'),
    ('workspace_admin', 'tenant', 'workspace'),
    ('team_manager', 'tenant', 'workspace'),
    ('member', 'tenant', 'workspace'),
    ('developer', 'tenant', 'workspace'),
    ('auditor', 'tenant', 'workspace'),
    -- Permission bundles granted on top of a role (master spec §3). Their
    -- agent and workflow permissions are added in Phases 7 and 8.
    ('builder', 'bundle', 'workspace'),
    ('operator', 'bundle', 'workspace'),
    ('reviewer', 'bundle', 'workspace');

INSERT INTO permissions (key) VALUES
    ('tenant.read'), ('tenant.update'),
    ('workspace.create'), ('workspace.read'), ('workspace.update'),
    ('member.read'), ('member.invite'), ('member.remove'), ('member.role.assign'),
    ('team.read'), ('team.manage'),
    ('audit.read');

INSERT INTO role_permissions (role_key, permission_key)
SELECT 'tenant_owner', key FROM permissions;
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('workspace_admin', 'tenant.read'), ('workspace_admin', 'workspace.read'),
    ('workspace_admin', 'workspace.update'), ('workspace_admin', 'member.read'),
    ('workspace_admin', 'member.invite'), ('workspace_admin', 'team.read'),
    ('workspace_admin', 'team.manage'), ('workspace_admin', 'audit.read'),
    ('team_manager', 'tenant.read'), ('team_manager', 'workspace.read'),
    ('team_manager', 'member.read'), ('team_manager', 'team.read'), ('team_manager', 'team.manage'),
    ('member', 'tenant.read'), ('member', 'workspace.read'), ('member', 'member.read'), ('member', 'team.read'),
    ('developer', 'tenant.read'), ('developer', 'workspace.read'), ('developer', 'member.read'), ('developer', 'team.read'),
    ('auditor', 'tenant.read'), ('auditor', 'workspace.read'), ('auditor', 'member.read'),
    ('auditor', 'team.read'), ('auditor', 'audit.read');

-- ---------- tenancy ----------
CREATE TABLE tenants (
    id             uuid PRIMARY KEY,
    name           text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    slug           text NOT NULL UNIQUE CHECK (slug ~ '^[a-z0-9](?:[a-z0-9-]{0,46}[a-z0-9])?$'),
    status         text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
    default_locale text NOT NULL DEFAULT 'en' CHECK (default_locale IN ('en', 'bn-BD')),
    created_by     uuid NOT NULL REFERENCES users (id),
    created_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE workspaces (
    id         uuid PRIMARY KEY,
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    name       text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    slug       text NOT NULL CHECK (slug ~ '^[a-z0-9](?:[a-z0-9-]{0,46}[a-z0-9])?$'),
    is_default boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, slug),
    UNIQUE (tenant_id, id)
);
CREATE UNIQUE INDEX workspaces_one_default ON workspaces (tenant_id) WHERE is_default;

CREATE TABLE memberships (
    id         uuid PRIMARY KEY,
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    status     text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, user_id),
    UNIQUE (tenant_id, id)
);
CREATE INDEX memberships_user_idx ON memberships (user_id);

-- A role granted to a member, tenant-wide (workspace_id NULL) or in one workspace.
CREATE TABLE role_bindings (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL,
    workspace_id  uuid,
    membership_id uuid NOT NULL,
    role_key      text NOT NULL REFERENCES roles (key),
    created_at    timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, membership_id) REFERENCES memberships (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX role_bindings_unique
    ON role_bindings (membership_id, role_key, coalesce(workspace_id, '00000000-0000-0000-0000-000000000000'));
CREATE INDEX role_bindings_tenant_idx ON role_bindings (tenant_id, membership_id);

-- Platform staff roles. Global scope; require MFA (enforced in slice 3).
CREATE TABLE platform_role_bindings (
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role_key   text NOT NULL REFERENCES roles (key),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, role_key)
);

CREATE TABLE teams (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL,
    workspace_id uuid NOT NULL,
    name         text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    created_at   timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, workspace_id, name),
    UNIQUE (tenant_id, id)
);

CREATE TABLE team_members (
    tenant_id     uuid NOT NULL,
    workspace_id  uuid NOT NULL,
    team_id       uuid NOT NULL,
    membership_id uuid NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (team_id, membership_id),
    FOREIGN KEY (tenant_id, team_id) REFERENCES teams (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, membership_id) REFERENCES memberships (tenant_id, id) ON DELETE CASCADE
);

-- Single-use invitations, bound to an email address.
CREATE TABLE invitations (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    workspace_id uuid,
    email        citext NOT NULL,
    role_key     text NOT NULL REFERENCES roles (key),
    token_hash   bytea NOT NULL UNIQUE,
    invited_by   uuid NOT NULL REFERENCES users (id),
    expires_at   timestamptz NOT NULL,
    accepted_at  timestamptz,
    accepted_by  uuid REFERENCES users (id),
    revoked_at   timestamptz,
    created_at   timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX invitations_tenant_idx ON invitations (tenant_id, created_at DESC);

-- ---------- audit (append-only) ----------
CREATE TABLE audit_events (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    workspace_id  uuid,
    actor_user_id uuid,
    action        text NOT NULL,
    target_type   text NOT NULL,
    target_id     text,
    request_id    text,
    ip            inet,
    metadata      jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX audit_events_tenant_idx ON audit_events (tenant_id, created_at DESC);
CREATE TRIGGER audit_events_append_only BEFORE UPDATE OR DELETE ON audit_events
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- Account-level security events (sign-in, sign-out, resets). Global scope.
CREATE TABLE security_events (
    id         uuid PRIMARY KEY,
    user_id    uuid REFERENCES users (id) ON DELETE SET NULL,
    action     text NOT NULL,
    outcome    text NOT NULL CHECK (outcome IN ('success', 'failure')),
    request_id text,
    ip         inet,
    user_agent text,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX security_events_user_idx ON security_events (user_id, created_at DESC);
CREATE TRIGGER security_events_append_only BEFORE UPDATE OR DELETE ON security_events
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- ---------- privileges for the application role ----------
GRANT SELECT ON roles, permissions, role_permissions TO dhabok_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON
    users, user_identities, sessions, auth_tokens, system_email_outbox,
    tenants, workspaces, memberships, role_bindings, platform_role_bindings,
    teams, team_members, invitations
    TO dhabok_app;
GRANT SELECT ON email_templates TO dhabok_app;
-- Append-only: no UPDATE or DELETE grant at all (threat BILL-6 pattern).
GRANT SELECT, INSERT ON audit_events, security_events TO dhabok_app;

-- ---------- row-level security ----------
ALTER TABLE tenants ENABLE ROW LEVEL SECURITY;
ALTER TABLE tenants FORCE ROW LEVEL SECURITY;
-- Visible: the tenant in context, or any tenant the current user belongs to.
CREATE POLICY tenants_access ON tenants
    USING (id = app_tenant_id()
           OR id IN (SELECT tenant_id FROM memberships WHERE user_id = app_user_id()))
    WITH CHECK (id = app_tenant_id());

ALTER TABLE memberships ENABLE ROW LEVEL SECURITY;
ALTER TABLE memberships FORCE ROW LEVEL SECURITY;
-- The tenant in context, plus the user's own memberships (for the tenant switcher).
CREATE POLICY memberships_access ON memberships
    USING (tenant_id = app_tenant_id() OR user_id = app_user_id())
    WITH CHECK (tenant_id = app_tenant_id());

-- Invitations: the tenant in context, or the one invitation whose token is
-- being redeemed (the tenant isn't known until the token is looked up).
ALTER TABLE invitations ENABLE ROW LEVEL SECURITY;
ALTER TABLE invitations FORCE ROW LEVEL SECURITY;
CREATE POLICY invitations_access ON invitations
    USING (tenant_id = app_tenant_id()
           OR token_hash = decode(nullif(current_setting('app.invitation_token_hash', true), ''), 'hex'))
    WITH CHECK (tenant_id = app_tenant_id());

-- Everything else: strictly the tenant in context.
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['workspaces', 'role_bindings', 'teams', 'team_members', 'audit_events'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format(
            'CREATE POLICY %I ON %I USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id())',
            t || '_tenant_isolation', t);
    END LOOP;
END
$$;

-- New tables get no privileges by default; each migration grants explicitly.
