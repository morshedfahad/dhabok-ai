-- Roadmap step 6, part A: knowledge.
--
-- People upload documents to a workspace; agents that are set to use them
-- answer from the passages that match the question, and name their sources.
-- 1. Setting `knowledge` (Admin Portal): the file kinds allowed, the largest
--    file, and how much an organization may store.
-- 2. `knowledge_documents`: an uploaded file. The original is kept in object
--    storage; its text is read once, at upload.
-- 3. `knowledge_passages`: the document's text in passages, with a full-text
--    index (the `simple` configuration, so Bangla and English both work).
--    Meaning-based search (embeddings, pgvector) is part B.
-- 4. Agents: a version can be set to answer from the workspace's documents.
--    Replies record the passages they were given.
-- 5. Permissions `knowledge.read` / `knowledge.manage`; the module ships.
--
-- Additive only.

INSERT INTO platform_settings (key, value)
VALUES ('knowledge', '{"file_types": ["txt", "md", "csv", "pdf", "docx"], "max_file_mb": 10, "storage_mb_per_org": 200}')
ON CONFLICT (key) DO NOTHING;

CREATE TABLE knowledge_documents (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL,
    workspace_id uuid NOT NULL,
    name         text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 200),
    file_type    text NOT NULL CHECK (file_type IN ('txt', 'md', 'csv', 'pdf', 'docx')),
    size_bytes   bigint NOT NULL CHECK (size_bytes > 0),
    -- Server-made key; never contains the file's name.
    object_key   text NOT NULL,
    char_count   integer NOT NULL CHECK (char_count > 0),
    passage_count integer NOT NULL CHECK (passage_count > 0),
    uploaded_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, id)
);
CREATE INDEX knowledge_documents_workspace ON knowledge_documents (tenant_id, workspace_id, created_at DESC);

CREATE TABLE knowledge_passages (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL,
    workspace_id uuid NOT NULL,
    document_id  uuid NOT NULL,
    position     integer NOT NULL CHECK (position >= 0),
    content      text NOT NULL CHECK (char_length(content) BETWEEN 1 AND 4000),
    search       tsvector GENERATED ALWAYS AS (to_tsvector('simple', content)) STORED,
    FOREIGN KEY (tenant_id, document_id) REFERENCES knowledge_documents (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (document_id, position)
);
CREATE INDEX knowledge_passages_search ON knowledge_passages USING gin (search);
CREATE INDEX knowledge_passages_workspace ON knowledge_passages (tenant_id, workspace_id);

ALTER TABLE knowledge_documents ENABLE ROW LEVEL SECURITY;
ALTER TABLE knowledge_documents FORCE ROW LEVEL SECURITY;
CREATE POLICY knowledge_documents_tenant_isolation ON knowledge_documents
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE knowledge_passages ENABLE ROW LEVEL SECURITY;
ALTER TABLE knowledge_passages FORCE ROW LEVEL SECURITY;
CREATE POLICY knowledge_passages_tenant_isolation ON knowledge_passages
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());

-- Documents are added and removed, never changed.
GRANT SELECT, INSERT, DELETE ON knowledge_documents TO dhabok_app;
GRANT SELECT, INSERT, DELETE ON knowledge_passages TO dhabok_app;

-- 4. Agents.
ALTER TABLE agent_versions ADD COLUMN use_knowledge boolean NOT NULL DEFAULT false;
-- The passages a reply was given: [{"n", "document_id", "document_name", "excerpt"}].
ALTER TABLE agent_messages ADD COLUMN sources jsonb
    CHECK (sources IS NULL OR jsonb_typeof(sources) = 'array');

-- 5. Permissions and the module.
INSERT INTO permissions (key) VALUES ('knowledge.read'), ('knowledge.manage');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('tenant_owner', 'knowledge.read'), ('tenant_owner', 'knowledge.manage'),
    ('workspace_admin', 'knowledge.read'), ('workspace_admin', 'knowledge.manage'),
    ('developer', 'knowledge.read'), ('developer', 'knowledge.manage'),
    ('builder', 'knowledge.read'), ('builder', 'knowledge.manage'),
    ('team_manager', 'knowledge.read'),
    ('member', 'knowledge.read'),
    ('auditor', 'knowledge.read'),
    ('operator', 'knowledge.read'),
    ('reviewer', 'knowledge.read');

UPDATE modules SET shipped = true WHERE key = 'knowledge';
