-- Roadmap step 4, part B: agent setup.
--
-- 1. `agent_templates`: starting points staff publish from the Admin Portal
--    to every organization (name and description in each language,
--    instructions, an optional model).
-- 2. `agents`: an agent in one workspace (name, description, and the number
--    of its current version).
-- 3. `agent_versions`: every saved setup of an agent, append-only: its
--    instructions and model. Restoring an old version adds a new version
--    with the old setup, so history is never rewritten.
-- 4. Permissions `agent.read` and `agent.manage` for the tenant roles.
-- 5. The `agents` module ships with this version. Organizations still need
--    it through a bundle or on its own.
--
-- Additive only.

-- 1. Templates (platform-wide; not tenant data).
CREATE TABLE agent_templates (
    id            uuid PRIMARY KEY,
    name          jsonb NOT NULL CHECK (jsonb_typeof(name) = 'object'),
    description   jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(description) = 'object'),
    instructions  text NOT NULL CHECK (char_length(instructions) BETWEEN 1 AND 20000),
    -- NULL: the platform's default model.
    model_id      uuid REFERENCES ai_models (id),
    published     boolean NOT NULL DEFAULT false,
    sort_order    integer NOT NULL DEFAULT 0,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    updated_by    uuid REFERENCES users (id) ON DELETE SET NULL
);

-- 2. Agents.
CREATE TABLE agents (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL,
    workspace_id    uuid NOT NULL,
    name            text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    description     text NOT NULL DEFAULT '' CHECK (char_length(description) <= 500),
    current_version integer NOT NULL DEFAULT 1 CHECK (current_version >= 1),
    created_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, workspace_id, name),
    UNIQUE (tenant_id, id)
);
CREATE INDEX agents_workspace_idx ON agents (tenant_id, workspace_id, name);

-- 3. Versions.
CREATE TABLE agent_versions (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL,
    agent_id      uuid NOT NULL,
    version       integer NOT NULL CHECK (version >= 1),
    instructions  text NOT NULL CHECK (char_length(instructions) BETWEEN 1 AND 20000),
    -- NULL: the platform's default model at the time of use.
    model_id      uuid REFERENCES ai_models (id),
    template_id   uuid REFERENCES agent_templates (id),
    -- Set when this version restores an older one.
    restored_from integer,
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, agent_id) REFERENCES agents (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (agent_id, version)
);
-- Versions never change. (Deleting a workspace still removes its agents.)
CREATE TRIGGER agent_versions_append_only BEFORE UPDATE ON agent_versions
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- Row-level security: strictly the tenant in context.
ALTER TABLE agents ENABLE ROW LEVEL SECURITY;
ALTER TABLE agents FORCE ROW LEVEL SECURITY;
CREATE POLICY agents_tenant_isolation ON agents
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE agent_versions ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_versions FORCE ROW LEVEL SECURITY;
CREATE POLICY agent_versions_tenant_isolation ON agent_versions
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());

-- The customer side manages its agents (no deleting) and reads published
-- templates and which providers are switched on (never their keys).
GRANT SELECT, INSERT, UPDATE ON agents TO dhabok_app;
GRANT SELECT, INSERT ON agent_versions TO dhabok_app;
GRANT SELECT ON agent_templates TO dhabok_app;
GRANT SELECT (id, enabled) ON ai_providers TO dhabok_app;

-- The admin side manages templates, and counts the agents made from each.
GRANT SELECT, INSERT, UPDATE ON agent_templates TO dhabok_admin;
GRANT SELECT (agent_id, template_id) ON agent_versions TO dhabok_admin;
CREATE POLICY agent_versions_platform_read ON agent_versions FOR SELECT TO dhabok_admin USING (true);

-- 4. Permissions.
INSERT INTO permissions (key) VALUES ('agent.read'), ('agent.manage');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('tenant_owner', 'agent.read'), ('tenant_owner', 'agent.manage'),
    ('workspace_admin', 'agent.read'), ('workspace_admin', 'agent.manage'),
    ('developer', 'agent.read'), ('developer', 'agent.manage'),
    ('builder', 'agent.read'), ('builder', 'agent.manage'),
    ('team_manager', 'agent.read'),
    ('member', 'agent.read'),
    ('auditor', 'agent.read'),
    ('operator', 'agent.read'),
    ('reviewer', 'agent.read');

-- 5. Agents ship.
UPDATE modules SET shipped = true WHERE key = 'agents';
