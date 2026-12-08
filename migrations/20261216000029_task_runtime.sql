-- Workforce Phase 5: tasks run. Agent sessions (one per try of a task),
-- a log of every task state change, guarded transitions, claiming with a
-- per-organization limit, lease expiry, and moving an objective on as its
-- tasks finish.
--
-- A confirmed objective is `running`: tasks whose dependencies are done are
-- `queued`; a worker claims one (`starting`), opens a session (`running`)
-- and ends it `completed`, back to `queued` for a later try, or `failed`.
-- When every task is finished the objective is `completed` or `failed`.
--
-- Additive only.

-- 1. Every state change of a task (append-only).
CREATE TABLE task_events (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    tenant_id    uuid NOT NULL,
    objective_id uuid NOT NULL,
    task_id      uuid NOT NULL,
    from_state   text NOT NULL,
    to_state     text NOT NULL,
    attempt      integer NOT NULL DEFAULT 0,
    error_code   text CHECK (char_length(error_code) <= 64),
    created_at   timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, task_id) REFERENCES tasks (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX task_events_task ON task_events (task_id, id);
CREATE TRIGGER task_events_append_only BEFORE UPDATE ON task_events
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- 2. Only these state changes are allowed; each one is logged.
CREATE FUNCTION tasks_state_guard() RETURNS trigger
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
        ('waiting', 'queued'), ('waiting', 'cancelled'), ('waiting', 'terminated'),
        ('suspended', 'queued'), ('suspended', 'cancelled')
    ) THEN
        RAISE EXCEPTION 'task % cannot go from % to %', OLD.id, OLD.state, NEW.state
            USING ERRCODE = 'check_violation';
    END IF;
    INSERT INTO task_events (tenant_id, objective_id, task_id, from_state, to_state, attempt, error_code)
    VALUES (NEW.tenant_id, NEW.objective_id, NEW.id, OLD.state, NEW.state, NEW.attempts, NEW.error_code);
    RETURN NEW;
END $$;
CREATE TRIGGER tasks_state_guard BEFORE UPDATE OF state ON tasks
    FOR EACH ROW EXECUTE FUNCTION tasks_state_guard();

