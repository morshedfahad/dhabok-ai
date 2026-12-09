-- Workforce Phase 9 (part A): limits staff manage, and runtime numbers.
--
-- 1. The `workforce` platform setting: goals per organization per day, goals
--    being planned at once, and tasks running at once per organization. Until
--    now these were fixed in code; the defaults keep the same values.
-- 2. `workforce_runtime()`: numbers for the Admin Portal across
--    organizations (counts, durations, credits): never goals, results or
--    memories.
--
-- Additive only.

INSERT INTO platform_settings (key, value)
VALUES ('workforce', '{"max_objectives_per_day_per_org": 50, "max_planning_per_org": 3,
                       "max_parallel_tasks_per_org": 2}')
ON CONFLICT (key) DO NOTHING;

CREATE FUNCTION workforce_runtime() RETURNS jsonb
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT jsonb_build_object(
        'objectives_by_status', (
            SELECT coalesce(jsonb_object_agg(status, n), '{}'::jsonb) FROM (
                SELECT status, count(*) AS n FROM objectives
                 WHERE created_at > now() - interval '30 days' GROUP BY status) s),
        'tasks_by_state', (
            SELECT coalesce(jsonb_object_agg(state, n), '{}'::jsonb) FROM (
                SELECT state, count(*) AS n FROM tasks
                 WHERE created_at > now() - interval '30 days' GROUP BY state) s),
        'failures_by_error', (
            SELECT coalesce(jsonb_object_agg(error_code, n), '{}'::jsonb) FROM (
                SELECT coalesce(error_code, 'other') AS error_code, count(*) AS n FROM tasks
                 WHERE state IN ('failed', 'terminated')
                   AND finished_at > now() - interval '30 days'
                 GROUP BY 1 ORDER BY 2 DESC LIMIT 20) s),
        'sessions_running', (SELECT count(*) FROM agent_sessions WHERE state = 'running'),
        'approvals_pending', (SELECT count(*) FROM approvals WHERE status = 'pending'),
        'avg_task_seconds', (
            SELECT coalesce(round(avg(extract(epoch FROM (s.ended_at - s.started_at)))::numeric, 1), 0)
              FROM agent_sessions s
             WHERE s.state = 'completed' AND s.ended_at > now() - interval '30 days'),
        'credits_30d', (
            SELECT coalesce(sum(-c.amount), 0) FROM credit_entries c
              JOIN ai_usage u ON u.id = c.usage_id
             WHERE u.purpose IN ('planner', 'task') AND c.created_at > now() - interval '30 days'),
        'top_orgs', (
            SELECT coalesce(jsonb_agg(row_to_json(o)), '[]'::jsonb) FROM (
                SELECT t.id AS tenant_id, t.name,
                       (SELECT count(*) FROM objectives x WHERE x.tenant_id = t.id
                         AND x.created_at > now() - interval '30 days') AS objectives,
                       (SELECT count(*) FROM tasks x WHERE x.tenant_id = t.id
                         AND x.created_at > now() - interval '30 days') AS tasks,
                       coalesce((SELECT sum(-c.amount) FROM credit_entries c
                                   JOIN ai_usage u ON u.id = c.usage_id
                                  WHERE c.tenant_id = t.id AND u.purpose IN ('planner', 'task')
                                    AND c.created_at > now() - interval '30 days'), 0) AS credits
                  FROM tenants t
                 WHERE EXISTS (SELECT 1 FROM objectives x WHERE x.tenant_id = t.id
                                 AND x.created_at > now() - interval '30 days')
                 ORDER BY credits DESC, objectives DESC
                 LIMIT 10) o)
    )
$$;
REVOKE ALL ON FUNCTION workforce_runtime() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION workforce_runtime() TO dhabok_admin;
