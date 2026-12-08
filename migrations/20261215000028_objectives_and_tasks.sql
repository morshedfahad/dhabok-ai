-- Workforce Phase 4: objectives (goals given to the Master AI CEO), their
-- plans and tasks, the planner's usage, the factory's provenance on agents,
-- permissions and the hidden `workforce` module.
--
-- An objective starts in `planning`; the worker asks the planner model for a
-- PlanV1, checks it and stores it (`awaiting_confirmation`). A person
-- confirms it: the Agent Factory reuses or creates agents and the tasks are
-- registered (`confirmed`). Running tasks comes in a later phase; the states
-- are all here so the schema doesn't change then.
--
-- Additive only.

-- 1. Objectives.
CREATE TABLE objectives (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL,
    workspace_id    uuid NOT NULL,
    goal            text NOT NULL CHECK (char_length(goal) BETWEEN 1 AND 20000),
    -- 1 suggest · 2 plan + confirm · 3 run authorised tasks · 4 long-running.
    autonomy        smallint NOT NULL DEFAULT 2 CHECK (autonomy BETWEEN 1 AND 4),
    status          text NOT NULL DEFAULT 'planning'
                    CHECK (status IN ('planning', 'awaiting_confirmation', 'confirmed', 'running',
                                      'waiting', 'completed', 'failed', 'cancelled')),
    -- The current checked PlanV1; earlier ones stay in objective_plans.
    plan            jsonb CHECK (plan IS NULL OR jsonb_typeof(plan) = 'object'),
    plan_version    integer NOT NULL DEFAULT 0 CHECK (plan_version >= 0),
    -- Why the last plan was refused: [{"at": "…", "problem": "…"}].
    issues          jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(issues) = 'array'),
    budget          numeric(20,4) CHECK (budget IS NULL OR budget > 0),
    spent           numeric(20,4) NOT NULL DEFAULT 0,
    summary         text CHECK (char_length(summary) <= 20000),
    error_code      text CHECK (char_length(error_code) <= 64),
    idempotency_key text CHECK (char_length(idempotency_key) BETWEEN 1 AND 100),
    -- Planner tries that failed for a passing reason.
    attempts        integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at timestamptz NOT NULL DEFAULT now(),
    lease_until     timestamptz,
    lease_token     uuid,
    started_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    planned_at      timestamptz,
    confirmed_at    timestamptz,
    confirmed_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    finished_at     timestamptz,
    updated_at      timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, id),
    CHECK ((status IN ('completed', 'failed', 'cancelled')) = (finished_at IS NOT NULL)),
    CHECK ((status = 'failed') = (error_code IS NOT NULL)),
    CHECK (status IN ('planning', 'failed', 'cancelled') OR plan IS NOT NULL)
);
CREATE INDEX objectives_workspace ON objectives (tenant_id, workspace_id, created_at DESC);
CREATE INDEX objectives_due ON objectives (next_attempt_at) WHERE status = 'planning';
CREATE UNIQUE INDEX objectives_idempotency ON objectives (tenant_id, started_by, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

-- 2. Every plan an objective had (append-only).
CREATE TABLE objective_plans (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL,
    objective_id uuid NOT NULL,
    version      integer NOT NULL CHECK (version >= 1),
    plan         jsonb NOT NULL CHECK (jsonb_typeof(plan) = 'object'),
    reason       text NOT NULL CHECK (reason IN ('initial', 'replan', 'person_edit')),
    usage_id     uuid,
    created_at   timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, objective_id) REFERENCES objectives (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (objective_id, version)
);
CREATE TRIGGER objective_plans_append_only BEFORE UPDATE ON objective_plans
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- 3. Agents the factory created keep where they came from.
ALTER TABLE agents ADD COLUMN created_for_objective uuid REFERENCES objectives (id) ON DELETE SET NULL;

-- 4. Tasks of a confirmed plan.
CREATE TABLE tasks (
    id                uuid PRIMARY KEY,
    tenant_id         uuid NOT NULL,
    objective_id      uuid NOT NULL,
    plan_key          text NOT NULL CHECK (plan_key ~ '^[a-z][a-z0-9_-]{0,39}$'),
    position          integer NOT NULL CHECK (position >= 1),
    title             text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 120),
    instruction       text NOT NULL CHECK (char_length(instruction) BETWEEN 1 AND 4000),
    agent_id          uuid REFERENCES agents (id) ON DELETE SET NULL,
    -- The agent's version when the task was registered (pinned).
    agent_version     integer,
    -- The factory created the agent for this task (otherwise it reused one).
    agent_created     boolean NOT NULL DEFAULT false,
    capability_keys   text[] NOT NULL DEFAULT '{}' CHECK (cardinality(capability_keys) <= 20),
    estimated_credits numeric(20,4) CHECK (estimated_credits IS NULL OR estimated_credits >= 0),
    state             text NOT NULL DEFAULT 'registered'
                      CHECK (state IN ('registered', 'queued', 'starting', 'running', 'waiting',
                                       'suspended', 'completed', 'failed', 'cancelled', 'terminated')),
    attempts          integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts      integer NOT NULL DEFAULT 3 CHECK (max_attempts BETWEEN 1 AND 10),
    next_attempt_at   timestamptz NOT NULL DEFAULT now(),
    lease_until       timestamptz,
    lease_token       uuid,
    timeout_seconds   integer NOT NULL DEFAULT 600 CHECK (timeout_seconds BETWEEN 30 AND 3600),
    output            text,
    error_code        text CHECK (char_length(error_code) <= 64),
    created_at        timestamptz NOT NULL DEFAULT now(),
    started_at        timestamptz,
    finished_at       timestamptz,
    updated_at        timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, objective_id) REFERENCES objectives (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, id),
    UNIQUE (objective_id, plan_key),
    CHECK ((state IN ('completed', 'failed', 'cancelled', 'terminated')) = (finished_at IS NOT NULL)),
    CHECK ((state = 'failed') = (error_code IS NOT NULL))
);
CREATE INDEX tasks_objective ON tasks (tenant_id, objective_id, position);
CREATE INDEX tasks_agent ON tasks (agent_id) WHERE agent_id IS NOT NULL;

