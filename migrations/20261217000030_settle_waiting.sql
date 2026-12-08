-- Workforce Phase 6a: an objective waits when nothing can run because tasks
-- are paused for budget, even while later tasks are still waiting for them
-- (029 only waited when every open task was paused).

CREATE OR REPLACE FUNCTION settle_objective(p_tenant uuid, p_objective uuid) RETURNS text
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
    v_status text;
    v_open   integer;
    v_bad    integer;
    v_paused integer;
    v_active integer;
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
           count(*) FILTER (WHERE state = 'suspended'),
           count(*) FILTER (WHERE state IN ('queued', 'starting', 'running', 'waiting'))
      INTO v_open, v_bad, v_paused, v_active
      FROM tasks WHERE tenant_id = p_tenant AND objective_id = p_objective;
    IF v_open = 0 THEN
        v_status := CASE WHEN v_bad = 0 THEN 'completed' ELSE 'failed' END;
        UPDATE objectives
           SET status = v_status, finished_at = now(), updated_at = now(),
               error_code = CASE WHEN v_bad = 0 THEN NULL ELSE 'tasks_failed' END
         WHERE tenant_id = p_tenant AND id = p_objective;
    ELSIF v_active = 0 AND v_paused > 0 AND v_status = 'running' THEN
        v_status := 'waiting';
        UPDATE objectives SET status = 'waiting', updated_at = now()
         WHERE tenant_id = p_tenant AND id = p_objective;
    ELSIF v_active > 0 AND v_status = 'waiting' THEN
        v_status := 'running';
        UPDATE objectives SET status = 'running', updated_at = now()
         WHERE tenant_id = p_tenant AND id = p_objective;
    END IF;
    RETURN v_status;
END $$;
