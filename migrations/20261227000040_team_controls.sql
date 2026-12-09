-- Team controls: a person can pause, resume or stop a team member (agent),
-- move its open steps to another, and give it a monthly credit limit
-- (warned at 80 %, paused at 100 %). Steps get a comment thread that the
-- member reads before it works on the step again.
--
-- Additive only: two columns on agents, one table; nothing is removed.

-- 1. Member status and monthly limit. `active` runs as before; `paused`
--    keeps its steps waiting until resumed; `stopped` ends its open steps
--    and is no longer picked for new plans (its history stays).
ALTER TABLE agents
    ADD COLUMN run_state text NOT NULL DEFAULT 'active'
        CHECK (run_state IN ('active', 'paused', 'stopped')),
    ADD COLUMN monthly_limit numeric(20, 4)
        CHECK (monthly_limit IS NULL OR (monthly_limit > 0 AND monthly_limit <= 1000000000)),
    -- The first day of the month whose 80 % warning was sent (once a month).
    ADD COLUMN limit_warned_month date;

-- Credits charged for one member's work: found through ai_usage.agent_id.
CREATE INDEX ai_usage_agent ON ai_usage (agent_id, created_at DESC) WHERE agent_id IS NOT NULL;

-- 2. Comments on a step, oldest first. Append-only.
CREATE TABLE task_comments (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    objective_id  uuid NOT NULL,
    task_id       uuid NOT NULL REFERENCES tasks (id) ON DELETE CASCADE,
    -- `person` writes; `system` records control actions (moved, paused).
    author        text NOT NULL CHECK (author IN ('person', 'system')),
    author_user   uuid REFERENCES users (id) ON DELETE SET NULL,
    body          text NOT NULL CHECK (char_length(body) BETWEEN 1 AND 4000),
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX task_comments_task ON task_comments (tenant_id, task_id, created_at);

CREATE FUNCTION task_comments_append_only() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    RAISE EXCEPTION 'task comments cannot be changed' USING ERRCODE = 'check_violation';
END $$;
CREATE TRIGGER task_comments_append_only BEFORE UPDATE ON task_comments
    FOR EACH ROW EXECUTE FUNCTION task_comments_append_only();

ALTER TABLE task_comments ENABLE ROW LEVEL SECURITY;
ALTER TABLE task_comments FORCE ROW LEVEL SECURITY;
CREATE POLICY task_comments_tenant_isolation ON task_comments
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON task_comments TO dhabok_app;

-- 3. Members past 80 % of their monthly limit: the organization's owners
--    get the usual alert email, once a month per member. Run by the worker.
CREATE FUNCTION warn_member_limits(p_base_url text)
    RETURNS integer
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    r       record;
    v_month date := date_trunc('month', now(), 'UTC')::date;
    v_n     integer := 0;
BEGIN
    FOR r IN
        SELECT a.tenant_id, a.id, a.name, a.monthly_limit, t.name AS tenant_name, s.spent
          FROM agents a
          JOIN tenants t ON t.id = a.tenant_id AND t.status = 'active'
          CROSS JOIN LATERAL (
              SELECT coalesce(-sum(c.amount), 0) AS spent
                FROM credit_entries c JOIN ai_usage u ON u.id = c.usage_id
               WHERE c.tenant_id = a.tenant_id AND u.agent_id = a.id
                 AND c.created_at >= date_trunc('month', now(), 'UTC')) s
         WHERE a.monthly_limit IS NOT NULL AND a.run_state <> 'stopped'
           AND (a.limit_warned_month IS NULL OR a.limit_warned_month < v_month)
           AND s.spent >= a.monthly_limit * 0.8
         ORDER BY a.tenant_id, a.id
           FOR UPDATE OF a SKIP LOCKED
    LOOP
        INSERT INTO system_email_outbox (id, user_id, template_key, template_version, locale, to_email, payload)
        SELECT gen_random_uuid(), u.id, 'alert', tpl.version, tpl.locale, u.email,
               jsonb_build_object(
                   'tenant_name', r.tenant_name,
                   'link', rtrim(p_base_url, '/') || '/orgs/' || r.tenant_id || '/departments',
                   'alert_text', CASE WHEN tpl.locale = 'bn-BD'
                       THEN format('%s এই মাসের সীমার %s%% ব্যবহার করেছে (%s / %s ক্রেডিট)। সীমায় পৌঁছালে কাজ থেমে যাবে।',
                                   r.name, floor(100 * r.spent / r.monthly_limit), trim_scale(round(r.spent, 2)), trim_scale(r.monthly_limit))
                       ELSE format('%s has used %s%% of its monthly limit (%s of %s credits). Its work pauses when it reaches the limit.',
                                   r.name, floor(100 * r.spent / r.monthly_limit), trim_scale(round(r.spent, 2)), trim_scale(r.monthly_limit))
                   END)
          FROM memberships ms
          JOIN role_bindings rb ON rb.membership_id = ms.id AND rb.tenant_id = ms.tenant_id
                               AND rb.workspace_id IS NULL AND rb.role_key = 'tenant_owner'
          JOIN users u ON u.id = ms.user_id AND u.status = 'active' AND u.email_verified_at IS NOT NULL
          CROSS JOIN LATERAL (
              SELECT e.locale, max(e.version) AS version FROM email_templates e
               WHERE e.key = 'alert' AND e.locale IN (u.locale, 'en')
               GROUP BY e.locale
               ORDER BY (e.locale = u.locale) DESC
               LIMIT 1) tpl
         WHERE ms.tenant_id = r.tenant_id AND ms.status = 'active';
        UPDATE agents SET limit_warned_month = v_month WHERE tenant_id = r.tenant_id AND id = r.id;
        v_n := v_n + 1;
    END LOOP;
    RETURN v_n;
END
$$;
REVOKE ALL ON FUNCTION warn_member_limits(text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION warn_member_limits(text) TO dhabok_app;
