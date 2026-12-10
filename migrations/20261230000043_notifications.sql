-- In-app notifications, and an email for the ones left unread: a goal's plan
-- is ready, a goal finished or failed, a step waits for approval, a website
-- visitor waits for a person. Written by triggers (SECURITY DEFINER); people
-- read and mark only their own. Additive only.

ALTER TABLE users ADD COLUMN notify_email boolean NOT NULL DEFAULT true;

CREATE TABLE notifications (
    id          uuid PRIMARY KEY,
    tenant_id   uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    tenant_name text NOT NULL,
    user_id     uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    kind        text NOT NULL CHECK (kind IN ('plan_ready', 'goal_done', 'goal_failed',
                                              'approval_waiting', 'visitor_waiting')),
    title       text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200),
    -- A path inside the customer site, e.g. /orgs/<t>/objectives/<w>/<o>.
    link        text NOT NULL CHECK (link LIKE '/orgs/%' AND char_length(link) <= 300),
    created_at  timestamptz NOT NULL DEFAULT now(),
    read_at     timestamptz,
    emailed_at  timestamptz
);
CREATE INDEX notifications_user ON notifications (user_id, created_at DESC);
CREATE INDEX notifications_unsent ON notifications (created_at) WHERE emailed_at IS NULL AND read_at IS NULL;

ALTER TABLE notifications ENABLE ROW LEVEL SECURITY;
ALTER TABLE notifications FORCE ROW LEVEL SECURITY;
-- Across organizations: each person sees only their own.
CREATE POLICY notifications_own ON notifications
    USING (user_id = app_user_id()) WITH CHECK (user_id = app_user_id());
GRANT SELECT, UPDATE (read_at) ON notifications TO dhabok_app;

CREATE FUNCTION notify_users(p_tenant uuid, p_users uuid[], p_kind text, p_title text, p_link text)
    RETURNS void
    LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    INSERT INTO notifications (id, tenant_id, tenant_name, user_id, kind, title, link)
    SELECT gen_random_uuid(), t.id, t.name, u, p_kind,
           left(regexp_replace(btrim(p_title), '\s+', ' ', 'g'), 200), p_link
      FROM tenants t, unnest(p_users) AS u
     WHERE t.id = p_tenant AND u IS NOT NULL AND btrim(p_title) <> '';
$$;
REVOKE ALL ON FUNCTION notify_users(uuid, uuid[], text, text, text) FROM PUBLIC;

-- The organization's owners.
CREATE FUNCTION tenant_owner_ids(p_tenant uuid)
    RETURNS uuid[]
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT coalesce(array_agg(DISTINCT ms.user_id), '{}')
      FROM memberships ms
      JOIN role_bindings rb ON rb.membership_id = ms.id AND rb.tenant_id = ms.tenant_id
                           AND rb.workspace_id IS NULL AND rb.role_key = 'tenant_owner'
     WHERE ms.tenant_id = p_tenant AND ms.status = 'active';
$$;
REVOKE ALL ON FUNCTION tenant_owner_ids(uuid) FROM PUBLIC;

CREATE FUNCTION objectives_notify() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    v_kind text := CASE NEW.status WHEN 'awaiting_confirmation' THEN 'plan_ready'
                                   WHEN 'completed' THEN 'goal_done'
                                   WHEN 'failed' THEN 'goal_failed' END;
BEGIN
    IF v_kind IS NOT NULL AND NEW.status IS DISTINCT FROM OLD.status AND NEW.started_by IS NOT NULL THEN
        PERFORM notify_users(NEW.tenant_id, ARRAY[NEW.started_by], v_kind, NEW.goal,
                             format('/orgs/%s/objectives/%s/%s', NEW.tenant_id, NEW.workspace_id, NEW.id));
    END IF;
    RETURN NULL;
END
$$;
REVOKE ALL ON FUNCTION objectives_notify() FROM PUBLIC;
CREATE TRIGGER objectives_notify AFTER UPDATE OF status ON objectives
    FOR EACH ROW EXECUTE FUNCTION objectives_notify();

CREATE FUNCTION approvals_notify() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    o record;
BEGIN
    SELECT tenant_id, workspace_id, id, goal, started_by INTO o
      FROM objectives WHERE tenant_id = NEW.tenant_id AND id = NEW.objective_id;
    IF FOUND AND o.started_by IS NOT NULL THEN
        PERFORM notify_users(o.tenant_id, ARRAY[o.started_by], 'approval_waiting', o.goal,
                             format('/orgs/%s/objectives/%s/%s', o.tenant_id, o.workspace_id, o.id));
    END IF;
    RETURN NULL;
END
$$;
REVOKE ALL ON FUNCTION approvals_notify() FROM PUBLIC;
CREATE TRIGGER approvals_notify AFTER INSERT ON approvals
    FOR EACH ROW EXECUTE FUNCTION approvals_notify();

