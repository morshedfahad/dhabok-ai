-- Phase L: how new accounts get on, counted inside Dhabok (no outside
-- tracker): signed up → confirmed email → in an organization → AI team →
-- first goal → first result → came back another day. Counts only, no names.
-- For staff with monitoring access (checked in the API).

CREATE FUNCTION growth_funnel(p_days integer)
    RETURNS jsonb
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    WITH cohort AS (
        SELECT u.id, u.created_at, u.email_verified_at
          FROM users u
         WHERE u.created_at > now() - make_interval(days => greatest(1, least(p_days, 365)))
    ), orgs AS (
        SELECT c.id AS user_id, ms.tenant_id
          FROM cohort c JOIN memberships ms ON ms.user_id = c.id AND ms.status = 'active'
    ), first_result AS (
        SELECT c.id AS user_id, min(o.finished_at) AS at
          FROM cohort c JOIN objectives o ON o.started_by = c.id AND o.status = 'completed'
         GROUP BY c.id
    )
    SELECT jsonb_build_object(
        'days', greatest(1, least(p_days, 365)),
        'signed_up', (SELECT count(*) FROM cohort),
        'verified', (SELECT count(*) FROM cohort WHERE email_verified_at IS NOT NULL),
        'in_organization', (SELECT count(DISTINCT user_id) FROM orgs),
        'has_team', (SELECT count(DISTINCT g.user_id) FROM orgs g
                      WHERE EXISTS (SELECT 1 FROM agents a WHERE a.tenant_id = g.tenant_id)),
        'first_goal', (SELECT count(*) FROM cohort c
                        WHERE EXISTS (SELECT 1 FROM objectives o WHERE o.started_by = c.id)),
        'first_result', (SELECT count(*) FROM first_result),
        'came_back', (SELECT count(*) FROM cohort c
                       WHERE EXISTS (SELECT 1 FROM sessions s WHERE s.user_id = c.id
                                        AND s.last_seen_at >= c.created_at + interval '1 day')),
        'median_minutes_to_first_result',
            (SELECT round(percentile_cont(0.5) WITHIN GROUP (
                     ORDER BY extract(epoch FROM f.at - c.created_at) / 60)::numeric)
               FROM first_result f JOIN cohort c ON c.id = f.user_id)
    );
$$;
REVOKE ALL ON FUNCTION growth_funnel(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION growth_funnel(integer) TO dhabok_admin;