CREATE TABLE task_dependencies (
    tenant_id  uuid NOT NULL,
    task_id    uuid NOT NULL,
    depends_on uuid NOT NULL,
    PRIMARY KEY (task_id, depends_on),
    FOREIGN KEY (tenant_id, task_id) REFERENCES tasks (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, depends_on) REFERENCES tasks (tenant_id, id) ON DELETE CASCADE,
    CHECK (task_id <> depends_on)
);
CREATE INDEX task_dependencies_depends_on ON task_dependencies (depends_on);

-- Both tasks belong to one objective, and dependencies never form a cycle
-- (the plan checker refuses them first; this is the last line).
CREATE FUNCTION task_dependencies_check() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    IF (SELECT count(DISTINCT objective_id) FROM tasks
         WHERE id IN (NEW.task_id, NEW.depends_on)) <> 1 THEN
        RAISE EXCEPTION 'tasks of different objectives' USING ERRCODE = 'check_violation';
    END IF;
    IF EXISTS (
        WITH RECURSIVE up(id) AS (
            SELECT NEW.depends_on
            UNION
            SELECT d.depends_on FROM task_dependencies d JOIN up ON d.task_id = up.id
        )
        SELECT 1 FROM up WHERE id = NEW.task_id
    ) THEN
        RAISE EXCEPTION 'task dependencies form a cycle' USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER task_dependencies_check BEFORE INSERT ON task_dependencies
    FOR EACH ROW EXECUTE FUNCTION task_dependencies_check();
CREATE TRIGGER task_dependencies_append_only BEFORE UPDATE ON task_dependencies
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- 5. Row-level security.
ALTER TABLE objectives ENABLE ROW LEVEL SECURITY;
ALTER TABLE objectives FORCE ROW LEVEL SECURITY;
CREATE POLICY objectives_tenant_isolation ON objectives
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE objective_plans ENABLE ROW LEVEL SECURITY;
ALTER TABLE objective_plans FORCE ROW LEVEL SECURITY;
CREATE POLICY objective_plans_tenant_isolation ON objective_plans
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE tasks ENABLE ROW LEVEL SECURITY;
ALTER TABLE tasks FORCE ROW LEVEL SECURITY;
CREATE POLICY tasks_tenant_isolation ON tasks
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE task_dependencies ENABLE ROW LEVEL SECURITY;
ALTER TABLE task_dependencies FORCE ROW LEVEL SECURITY;
CREATE POLICY task_dependencies_tenant_isolation ON task_dependencies
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());