CREATE FUNCTION visitor_conversations_notify() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
    IF NEW.status = 'needs_person' AND (TG_OP = 'INSERT' OR OLD.status IS DISTINCT FROM NEW.status) THEN
        PERFORM notify_users(NEW.tenant_id, tenant_owner_ids(NEW.tenant_id), 'visitor_waiting',
                             coalesce(nullif(btrim(NEW.visitor_name), ''), 'Website visitor'),
                             format('/orgs/%s/customer-chat/%s/%s', NEW.tenant_id, NEW.workspace_id, NEW.id));
    END IF;
    RETURN NULL;
END
$$;
REVOKE ALL ON FUNCTION visitor_conversations_notify() FROM PUBLIC;
CREATE TRIGGER visitor_conversations_notify AFTER INSERT OR UPDATE OF status ON visitor_conversations
    FOR EACH ROW EXECUTE FUNCTION visitor_conversations_notify();

-- Email for notifications still unread after two minutes (one email each,
-- the usual alert template); people who switched email off are skipped.
-- Old notifications (90 days) are removed. Run by the worker.
CREATE FUNCTION email_notifications(p_base_url text)
    RETURNS integer
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    n integer;
BEGIN
    DELETE FROM notifications WHERE created_at < now() - interval '90 days';
    WITH due AS (
        SELECT nt.id FROM notifications nt
         WHERE nt.emailed_at IS NULL AND nt.read_at IS NULL
           AND nt.created_at < now() - interval '2 minutes'
         ORDER BY nt.created_at LIMIT 200
           FOR UPDATE SKIP LOCKED
    ), marked AS (
        UPDATE notifications nt SET emailed_at = now() FROM due WHERE nt.id = due.id
        RETURNING nt.*
    ), sent AS (
        INSERT INTO system_email_outbox (id, user_id, template_key, template_version, locale, to_email, payload)
        SELECT gen_random_uuid(), u.id, 'alert', tpl.version, tpl.locale, u.email,
               jsonb_build_object(
                   'tenant_name', m.tenant_name,
                   'link', rtrim(p_base_url, '/') || m.link,
                   'alert_text', CASE WHEN tpl.locale = 'bn-BD' THEN
                       CASE m.kind WHEN 'plan_ready' THEN 'পরিকল্পনা তৈরি, আপনার নিশ্চিতকরণের অপেক্ষায়: '
                                   WHEN 'goal_done' THEN 'লক্ষ্য শেষ হয়েছে: '
                                   WHEN 'goal_failed' THEN 'লক্ষ্য সম্পূর্ণ করা যায়নি: '
                                   WHEN 'approval_waiting' THEN 'একটি ধাপ আপনার অনুমোদনের অপেক্ষায়: '
                                   ELSE 'একজন ওয়েবসাইট ভিজিটর মানুষের অপেক্ষায়: ' END
                   ELSE
                       CASE m.kind WHEN 'plan_ready' THEN 'A plan is ready for you to confirm: '
                                   WHEN 'goal_done' THEN 'Goal finished: '
                                   WHEN 'goal_failed' THEN 'Goal could not be finished: '
                                   WHEN 'approval_waiting' THEN 'A step is waiting for your approval: '
                                   ELSE 'A website visitor is waiting for a person: ' END
                   END || m.title)
          FROM marked m
          JOIN users u ON u.id = m.user_id AND u.status = 'active'
                      AND u.email_verified_at IS NOT NULL AND u.notify_email
          CROSS JOIN LATERAL (
              SELECT e.locale, max(e.version) AS version FROM email_templates e
               WHERE e.key = 'alert' AND e.locale IN (u.locale, 'en')
               GROUP BY e.locale
               ORDER BY (e.locale = u.locale) DESC
               LIMIT 1) tpl
        RETURNING 1
    )
    SELECT count(*) INTO n FROM sent;
    RETURN n;
END
$$;
REVOKE ALL ON FUNCTION email_notifications(text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION email_notifications(text) TO dhabok_app;

-- The signed-in person's email choice.
CREATE FUNCTION my_notify_email() RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT notify_email FROM users WHERE id = app_user_id();
$$;
CREATE FUNCTION set_my_notify_email(p_on boolean) RETURNS boolean
    LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    UPDATE users SET notify_email = p_on WHERE id = app_user_id() RETURNING notify_email;
$$;
REVOKE ALL ON FUNCTION my_notify_email() FROM PUBLIC;
REVOKE ALL ON FUNCTION set_my_notify_email(boolean) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION my_notify_email() TO dhabok_app;
GRANT EXECUTE ON FUNCTION set_my_notify_email(boolean) TO dhabok_app;
