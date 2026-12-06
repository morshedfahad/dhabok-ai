-- Roadmap step 7, part B: workflow schedules and templates.
--
-- 1. `workflow_schedules`: a workflow started by itself every hour, day or
--    week, at a time in the schedule's own time zone, with a fixed input.
--    It runs as the member who last saved it, with their access checked
--    each time. Missed times (worker down) become one run, not many.
-- 2. `workflow_runs.schedule_id`: which schedule started a run.
-- 3. `workflow_templates`: ready-made workflows staff publish from the Admin
--    Portal (name and description per language, steps). A step can suggest
--    an agent template; organizations pick their own agent for each step.
--    `workflows.template_id` records which template a workflow came from.
-- 4. Setting `workflows` gains `max_schedules_per_org` (10).
--
-- Additive only.

UPDATE platform_settings
   SET value = value || '{"max_schedules_per_org": 10}'::jsonb
 WHERE key = 'workflows' AND NOT value ? 'max_schedules_per_org';

-- 1. Schedules.
CREATE TABLE workflow_schedules (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL,
    workspace_id uuid NOT NULL,
    workflow_id  uuid NOT NULL,
    input        text NOT NULL DEFAULT '' CHECK (char_length(input) <= 20000),
    frequency    text NOT NULL CHECK (frequency IN ('hourly', 'daily', 'weekly')),
    minute       integer NOT NULL CHECK (minute BETWEEN 0 AND 59),
    hour         integer NOT NULL DEFAULT 0 CHECK (hour BETWEEN 0 AND 23),
    -- ISO day of the week: 1 Monday … 7 Sunday (weekly only).
    weekday      integer NOT NULL DEFAULT 1 CHECK (weekday BETWEEN 1 AND 7),
    timezone     text NOT NULL CHECK (char_length(timezone) BETWEEN 1 AND 64),
    enabled      boolean NOT NULL DEFAULT true,
    next_run_at  timestamptz NOT NULL,
    last_run_at  timestamptz,
    last_run_id  uuid,
    -- Why the last time didn't start a run (limits, credits, access).
    last_error   text CHECK (char_length(last_error) <= 64),
    -- Whose access the runs use: whoever last saved the schedule.
    run_as       uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workflow_id) REFERENCES workflows (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, id)
);
CREATE INDEX workflow_schedules_workflow ON workflow_schedules (tenant_id, workflow_id);
CREATE INDEX workflow_schedules_due ON workflow_schedules (next_run_at) WHERE enabled;

ALTER TABLE workflow_schedules ENABLE ROW LEVEL SECURITY;
ALTER TABLE workflow_schedules FORCE ROW LEVEL SECURITY;
CREATE POLICY workflow_schedules_tenant_isolation ON workflow_schedules
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON workflow_schedules TO dhabok_app;

-- The next time after `p_after`, in the schedule's time zone.
CREATE FUNCTION workflow_schedule_next(
    p_frequency text, p_minute integer, p_hour integer, p_weekday integer,
    p_timezone text, p_after timestamptz)
    RETURNS timestamptz LANGUAGE plpgsql STABLE SET search_path = pg_catalog AS $$
DECLARE
    local_now timestamp := p_after AT TIME ZONE p_timezone;
    candidate timestamp;
BEGIN
    IF p_frequency = 'hourly' THEN
        candidate := date_trunc('hour', local_now) + make_interval(mins => p_minute);
        IF candidate <= local_now THEN candidate := candidate + interval '1 hour'; END IF;
    ELSIF p_frequency = 'daily' THEN
        candidate := date_trunc('day', local_now) + make_interval(hours => p_hour, mins => p_minute);
        IF candidate <= local_now THEN candidate := candidate + interval '1 day'; END IF;
    ELSE
        candidate := date_trunc('day', local_now)
            + make_interval(days => (p_weekday - extract(isodow FROM local_now)::integer + 7) % 7,
                            hours => p_hour, mins => p_minute);
        IF candidate <= local_now THEN candidate := candidate + interval '7 days'; END IF;
    END IF;
    RETURN candidate AT TIME ZONE p_timezone;
END
$$;
GRANT EXECUTE ON FUNCTION workflow_schedule_next(text, integer, integer, integer, text, timestamptz) TO dhabok_app;

-- The worker's due schedules, across organizations: each moves on to its
-- next time as it is taken, so it is taken once.
CREATE FUNCTION claim_workflow_schedules(p_limit integer)
    RETURNS TABLE (schedule_id uuid, tenant_id uuid, run_as uuid)
    LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    UPDATE workflow_schedules s
       SET next_run_at = workflow_schedule_next(s.frequency, s.minute, s.hour, s.weekday,
                                                s.timezone, now()),
           last_run_at = now(),
           updated_at = now()
     WHERE s.id IN (SELECT w.id FROM workflow_schedules w
                     WHERE w.enabled AND w.next_run_at <= now()
                     ORDER BY w.next_run_at
                     LIMIT least(greatest(p_limit, 1), 100)
                     FOR UPDATE SKIP LOCKED)
    RETURNING s.id, s.tenant_id, s.run_as
$$;
REVOKE ALL ON FUNCTION claim_workflow_schedules(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION claim_workflow_schedules(integer) TO dhabok_app;

-- 2. Which schedule started a run.
ALTER TABLE workflow_runs ADD COLUMN schedule_id uuid;

-- 3. Templates (platform-wide; not tenant data).
CREATE TABLE workflow_templates (
    id          uuid PRIMARY KEY,
    name        jsonb NOT NULL CHECK (jsonb_typeof(name) = 'object'),
    description jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(description) = 'object'),
    -- [{"instruction": "…", "agent_template_id": "…" | null}, …]
    steps       jsonb NOT NULL CHECK (jsonb_typeof(steps) = 'array' AND jsonb_array_length(steps) >= 1),
    published   boolean NOT NULL DEFAULT false,
    sort_order  integer NOT NULL DEFAULT 0,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    updated_by  uuid REFERENCES users (id) ON DELETE SET NULL
);
GRANT SELECT ON workflow_templates TO dhabok_app;
GRANT SELECT, INSERT, UPDATE ON workflow_templates TO dhabok_admin;

ALTER TABLE workflows ADD COLUMN template_id uuid REFERENCES workflow_templates (id);
