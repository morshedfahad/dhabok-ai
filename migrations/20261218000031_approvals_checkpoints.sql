-- Workforce Phase 6b: approvals and checkpoints.
--
-- Staff mark a tool `requires_approval`. When an agent working on a goal's
-- task asks to call it, the task stops before the call: the conversation so
-- far is saved as a checkpoint, an approval is requested and the task
-- `waiting`. A person approves or declines; the task is queued again and
-- resumes from the checkpoint, so earlier tool calls aren't made twice. An
-- approval nobody decides expires after 7 days and the task fails.
--
-- Additive only.

-- 1. Tools that need a person's approval in goal tasks.
ALTER TABLE tools ADD COLUMN requires_approval boolean NOT NULL DEFAULT false;
GRANT SELECT (requires_approval) ON tools TO dhabok_app;

-- 2. Checkpoints (append-only): where a task's conversation stood.
CREATE TABLE task_checkpoints (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL,
    objective_id uuid NOT NULL,
    task_id      uuid NOT NULL,
    session_id   uuid,
    seq          integer NOT NULL CHECK (seq >= 1),
    kind         text NOT NULL CHECK (kind IN ('waiting')),
    -- The model's messages so far (tool results included, no secrets).
    messages     jsonb NOT NULL CHECK (jsonb_typeof(messages) = 'array'),
    created_at   timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, task_id) REFERENCES tasks (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (task_id, seq)
);
CREATE TRIGGER task_checkpoints_append_only BEFORE UPDATE ON task_checkpoints
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- 3. Approvals.
CREATE TABLE approvals (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL,
    objective_id uuid NOT NULL,
    task_id      uuid NOT NULL,
    kind         text NOT NULL DEFAULT 'tool_call' CHECK (kind IN ('tool_call')),
    tool_id      uuid REFERENCES tools (id) ON DELETE SET NULL,
    tool_key     text NOT NULL CHECK (char_length(tool_key) BETWEEN 1 AND 64),
    tool_name    jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(tool_name) = 'object'),
    -- Exactly what the agent asked to send.
    arguments    jsonb NOT NULL DEFAULT '{}',
    status       text NOT NULL DEFAULT 'pending'
                 CHECK (status IN ('pending', 'approved', 'rejected', 'expired', 'cancelled')),
    requested_at timestamptz NOT NULL DEFAULT now(),
    expires_at   timestamptz NOT NULL DEFAULT now() + interval '7 days',
    decided_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    decided_at   timestamptz,
    FOREIGN KEY (tenant_id, task_id) REFERENCES tasks (tenant_id, id) ON DELETE CASCADE,
    CHECK ((status = 'pending') = (decided_at IS NULL))
);
CREATE INDEX approvals_objective ON approvals (tenant_id, objective_id, requested_at);
CREATE UNIQUE INDEX approvals_one_pending ON approvals (task_id) WHERE status = 'pending';
CREATE INDEX approvals_due ON approvals (expires_at) WHERE status = 'pending';

ALTER TABLE task_checkpoints ENABLE ROW LEVEL SECURITY;
ALTER TABLE task_checkpoints FORCE ROW LEVEL SECURITY;
CREATE POLICY task_checkpoints_tenant_isolation ON task_checkpoints
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE approvals ENABLE ROW LEVEL SECURITY;
ALTER TABLE approvals FORCE ROW LEVEL SECURITY;
CREATE POLICY approvals_tenant_isolation ON approvals
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON task_checkpoints TO dhabok_app;
GRANT SELECT, INSERT, UPDATE ON approvals TO dhabok_app;

-- 4. A session can end paused, waiting for approval. Pausing isn't a failed
-- try, so the session that goes on afterwards has the same try number.
ALTER TABLE agent_sessions DROP CONSTRAINT agent_sessions_task_id_attempt_key;
ALTER TABLE agent_sessions DROP CONSTRAINT agent_sessions_state_check;
ALTER TABLE agent_sessions ADD CONSTRAINT agent_sessions_state_check
    CHECK (state IN ('running', 'paused', 'completed', 'failed', 'cancelled', 'terminated'));
ALTER TABLE agent_sessions DROP CONSTRAINT agent_sessions_end_reason_check;
ALTER TABLE agent_sessions ADD CONSTRAINT agent_sessions_end_reason_check
    CHECK (end_reason IN ('done', 'retry', 'failed', 'cancelled', 'timeout', 'budget', 'dropped',
                          'approval'));

-- 5. A waiting task can fail (its approval expired).
CREATE OR REPLACE FUNCTION tasks_state_guard() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    IF NEW.state IS NOT DISTINCT FROM OLD.state THEN
        RETURN NEW;
    END IF;
    IF NOT (OLD.state, NEW.state) IN (
        ('registered', 'queued'), ('registered', 'cancelled'),
        ('queued', 'starting'), ('queued', 'suspended'), ('queued', 'cancelled'),
        ('starting', 'running'), ('starting', 'queued'), ('starting', 'suspended'),
        ('starting', 'failed'), ('starting', 'cancelled'), ('starting', 'terminated'),
        ('running', 'waiting'), ('running', 'suspended'), ('running', 'completed'),
        ('running', 'queued'), ('running', 'failed'), ('running', 'cancelled'),
        ('running', 'terminated'),
        ('waiting', 'queued'), ('waiting', 'failed'), ('waiting', 'cancelled'),
        ('waiting', 'terminated'),
        ('suspended', 'queued'), ('suspended', 'cancelled')
    ) THEN
        RAISE EXCEPTION 'task % cannot go from % to %', OLD.id, OLD.state, NEW.state
            USING ERRCODE = 'check_violation';
    END IF;
    INSERT INTO task_events (tenant_id, objective_id, task_id, from_state, to_state, attempt, error_code)
    VALUES (NEW.tenant_id, NEW.objective_id, NEW.id, OLD.state, NEW.state, NEW.attempts, NEW.error_code);
    RETURN NEW;
END $$;

-- 6. Approvals nobody decided in time expire; their tasks fail and their
-- objectives move on. Returns how many expired.
CREATE FUNCTION expire_approvals() RETURNS integer
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    r   record;
    v_n integer := 0;
BEGIN
    FOR r IN SELECT id, tenant_id, objective_id, task_id FROM approvals
              WHERE status = 'pending' AND expires_at < now()
              FOR UPDATE SKIP LOCKED
    LOOP
        UPDATE approvals SET status = 'expired', decided_at = now() WHERE id = r.id;
        UPDATE tasks SET state = 'failed', error_code = 'approval_expired', finished_at = now(),
               updated_at = now(), lease_until = NULL, lease_token = NULL
         WHERE id = r.task_id AND state = 'waiting';
        PERFORM settle_objective(r.tenant_id, r.objective_id);
        v_n := v_n + 1;
    END LOOP;
    RETURN v_n;
END $$;
REVOKE ALL ON FUNCTION expire_approvals() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION expire_approvals() TO dhabok_app;
