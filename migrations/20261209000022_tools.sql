-- Roadmap step 8, part A: web tools for agents.
--
-- 1. `tools`: web requests staff set up in the Admin Portal: a name the
--    model calls it by, what it does, its parameters, and the address it
--    sends them to (GET as the query, POST as a JSON body). A secret header
--    (an API key) can be added; it is sealed with the master key and never
--    shown again.
-- 2. Setting `tools`: the only domains tools may reach (a second check on
--    top of each tool's own address), how many calls one answer may make,
--    the longest wait and the largest answer read.
-- 3. Agents choose their tools (`agent_versions.tool_ids`, versioned like
--    the rest of the setup). The organization needs the `tools` module.
-- 4. `tool_calls`: every call, per organization (what was sent, how it
--    went); replies and workflow steps keep a short list of what they used.
--
-- Additive only.

INSERT INTO platform_settings (key, value)
VALUES ('tools', '{"allowed_domains": [], "max_calls_per_answer": 5, "timeout_seconds": 10, "max_response_kb": 64}')
ON CONFLICT (key) DO NOTHING;

-- 1. Tools (platform-wide; not tenant data).
CREATE TABLE tools (
    id                  uuid PRIMARY KEY,
    -- What the model calls it by: lower case, digits and _.
    key                 text NOT NULL UNIQUE CHECK (key ~ '^[a-z][a-z0-9_]{0,47}$'),
    name                jsonb NOT NULL CHECK (jsonb_typeof(name) = 'object'),
    -- Shown to customers.
    summary             jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(summary) = 'object'),
    -- Told to the model: what it does and when to use it.
    description         text NOT NULL CHECK (char_length(description) BETWEEN 1 AND 1000),
    method              text NOT NULL CHECK (method IN ('GET', 'POST')),
    -- https://host/path, with {param} for parameters that go in the path.
    url_template        text NOT NULL CHECK (char_length(url_template) BETWEEN 8 AND 2000),
    -- [{"name": "city", "type": "string", "description": "…", "required": true}, …]
    parameters          jsonb NOT NULL DEFAULT '[]'::jsonb CHECK (jsonb_typeof(parameters) = 'array'),
    secret_header       text CHECK (secret_header ~ '^[A-Za-z0-9-]{1,64}$'),
    secret_sealed       bytea,
    enabled             boolean NOT NULL DEFAULT false,
    sort_order          integer NOT NULL DEFAULT 0,
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now(),
    updated_by          uuid REFERENCES users (id) ON DELETE SET NULL,
    CHECK ((secret_header IS NULL) = (secret_sealed IS NULL))
);
-- Customers see what tools exist (never the secret).
GRANT SELECT (id, key, name, summary, description, method, url_template, parameters, enabled, sort_order)
    ON tools TO dhabok_app;
GRANT SELECT, INSERT, UPDATE ON tools TO dhabok_admin;

-- 3. Agents' tools.
ALTER TABLE agent_versions ADD COLUMN tool_ids uuid[] NOT NULL DEFAULT '{}';

-- 4. Calls.
CREATE TABLE tool_calls (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL,
    workspace_id  uuid NOT NULL,
    tool_id       uuid REFERENCES tools (id) ON DELETE SET NULL,
    tool_key      text NOT NULL,
    agent_id      uuid,
    -- Where it happened: a chat reply or a workflow run.
    source        text NOT NULL CHECK (source IN ('chat', 'workflow')),
    source_id     uuid,
    arguments     jsonb NOT NULL DEFAULT '{}'::jsonb,
    status        text NOT NULL CHECK (status IN ('ok', 'error')),
    error_code    text CHECK (char_length(error_code) <= 64),
    http_status   integer,
    latency_ms    integer NOT NULL DEFAULT 0 CHECK (latency_ms >= 0),
    response_bytes integer NOT NULL DEFAULT 0 CHECK (response_bytes >= 0),
    user_id       uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    CHECK ((status = 'error') = (error_code IS NOT NULL))
);
CREATE INDEX tool_calls_tenant ON tool_calls (tenant_id, created_at DESC);
ALTER TABLE tool_calls ENABLE ROW LEVEL SECURITY;
ALTER TABLE tool_calls FORCE ROW LEVEL SECURITY;
CREATE POLICY tool_calls_tenant_isolation ON tool_calls
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON tool_calls TO dhabok_app;

-- What a reply or a step used: [{"key": "weather", "name": {...}, "status": "ok"}, …]
ALTER TABLE agent_messages ADD COLUMN tools_used jsonb
    CHECK (tools_used IS NULL OR jsonb_typeof(tools_used) = 'array');
ALTER TABLE workflow_run_steps ADD COLUMN tools_used jsonb
    CHECK (tools_used IS NULL OR jsonb_typeof(tools_used) = 'array');

UPDATE modules SET shipped = true WHERE key = 'tools';