-- 3. Agent sessions: the runtime of one try of a task. Ending a session
-- never touches the agent's definition.
CREATE TABLE agent_sessions (
    id               uuid PRIMARY KEY,
    tenant_id        uuid NOT NULL,
    objective_id     uuid NOT NULL,
    task_id          uuid NOT NULL,
    agent_id         uuid REFERENCES agents (id) ON DELETE SET NULL,
    agent_version    integer,
    attempt          integer NOT NULL CHECK (attempt >= 1),
    state            text NOT NULL DEFAULT 'running'
                     CHECK (state IN ('running', 'completed', 'failed', 'cancelled', 'terminated')),
    model_id         uuid,
    rounds           integer NOT NULL DEFAULT 0 CHECK (rounds >= 0),
    input_tokens     bigint NOT NULL DEFAULT 0 CHECK (input_tokens >= 0),
    output_tokens    bigint NOT NULL DEFAULT 0 CHECK (output_tokens >= 0),
    -- Credits charged for this session's model calls.
    cost             numeric(20,4) NOT NULL DEFAULT 0,
    -- done · retry (a passing error; tried again later) · failed · cancelled
    -- · timeout (the lease ran out) · budget · dropped (taken over meanwhile).
    end_reason       text CHECK (end_reason IN ('done', 'retry', 'failed', 'cancelled', 'timeout',
                                                'budget', 'dropped')),
    error_code       text CHECK (char_length(error_code) <= 64),
    started_at       timestamptz NOT NULL DEFAULT now(),
    last_activity_at timestamptz NOT NULL DEFAULT now(),
    ended_at         timestamptz,
    FOREIGN KEY (tenant_id, task_id) REFERENCES tasks (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (task_id, attempt),
    CHECK ((state = 'running') = (ended_at IS NULL)),
    CHECK ((state = 'running') = (end_reason IS NULL))
);
CREATE INDEX agent_sessions_task ON agent_sessions (tenant_id, task_id, attempt);
CREATE INDEX agent_sessions_open ON agent_sessions (last_activity_at) WHERE state = 'running';

-- 4. Row-level security.
ALTER TABLE task_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE task_events FORCE ROW LEVEL SECURITY;
CREATE POLICY task_events_tenant_isolation ON task_events
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE agent_sessions ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_sessions FORCE ROW LEVEL SECURITY;
CREATE POLICY agent_sessions_tenant_isolation ON agent_sessions
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON task_events TO dhabok_app;
GRANT SELECT, INSERT, UPDATE ON agent_sessions TO dhabok_app;

CREATE INDEX tasks_due ON tasks (next_attempt_at) WHERE state = 'queued';
CREATE INDEX tasks_busy ON tasks (tenant_id) WHERE state IN ('starting', 'running');

-- 5. Moves an objective on: tasks after a finished-badly task are cancelled,
-- tasks whose dependencies are all completed are queued, and when nothing is
-- open the objective is completed (all tasks completed) or failed. Every open
-- task paused for budget: the objective waits. Returns its status.
CREATE FUNCTION settle_objective(p_tenant uuid, p_objective uuid) RETURNS text
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
    v_status text;
    v_open   integer;
    v_bad    integer;
    v_paused integer;
    v_n      integer;
BEGIN
    SELECT status INTO v_status FROM objectives
     WHERE tenant_id = p_tenant AND id = p_objective FOR UPDATE;
    IF v_status IS NULL OR v_status NOT IN ('running', 'waiting') THEN
        RETURN v_status;
    END IF;
    LOOP
        UPDATE tasks t SET state = 'cancelled', finished_at = now(), updated_at = now()
         WHERE t.tenant_id = p_tenant AND t.objective_id = p_objective AND t.state = 'registered'
           AND EXISTS (SELECT 1 FROM task_dependencies d JOIN tasks b ON b.id = d.depends_on
                        WHERE d.task_id = t.id
                          AND b.state IN ('failed', 'cancelled', 'terminated'));
        GET DIAGNOSTICS v_n = ROW_COUNT;
        EXIT WHEN v_n = 0;
    END LOOP;
    UPDATE tasks t SET state = 'queued', next_attempt_at = now(), updated_at = now()
     WHERE t.tenant_id = p_tenant AND t.objective_id = p_objective AND t.state = 'registered'
       AND NOT EXISTS (SELECT 1 FROM task_dependencies d JOIN tasks b ON b.id = d.depends_on
                        WHERE d.task_id = t.id AND b.state <> 'completed');
    SELECT count(*) FILTER (WHERE state NOT IN ('completed', 'failed', 'cancelled', 'terminated')),
           count(*) FILTER (WHERE state IN ('failed', 'cancelled', 'terminated')),
           count(*) FILTER (WHERE state = 'suspended')
      INTO v_open, v_bad, v_paused
      FROM tasks WHERE tenant_id = p_tenant AND objective_id = p_objective;
    IF v_open = 0 THEN
        v_status := CASE WHEN v_bad = 0 THEN 'completed' ELSE 'failed' END;
        UPDATE objectives
           SET status = v_status, finished_at = now(), updated_at = now(),
               error_code = CASE WHEN v_bad = 0 THEN NULL ELSE 'tasks_failed' END
         WHERE tenant_id = p_tenant AND id = p_objective;
    ELSIF v_paused = v_open AND v_status = 'running' THEN
        v_status := 'waiting';
        UPDATE objectives SET status = 'waiting', updated_at = now()
         WHERE tenant_id = p_tenant AND id = p_objective;
    ELSIF v_paused < v_open AND v_status = 'waiting' THEN
        v_status := 'running';
        UPDATE objectives SET status = 'running', updated_at = now()
         WHERE tenant_id = p_tenant AND id = p_objective;
    END IF;
    RETURN v_status;
END $$;
REVOKE ALL ON FUNCTION settle_objective(uuid, uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION settle_objective(uuid, uuid) TO dhabok_app;

-- 6. The worker's next task, across organizations: queued, due, its
-- objective running, and its organization below `p_tenant_cap` tasks at once.
-- Claimed with a lease for `p_lease_seconds`; the try is counted.
CREATE FUNCTION claim_task(p_lease_seconds integer, p_tenant_cap integer)
    RETURNS TABLE (task_id uuid, tenant_id uuid, objective_id uuid, actor uuid, lease_token uuid,
                   attempt integer)
    LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    UPDATE tasks t
       SET state = 'starting',
           attempts = t.attempts + 1,
           lease_until = now() + make_interval(secs => least(greatest(p_lease_seconds, 30), 7200)),
           lease_token = gen_random_uuid(),
           started_at = coalesce(t.started_at, now()),
           updated_at = now()
      FROM objectives o
     WHERE t.id = (SELECT x.id FROM tasks x
                     JOIN objectives xo ON xo.tenant_id = x.tenant_id AND xo.id = x.objective_id
                    WHERE x.state = 'queued'
                      AND x.next_attempt_at <= now()
                      AND xo.status = 'running'
                      AND (SELECT count(*) FROM tasks b
                            WHERE b.tenant_id = x.tenant_id
                              AND b.state IN ('starting', 'running')) < greatest(p_tenant_cap, 1)
                    ORDER BY x.next_attempt_at, x.position
                    LIMIT 1
                    FOR UPDATE OF x SKIP LOCKED)
       AND o.tenant_id = t.tenant_id AND o.id = t.objective_id
    RETURNING t.id, t.tenant_id, t.objective_id, coalesce(o.confirmed_by, o.started_by),
              t.lease_token, t.attempts
$$;
REVOKE ALL ON FUNCTION claim_task(integer, integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION claim_task(integer, integer) TO dhabok_app;

-- 7. Tasks whose worker went away (the lease ran out): tried again later,
-- or stopped when no tries are left; their sessions end as `timeout`, and
-- their objectives move on. Sessions left open by a finished task end too.
-- Returns how many tasks were affected.
CREATE FUNCTION expire_tasks() RETURNS integer
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    r   record;
    v_n integer := 0;
BEGIN
    FOR r IN SELECT id, tenant_id, objective_id, attempts, max_attempts FROM tasks
              WHERE state IN ('starting', 'running') AND lease_until < now()
              FOR UPDATE SKIP LOCKED
    LOOP
        UPDATE agent_sessions SET state = 'terminated', end_reason = 'timeout', ended_at = now(),
               error_code = 'timeout'
         WHERE task_id = r.id AND state = 'running';
        IF r.attempts < r.max_attempts THEN
            UPDATE tasks SET state = 'queued', next_attempt_at = now() + interval '30 seconds',
                   lease_until = NULL, lease_token = NULL, updated_at = now()
             WHERE id = r.id;
        ELSE
            UPDATE tasks SET state = 'terminated', finished_at = now(),
                   lease_until = NULL, lease_token = NULL, updated_at = now()
             WHERE id = r.id;
            PERFORM settle_objective(r.tenant_id, r.objective_id);
        END IF;
        v_n := v_n + 1;
    END LOOP;
    UPDATE agent_sessions s SET state = 'terminated', end_reason = 'dropped', ended_at = now()
      FROM tasks t
     WHERE s.state = 'running' AND t.id = s.task_id
       AND t.state NOT IN ('starting', 'running');
    RETURN v_n;
END $$;
REVOKE ALL ON FUNCTION expire_tasks() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION expire_tasks() TO dhabok_app;

-- 8. Tool calls can come from a task.
ALTER TABLE tool_calls DROP CONSTRAINT tool_calls_source_check;
ALTER TABLE tool_calls ADD CONSTRAINT tool_calls_source_check
    CHECK (source IN ('chat', 'workflow', 'task'));

-- 9. Objectives confirmed before this phase start running now.
UPDATE objectives SET status = 'running', updated_at = now() WHERE status = 'confirmed';
SELECT settle_objective(tenant_id, id) FROM objectives WHERE status = 'running';
