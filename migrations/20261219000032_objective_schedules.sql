-- Workforce Phase 6c: scheduled goals.
--
-- A saved goal (with its autonomy and budget) is given to the Master AI CEO
-- by itself every hour, day or week, at a time in the schedule's own time
-- zone. It is started as the member who last saved the schedule, with their
-- access, limits and credits checked each time, exactly like a goal started
-- by hand. Missed times (worker down) become one goal, not many.
--
-- Additive only.

CREATE TABLE objective_schedules (
    id                uuid PRIMARY KEY,
    tenant_id         uuid NOT NULL,
    workspace_id      uuid NOT NULL,
    goal              text NOT NULL CHECK (char_length(goal) BETWEEN 1 AND 20000),
    autonomy          smallint NOT NULL DEFAULT 2 CHECK (autonomy BETWEEN 1 AND 3),
    budget            numeric(20,4) CHECK (budget IS NULL OR budget > 0),
    frequency         text NOT NULL CHECK (frequency IN ('hourly', 'daily', 'weekly')),
    minute            integer NOT NULL CHECK (minute BETWEEN 0 AND 59),
    hour              integer NOT NULL DEFAULT 0 CHECK (hour BETWEEN 0 AND 23),
    weekday           integer NOT NULL DEFAULT 1 CHECK (weekday BETWEEN 1 AND 7),
    timezone          text NOT NULL CHECK (char_length(timezone) BETWEEN 1 AND 64),
    enabled           boolean NOT NULL DEFAULT true,
    next_run_at       timestamptz NOT NULL,
    last_run_at       timestamptz,
    last_objective_id uuid,
    -- Why the last time didn't start a goal (limits, credits, access).
    last_error        text CHECK (char_length(last_error) <= 64),
    run_as            uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, id),
    -- Running without asking needs a budget.
    CHECK (autonomy < 3 OR budget IS NOT NULL)
);
CREATE INDEX objective_schedules_workspace ON objective_schedules (tenant_id, workspace_id, created_at);
CREATE INDEX objective_schedules_due ON objective_schedules (next_run_at) WHERE enabled;

ALTER TABLE objective_schedules ENABLE ROW LEVEL SECURITY;
ALTER TABLE objective_schedules FORCE ROW LEVEL SECURITY;
CREATE POLICY objective_schedules_tenant_isolation ON objective_schedules
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON objective_schedules TO dhabok_app;

-- The worker's due schedules, across organizations: each moves on to its
-- next time as it is taken, so it is taken once.
CREATE FUNCTION claim_objective_schedules(p_limit integer)
    RETURNS TABLE (schedule_id uuid, tenant_id uuid, run_as uuid, run_at timestamptz)
    LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    UPDATE objective_schedules s
       SET next_run_at = workflow_schedule_next(s.frequency, s.minute, s.hour, s.weekday,
                                                s.timezone, now()),
           last_run_at = now(),
           updated_at = now()
     WHERE s.id IN (SELECT x.id FROM objective_schedules x
                     WHERE x.enabled AND x.next_run_at <= now()
                     ORDER BY x.next_run_at
                     LIMIT least(greatest(p_limit, 1), 100)
                     FOR UPDATE SKIP LOCKED)
    RETURNING s.id, s.tenant_id, s.run_as, s.last_run_at
$$;
REVOKE ALL ON FUNCTION claim_objective_schedules(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION claim_objective_schedules(integer) TO dhabok_app;

-- Which schedule started a goal.
ALTER TABLE objectives ADD COLUMN schedule_id uuid REFERENCES objective_schedules (id) ON DELETE SET NULL;
