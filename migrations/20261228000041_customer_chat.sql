-- Customer chat: a business puts a chat box on its own website; visitors
-- talk to one of its team members (agents) without signing in, answered
-- from the business's documents. People see every conversation in an inbox,
-- can take one over and mark it solved.
--
-- Additive only; one constraint on ai_usage is widened.

-- 1. A chat box: which member answers, where it may be shown, and how many
--    credits visitors may use per day (UTC).
CREATE TABLE chat_widgets (
    id                uuid PRIMARY KEY,
    tenant_id         uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    workspace_id      uuid NOT NULL,
    agent_id          uuid NOT NULL REFERENCES agents (id) ON DELETE CASCADE,
    -- Public, in the embed code; not a secret.
    public_key        text NOT NULL UNIQUE CHECK (public_key ~ '^[A-Za-z0-9_-]{20,64}$'),
    name              text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    greeting          text NOT NULL DEFAULT '' CHECK (char_length(greeting) <= 500),
    -- Sites that may show it, like https://shop.example.com.
    allowed_origins   text[] NOT NULL DEFAULT '{}' CHECK (cardinality(allowed_origins) <= 10),
    daily_credit_cap  numeric(20, 4) NOT NULL DEFAULT 50
                      CHECK (daily_credit_cap > 0 AND daily_credit_cap <= 1000000),
    enabled           boolean NOT NULL DEFAULT true,
    created_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX chat_widgets_workspace ON chat_widgets (tenant_id, workspace_id);

-- 2. A visitor's conversation. The visitor holds a random token; only its
--    hash is kept. While a person has taken it over, the member doesn't answer.
CREATE TABLE visitor_conversations (
    id               uuid PRIMARY KEY,
    tenant_id        uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    workspace_id     uuid NOT NULL,
    widget_id        uuid NOT NULL REFERENCES chat_widgets (id) ON DELETE CASCADE,
    token_hash       bytea NOT NULL CHECK (octet_length(token_hash) = 32),
    status           text NOT NULL DEFAULT 'open'
                     CHECK (status IN ('open', 'needs_person', 'solved')),
    taken_over_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    visitor_name     text CHECK (char_length(visitor_name) <= 80),
    visitor_contact  text CHECK (char_length(visitor_contact) <= 200),
    page_url         text CHECK (char_length(page_url) <= 500),
    last_message_at  timestamptz NOT NULL DEFAULT now(),
    created_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX visitor_conversations_inbox
    ON visitor_conversations (tenant_id, workspace_id, last_message_at DESC);

CREATE TABLE visitor_messages (
    id               uuid PRIMARY KEY,
    tenant_id        uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    conversation_id  uuid NOT NULL REFERENCES visitor_conversations (id) ON DELETE CASCADE,
    -- `agent` (the member), `person` (someone of the business), `visitor`.
    author           text NOT NULL CHECK (author IN ('visitor', 'agent', 'person')),
    author_user      uuid REFERENCES users (id) ON DELETE SET NULL,
    body             text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 4000),
    error_code       text CHECK (char_length(error_code) <= 64),
    created_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX visitor_messages_conversation ON visitor_messages (tenant_id, conversation_id, created_at);

CREATE FUNCTION visitor_messages_append_only() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    RAISE EXCEPTION 'visitor messages cannot be changed' USING ERRCODE = 'check_violation';
END $$;
CREATE TRIGGER visitor_messages_append_only BEFORE UPDATE ON visitor_messages
    FOR EACH ROW EXECUTE FUNCTION visitor_messages_append_only();

ALTER TABLE chat_widgets ENABLE ROW LEVEL SECURITY;
ALTER TABLE chat_widgets FORCE ROW LEVEL SECURITY;
CREATE POLICY chat_widgets_tenant_isolation ON chat_widgets
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE visitor_conversations ENABLE ROW LEVEL SECURITY;
ALTER TABLE visitor_conversations FORCE ROW LEVEL SECURITY;
CREATE POLICY visitor_conversations_tenant_isolation ON visitor_conversations
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE visitor_messages ENABLE ROW LEVEL SECURITY;
ALTER TABLE visitor_messages FORCE ROW LEVEL SECURITY;
CREATE POLICY visitor_messages_tenant_isolation ON visitor_messages
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());

GRANT SELECT, INSERT, UPDATE, DELETE ON chat_widgets TO dhabok_app;
GRANT SELECT, INSERT, UPDATE (status, taken_over_by, visitor_name, visitor_contact, last_message_at)
    ON visitor_conversations TO dhabok_app;
GRANT SELECT, INSERT ON visitor_messages TO dhabok_app;

-- 3. Visitors aren't signed in: the API finds the organization of a chat
--    box from its public key, then works inside that organization only.
CREATE FUNCTION chat_widget_tenant(p_key text) RETURNS uuid
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT w.tenant_id FROM chat_widgets w
      JOIN tenants t ON t.id = w.tenant_id AND t.status = 'active'
     WHERE w.public_key = p_key AND w.enabled
$$;
REVOKE ALL ON FUNCTION chat_widget_tenant(text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION chat_widget_tenant(text) TO dhabok_app;

-- 4. Visitor answers are charged to the organization like other agent work.
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_purpose_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_purpose_check
    CHECK (purpose IN ('test', 'agent', 'knowledge', 'workflow', 'planner', 'task', 'widget'));
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_tenant_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_tenant_check
    CHECK ((purpose IN ('agent', 'knowledge', 'workflow', 'planner', 'task', 'widget'))
           = (tenant_id IS NOT NULL));
