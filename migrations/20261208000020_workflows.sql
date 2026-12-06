-- Roadmap step 7, part A: workflows.
--
-- A workflow chains a workspace's agents: each step gives one agent an
-- instruction, which can use the run's input (`{{input}}`) and the previous
-- step's answer (`{{previous}}`). The worker runs the steps in order.
--
-- 1. `workflows` and append-only `workflow_versions` (the steps), like
--    agents: saving different steps adds a version.
-- 2. `workflow_runs`: one run of a version, with its input. The worker
--    claims a run with a lease (so two workers never run the same step),
--    runs one step, and gives it back; a step that fails for a passing
--    reason (provider busy or down) is tried again later, up to 3 times.
-- 3. `workflow_run_steps`: each finished step: what went in, what came out,
--    the model and tokens.
-- 4. Setting `workflows`: most steps per workflow, most active runs and runs
--    per day for each organization (Admin Portal).
-- 5. Usage purpose `workflow`; permissions `workflow.read`,
--    `workflow.manage` and `workflow.run`; the module ships.
--
-- Additive only.

INSERT INTO platform_settings (key, value)
VALUES ('workflows', '{"max_steps": 10, "max_active_runs_per_org": 3, "max_runs_per_day_per_org": 100}')
ON CONFLICT (key) DO NOTHING;

-- 1. Workflows.
CREATE TABLE workflows (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL,
    workspace_id    uuid NOT NULL,
    name            text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    description     text NOT NULL DEFAULT '' CHECK (char_length(description) <= 500),
    current_version integer NOT NULL DEFAULT 1 CHECK (current_version >= 1),
    created_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, workspace_id, name),
    UNIQUE (tenant_id, id)
);

CREATE TABLE workflow_versions (
    id          uuid PRIMARY KEY,
    tenant_id   uuid NOT NULL,
    workflow_id uuid NOT NULL,
    version     integer NOT NULL CHECK (version >= 1),
    -- [{"agent_id": "…", "instruction": "…"}, …]
    steps       jsonb NOT NULL CHECK (jsonb_typeof(steps) = 'array' AND jsonb_array_length(steps) >= 1),
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workflow_id) REFERENCES workflows (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (workflow_id, version)
);
CREATE TRIGGER workflow_versions_append_only BEFORE UPDATE ON workflow_versions
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- 2. Runs.
CREATE TABLE workflow_runs (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL,
    workspace_id    uuid NOT NULL,
    workflow_id     uuid NOT NULL,
    version         integer NOT NULL,
    input           text NOT NULL CHECK (char_length(input) <= 20000),
    status          text NOT NULL DEFAULT 'queued'
                    CHECK (status IN ('queued', 'running', 'succeeded', 'failed', 'cancelled')),
    step_count      integer NOT NULL CHECK (step_count >= 1),
    -- Steps finished so far.
    steps_done      integer NOT NULL DEFAULT 0 CHECK (steps_done >= 0 AND steps_done <= step_count),
    -- The last step's answer, once succeeded.
    output          text,
    error_code      text CHECK (char_length(error_code) <= 64),
    -- Tries of the current step that failed for a passing reason.
    attempts        integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at timestamptz NOT NULL DEFAULT now(),
    -- A worker is on it until then.
    lease_until     timestamptz,
    lease_token     uuid,
    started_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    started_at      timestamptz,
    finished_at     timestamptz,
    updated_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workflow_id) REFERENCES workflows (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, id),
    CHECK ((status IN ('succeeded', 'failed', 'cancelled')) = (finished_at IS NOT NULL)),
    CHECK ((status = 'failed') = (error_code IS NOT NULL))
);
CREATE INDEX workflow_runs_workflow ON workflow_runs (tenant_id, workflow_id, created_at DESC);
CREATE INDEX workflow_runs_tenant ON workflow_runs (tenant_id, created_at DESC);
CREATE INDEX workflow_runs_due ON workflow_runs (next_attempt_at)
    WHERE status IN ('queued', 'running');