GRANT SELECT, INSERT, UPDATE ON objectives TO dhabok_app;
GRANT SELECT, INSERT ON objective_plans TO dhabok_app;
GRANT SELECT, INSERT, UPDATE ON tasks TO dhabok_app;
GRANT SELECT, INSERT ON task_dependencies TO dhabok_app;

-- The worker's next objective to plan, across organizations, claimed with a
-- lease for `p_lease_seconds`.
CREATE FUNCTION claim_objective_plan(p_lease_seconds integer)
    RETURNS TABLE (objective_id uuid, tenant_id uuid, started_by uuid, lease_token uuid)
    LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    UPDATE objectives o
       SET lease_until = now() + make_interval(secs => least(greatest(p_lease_seconds, 30), 3600)),
           lease_token = gen_random_uuid(),
           updated_at = now()
     WHERE o.id = (SELECT x.id FROM objectives x
                    WHERE x.status = 'planning'
                      AND x.next_attempt_at <= now()
                      AND (x.lease_until IS NULL OR x.lease_until < now())
                    ORDER BY x.next_attempt_at, x.created_at
                    LIMIT 1
                    FOR UPDATE SKIP LOCKED)
    RETURNING o.id, o.tenant_id, o.started_by, o.lease_token
$$;
REVOKE ALL ON FUNCTION claim_objective_plan(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION claim_objective_plan(integer) TO dhabok_app;

-- 6. Usage: the planner's calls (and, later, tasks') are charged to the
-- organization. source_id is the objective.
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_purpose_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_purpose_check
    CHECK (purpose IN ('test', 'agent', 'knowledge', 'workflow', 'planner', 'task'));
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_tenant_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_tenant_check
    CHECK ((purpose IN ('agent', 'knowledge', 'workflow', 'planner', 'task')) = (tenant_id IS NOT NULL));

-- 7. Model fallback: when a model is busy or down, its fallback answers.
ALTER TABLE ai_models ADD COLUMN fallback_model_id uuid REFERENCES ai_models (id) ON DELETE SET NULL,
    ADD CONSTRAINT ai_models_fallback_not_self CHECK (fallback_model_id IS NULL OR fallback_model_id <> id);

-- 8. Permissions and the module (off until staff enable it).
INSERT INTO permissions (key) VALUES ('objective.read'), ('objective.run'), ('objective.manage');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('tenant_owner', 'objective.read'), ('tenant_owner', 'objective.run'), ('tenant_owner', 'objective.manage'),
    ('workspace_admin', 'objective.read'), ('workspace_admin', 'objective.run'), ('workspace_admin', 'objective.manage'),
    ('developer', 'objective.read'), ('developer', 'objective.run'), ('developer', 'objective.manage'),
    ('builder', 'objective.read'), ('builder', 'objective.run'), ('builder', 'objective.manage'),
    ('team_manager', 'objective.read'), ('team_manager', 'objective.run'),
    ('member', 'objective.read'), ('member', 'objective.run'),
    ('operator', 'objective.read'), ('operator', 'objective.run'),
    ('auditor', 'objective.read'),
    ('reviewer', 'objective.read');

INSERT INTO modules (key, name, description, shipped, sort_order) VALUES
    ('workforce',
     '{"en": "AI Workforce", "bn-BD": "এআই কর্মীদল"}',
     '{"en": "Give a goal to the Master AI CEO: it plans the work and assembles the agents.", "bn-BD": "মাস্টার এআই সিইও-কে একটি লক্ষ্য দিন: এটি কাজের পরিকল্পনা করে এবং এজেন্টদের দল গঠন করে।"}',
     true, 6);
