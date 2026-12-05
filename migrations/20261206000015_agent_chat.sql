-- Roadmap step 4, part C: chatting with agents.
--
-- 1. `agent_conversations`: one person's chat with one agent. Private to
--    that person: others in the organization don't see it.
-- 2. `agent_messages`: the messages, append-only. A reply records the agent
--    version and model that wrote it, its tokens, and whether it failed.
-- 3. Permission `agent.chat` for the roles that use agents (not auditors or
--    reviewers, who only look).
--
-- Additive only.

CREATE TABLE agent_conversations (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL,
    workspace_id  uuid NOT NULL,
    agent_id      uuid NOT NULL,
    user_id       uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    title         text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 100),
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, agent_id) REFERENCES agents (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, id)
);
CREATE INDEX agent_conversations_mine ON agent_conversations (tenant_id, agent_id, user_id, updated_at DESC);

CREATE TABLE agent_messages (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL,
    conversation_id uuid NOT NULL,
    role            text NOT NULL CHECK (role IN ('user', 'assistant')),
    content         text NOT NULL CHECK (char_length(content) <= 200000),
    -- Replies only: which setup and model answered, and the tokens used.
    agent_version   integer,
    model_id        uuid REFERENCES ai_models (id),
    input_tokens    integer CHECK (input_tokens >= 0),
    output_tokens   integer CHECK (output_tokens >= 0),
    -- Replies only: NULL when it worked, otherwise a short error code.
    error_code      text CHECK (char_length(error_code) <= 64),
    created_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, conversation_id) REFERENCES agent_conversations (tenant_id, id) ON DELETE CASCADE,
    CHECK (role = 'assistant' OR (agent_version IS NULL AND model_id IS NULL AND error_code IS NULL))
);
CREATE INDEX agent_messages_conversation ON agent_messages (conversation_id, created_at);
CREATE TRIGGER agent_messages_append_only BEFORE UPDATE ON agent_messages
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- The organization in context, and only the person's own conversations.
ALTER TABLE agent_conversations ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_conversations FORCE ROW LEVEL SECURITY;
CREATE POLICY agent_conversations_owner ON agent_conversations
    USING (tenant_id = app_tenant_id() AND user_id = app_user_id())
    WITH CHECK (tenant_id = app_tenant_id() AND user_id = app_user_id());
ALTER TABLE agent_messages ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_messages FORCE ROW LEVEL SECURITY;
CREATE POLICY agent_messages_owner ON agent_messages
    USING (tenant_id = app_tenant_id()
           AND conversation_id IN (SELECT id FROM agent_conversations))
    WITH CHECK (tenant_id = app_tenant_id()
                AND conversation_id IN (SELECT id FROM agent_conversations));

GRANT SELECT, INSERT, UPDATE (title, updated_at) ON agent_conversations TO dhabok_app;
GRANT SELECT, INSERT ON agent_messages TO dhabok_app;

INSERT INTO permissions (key) VALUES ('agent.chat');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('tenant_owner', 'agent.chat'),
    ('workspace_admin', 'agent.chat'),
    ('team_manager', 'agent.chat'),
    ('member', 'agent.chat'),
    ('developer', 'agent.chat'),
    ('builder', 'agent.chat'),
    ('operator', 'agent.chat');
