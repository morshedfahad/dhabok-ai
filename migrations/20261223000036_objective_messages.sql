-- Workforce Phase 9 (part B): the conversation with the Master AI CEO.
--
-- A person can answer a plan with the changes they want; the CEO plans again
-- with those words and replies with its new understanding. Every message is
-- kept (append-only) and shown on the goal. The goal itself is the first
-- message and stays in `objectives.goal`.
--
-- Additive only.

CREATE TABLE objective_messages (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL,
    objective_id uuid NOT NULL,
    -- 'person': changes asked for; 'ceo': the planner's understanding.
    author       text NOT NULL CHECK (author IN ('person', 'ceo')),
    body         text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 4000),
    user_id      uuid REFERENCES users (id) ON DELETE SET NULL,
    -- For 'ceo': the plan version it describes.
    plan_version integer,
    created_at   timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, objective_id) REFERENCES objectives (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX objective_messages_objective ON objective_messages (tenant_id, objective_id, created_at);
CREATE TRIGGER objective_messages_append_only BEFORE UPDATE ON objective_messages
    FOR EACH ROW EXECUTE FUNCTION reject_change();

ALTER TABLE objective_messages ENABLE ROW LEVEL SECURITY;
ALTER TABLE objective_messages FORCE ROW LEVEL SECURITY;
CREATE POLICY objective_messages_tenant_isolation ON objective_messages
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON objective_messages TO dhabok_app;