-- 3. Finished steps.
CREATE TABLE workflow_run_steps (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL,
    run_id        uuid NOT NULL,
    position      integer NOT NULL CHECK (position >= 1),
    agent_id      uuid,
    agent_name    text NOT NULL,
    agent_version integer,
    input         text NOT NULL,
    output        text NOT NULL DEFAULT '',
    status        text NOT NULL CHECK (status IN ('succeeded', 'failed')),
    error_code    text CHECK (char_length(error_code) <= 64),
    model_id      uuid REFERENCES ai_models (id),
    input_tokens  integer NOT NULL DEFAULT 0 CHECK (input_tokens >= 0),
    output_tokens integer NOT NULL DEFAULT 0 CHECK (output_tokens >= 0),
    latency_ms    integer NOT NULL DEFAULT 0 CHECK (latency_ms >= 0),
    -- Knowledge passages the step was given (as agent replies keep them).
    sources       jsonb,
    created_at    timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, run_id) REFERENCES workflow_runs (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (run_id, position),
    CHECK ((status = 'failed') = (error_code IS NOT NULL))
);

ALTER TABLE workflows ENABLE ROW LEVEL SECURITY;
ALTER TABLE workflows FORCE ROW LEVEL SECURITY;
CREATE POLICY workflows_tenant_isolation ON workflows
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE workflow_versions ENABLE ROW LEVEL SECURITY;
ALTER TABLE workflow_versions FORCE ROW LEVEL SECURITY;
CREATE POLICY workflow_versions_tenant_isolation ON workflow_versions
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE workflow_runs ENABLE ROW LEVEL SECURITY;
ALTER TABLE workflow_runs FORCE ROW LEVEL SECURITY;
CREATE POLICY workflow_runs_tenant_isolation ON workflow_runs
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE workflow_run_steps ENABLE ROW LEVEL SECURITY;
ALTER TABLE workflow_run_steps FORCE ROW LEVEL SECURITY;
CREATE POLICY workflow_run_steps_tenant_isolation ON workflow_run_steps
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());

GRANT SELECT, INSERT, UPDATE ON workflows TO dhabok_app;
GRANT SELECT, INSERT ON workflow_versions TO dhabok_app;
GRANT SELECT, INSERT, UPDATE ON workflow_runs TO dhabok_app;
GRANT SELECT, INSERT ON workflow_run_steps TO dhabok_app;

-- The worker's next due run, across organizations: claimed with a lease
-- for `p_lease_seconds`. Returns nothing when none is due.
CREATE FUNCTION claim_workflow_run(p_lease_seconds integer)
    RETURNS TABLE (run_id uuid, tenant_id uuid, started_by uuid, lease_token uuid)
    LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    UPDATE workflow_runs r
       SET lease_until = now() + make_interval(secs => least(greatest(p_lease_seconds, 30), 3600)),
           lease_token = gen_random_uuid(),
           status = 'running',
           started_at = coalesce(r.started_at, now()),
           updated_at = now()
     WHERE r.id = (SELECT w.id FROM workflow_runs w
                    WHERE w.status IN ('queued', 'running')
                      AND w.next_attempt_at <= now()
                      AND (w.lease_until IS NULL OR w.lease_until < now())
                    ORDER BY w.next_attempt_at, w.created_at
                    LIMIT 1
                    FOR UPDATE SKIP LOCKED)
    RETURNING r.id, r.tenant_id, r.started_by, r.lease_token
$$;
REVOKE ALL ON FUNCTION claim_workflow_run(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION claim_workflow_run(integer) TO dhabok_app;

-- 5. Usage, permissions, module.
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_purpose_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_purpose_check
    CHECK (purpose IN ('test', 'agent', 'knowledge', 'workflow'));
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_tenant_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_tenant_check
    CHECK ((purpose IN ('agent', 'knowledge', 'workflow')) = (tenant_id IS NOT NULL));

INSERT INTO permissions (key) VALUES ('workflow.read'), ('workflow.manage'), ('workflow.run');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('tenant_owner', 'workflow.read'), ('tenant_owner', 'workflow.manage'), ('tenant_owner', 'workflow.run'),
    ('workspace_admin', 'workflow.read'), ('workspace_admin', 'workflow.manage'), ('workspace_admin', 'workflow.run'),
    ('developer', 'workflow.read'), ('developer', 'workflow.manage'), ('developer', 'workflow.run'),
    ('builder', 'workflow.read'), ('builder', 'workflow.manage'), ('builder', 'workflow.run'),
    ('team_manager', 'workflow.read'), ('team_manager', 'workflow.run'),
    ('member', 'workflow.read'), ('member', 'workflow.run'),
    ('operator', 'workflow.read'), ('operator', 'workflow.run'),
    ('auditor', 'workflow.read'),
    ('reviewer', 'workflow.read');

UPDATE modules SET shipped = true WHERE key = 'workflows';
