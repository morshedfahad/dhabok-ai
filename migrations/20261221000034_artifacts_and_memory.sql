-- Workforce Phase 8: artifacts and agent memory.
--
-- 1. `artifacts`: what the workforce produces and people keep: each task's
--    result becomes one (with provenance: objective, task, agent), and
--    members may upload files or change a text artifact. Archived, not
--    deleted.
-- 2. `artifact_versions` (append-only): every change is a new version. Text
--    is kept in the database (`body`); uploaded files in private object
--    storage (`storage_key`), counted against the organization's existing
--    knowledge storage allowance.
-- 3. `agent_memories`: short notes an agent keeps from its finished tasks,
--    recalled (by matching words) when it starts related work. Private to
--    the organization; people with `memory.manage` can read and remove them.
-- 4. Permissions `artifact.read`, `artifact.manage`, `memory.manage`.
--
-- Additive only.

-- 1. Artifacts.
CREATE TABLE artifacts (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL,
    workspace_id    uuid NOT NULL,
    name            text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 200),
    -- Free text: document, image, code, …
    category        text NOT NULL DEFAULT 'document' CHECK (char_length(category) BETWEEN 1 AND 40),
    media_type      text NOT NULL CHECK (char_length(media_type) BETWEEN 1 AND 100),
    objective_id    uuid REFERENCES objectives (id) ON DELETE SET NULL,
    task_id         uuid REFERENCES tasks (id) ON DELETE SET NULL,
    agent_id        uuid REFERENCES agents (id) ON DELETE SET NULL,
    current_version integer NOT NULL DEFAULT 1 CHECK (current_version >= 1),
    status          text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'archived')),
    created_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, id)
);
CREATE INDEX artifacts_workspace ON artifacts (tenant_id, workspace_id, updated_at DESC);
CREATE INDEX artifacts_objective ON artifacts (tenant_id, objective_id) WHERE objective_id IS NOT NULL;
CREATE UNIQUE INDEX artifacts_one_per_task ON artifacts (task_id) WHERE task_id IS NOT NULL;

-- 2. Versions.
CREATE TABLE artifact_versions (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL,
    artifact_id     uuid NOT NULL,
    version         integer NOT NULL CHECK (version >= 1),
    body            text CHECK (char_length(body) <= 200000),
    storage_key     text CHECK (char_length(storage_key) <= 300),
    size_bytes      bigint NOT NULL CHECK (size_bytes >= 0),
    sha256          text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    file_name       text CHECK (char_length(file_name) <= 200),
    created_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    -- Set when an agent's task produced it.
    created_by_task uuid,
    note            text NOT NULL DEFAULT '' CHECK (char_length(note) <= 500),
    created_at      timestamptz NOT NULL DEFAULT now(),
    CHECK ((body IS NULL) <> (storage_key IS NULL)),
    UNIQUE (artifact_id, version),
    FOREIGN KEY (tenant_id, artifact_id) REFERENCES artifacts (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX artifact_versions_stored ON artifact_versions (tenant_id) WHERE storage_key IS NOT NULL;
CREATE TRIGGER artifact_versions_append_only BEFORE UPDATE ON artifact_versions
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- 3. Agent memory.
CREATE TABLE agent_memories (
    id             uuid PRIMARY KEY,
    tenant_id      uuid NOT NULL,
    agent_id       uuid NOT NULL,
    content        text NOT NULL CHECK (char_length(content) BETWEEN 1 AND 4000),
    source_task_id uuid,
    importance     smallint NOT NULL DEFAULT 3 CHECK (importance BETWEEN 1 AND 5),
    words          tsvector GENERATED ALWAYS AS (to_tsvector('simple', content)) STORED,
    created_at     timestamptz NOT NULL DEFAULT now(),
    expires_at     timestamptz,
    FOREIGN KEY (tenant_id, agent_id) REFERENCES agents (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX agent_memories_agent ON agent_memories (tenant_id, agent_id, created_at DESC);
CREATE INDEX agent_memories_words ON agent_memories USING gin (words);

ALTER TABLE artifacts ENABLE ROW LEVEL SECURITY;
ALTER TABLE artifacts FORCE ROW LEVEL SECURITY;
CREATE POLICY artifacts_tenant_isolation ON artifacts
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE artifact_versions ENABLE ROW LEVEL SECURITY;
ALTER TABLE artifact_versions FORCE ROW LEVEL SECURITY;
CREATE POLICY artifact_versions_tenant_isolation ON artifact_versions
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE agent_memories ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_memories FORCE ROW LEVEL SECURITY;
CREATE POLICY agent_memories_tenant_isolation ON agent_memories
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON artifacts TO dhabok_app;
GRANT SELECT, INSERT ON artifact_versions TO dhabok_app;
GRANT SELECT, INSERT, DELETE ON agent_memories TO dhabok_app;

-- Staff see how much memory organizations keep: numbers only.
CREATE FUNCTION memory_usage()
    RETURNS TABLE (tenant_id uuid, tenant_name text, memories bigint, agents bigint, chars bigint)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT m.tenant_id, t.name, count(*), count(DISTINCT m.agent_id), sum(char_length(m.content))
      FROM agent_memories m JOIN tenants t ON t.id = m.tenant_id
     GROUP BY m.tenant_id, t.name
     ORDER BY count(*) DESC
     LIMIT 200
$$;
REVOKE ALL ON FUNCTION memory_usage() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION memory_usage() TO dhabok_admin;

-- 4. Permissions.
INSERT INTO permissions (key) VALUES ('artifact.read'), ('artifact.manage'), ('memory.manage');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('tenant_owner', 'artifact.read'), ('tenant_owner', 'artifact.manage'), ('tenant_owner', 'memory.manage'),
    ('workspace_admin', 'artifact.read'), ('workspace_admin', 'artifact.manage'), ('workspace_admin', 'memory.manage'),
    ('developer', 'artifact.read'), ('developer', 'artifact.manage'), ('developer', 'memory.manage'),
    ('builder', 'artifact.read'), ('builder', 'artifact.manage'), ('builder', 'memory.manage'),
    ('team_manager', 'artifact.read'), ('team_manager', 'artifact.manage'),
    ('member', 'artifact.read'), ('member', 'artifact.manage'),
    ('operator', 'artifact.read'),
    ('auditor', 'artifact.read'),
    ('reviewer', 'artifact.read');
