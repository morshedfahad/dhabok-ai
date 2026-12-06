-- Roadmap step 9, part B: monitoring for platform staff.
--
-- 1. Permissions `admin.monitoring.read` (owners, admins, billing, security,
--    support) and `admin.monitoring.manage` (owners, admins).
-- 2. Staff read run and tool data across organizations (metadata only;
--    chat messages stay unreadable to staff).
-- 3. Platform alert rules, one per kind: failed model calls in an hour,
--    tool errors in an hour, AI provider cost in 24 hours (USD). Alerts that
--    fired are kept in `platform_alert_events`.
-- 4. `fire_platform_alerts()`: the worker's check. It records each alert and
--    emails active staff with `admin.monitoring.read`, at most once an hour
--    (per-hour kinds) or once a day (cost).
-- 5. Email template `platform_alert` (English and Bangla); staff can edit it.
--
-- Additive only.

-- 1.
INSERT INTO permissions (key, scope) VALUES
    ('admin.monitoring.read', 'platform'),
    ('admin.monitoring.manage', 'platform');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('platform_owner', 'admin.monitoring.read'), ('platform_owner', 'admin.monitoring.manage'),
    ('platform_admin', 'admin.monitoring.read'), ('platform_admin', 'admin.monitoring.manage'),
    ('billing_admin', 'admin.monitoring.read'),
    ('security_admin', 'admin.monitoring.read'),
    ('support_operator', 'admin.monitoring.read');

-- 2.
CREATE POLICY workflow_runs_platform_read ON workflow_runs FOR SELECT TO dhabok_admin USING (true);
CREATE POLICY tool_calls_platform_read ON tool_calls FOR SELECT TO dhabok_admin USING (true);
GRANT SELECT (id, tenant_id, workspace_id, workflow_id, status, error_code, created_at,
              started_at, finished_at) ON workflow_runs TO dhabok_admin;
GRANT SELECT (id, tenant_id, tool_key, source, status, error_code, http_status, latency_ms,
              created_at) ON tool_calls TO dhabok_admin;

-- 3.
CREATE TABLE platform_alert_rules (
    kind          text PRIMARY KEY
                  CHECK (kind IN ('model_errors_per_hour', 'tool_errors_per_hour', 'cost_per_day')),
    threshold     numeric(20, 4) NOT NULL CHECK (threshold > 0 AND threshold <= 1000000000),
    enabled       boolean NOT NULL DEFAULT true,
    last_fired_at timestamptz,
    updated_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at    timestamptz NOT NULL DEFAULT now()
);
GRANT SELECT, INSERT, UPDATE (threshold, enabled, updated_by, updated_at) ON platform_alert_rules
    TO dhabok_admin;

CREATE TABLE platform_alert_events (
    id         uuid PRIMARY KEY,
    kind       text NOT NULL,
    value      numeric(20, 4) NOT NULL,
    threshold  numeric(20, 4) NOT NULL,
    recipients integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX platform_alert_events_created ON platform_alert_events (created_at DESC);
GRANT SELECT ON platform_alert_events TO dhabok_admin;

-- 4. Returns how many alerts fired. `p_admin_url` is the Admin Portal's
-- address, for the link in the email.
CREATE FUNCTION fire_platform_alerts(p_admin_url text)
    RETURNS integer
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    r       record;
    v_value numeric;
    v_sent  integer;
    v_fired integer := 0;
BEGIN
    FOR r IN
        SELECT a.kind, a.threshold FROM platform_alert_rules a
         WHERE a.enabled
           AND (a.last_fired_at IS NULL
                OR a.last_fired_at < now() - CASE a.kind WHEN 'cost_per_day' THEN interval '1 day'
                                                         ELSE interval '1 hour' END)
         ORDER BY a.kind
           FOR UPDATE OF a SKIP LOCKED
    LOOP
        IF r.kind = 'model_errors_per_hour' THEN
            SELECT count(*) INTO v_value FROM ai_usage u
             WHERE u.status = 'error' AND u.purpose <> 'test'
               AND u.created_at > now() - interval '1 hour';
        ELSIF r.kind = 'tool_errors_per_hour' THEN
            SELECT count(*) INTO v_value FROM tool_calls c
             WHERE c.status = 'error' AND c.created_at > now() - interval '1 hour';
        ELSE
            SELECT coalesce(sum(u.cost_usd), 0) INTO v_value FROM ai_usage u
             WHERE u.created_at > now() - interval '1 day';
        END IF;
        CONTINUE WHEN v_value < r.threshold;

        INSERT INTO system_email_outbox (id, user_id, template_key, template_version, locale, to_email, payload)
        SELECT gen_random_uuid(), u.id, 'platform_alert', tpl.version, tpl.locale, u.email,
               jsonb_build_object(
                   'link', rtrim(p_admin_url, '/') || '/monitoring',
                   'alert_text', CASE
                       WHEN tpl.locale = 'bn-BD' THEN CASE r.kind
                           WHEN 'model_errors_per_hour' THEN format('গত এক ঘণ্টায় %s টি মডেল কল ব্যর্থ হয়েছে (সীমা %s)।', trim_scale(round(v_value, 4)), trim_scale(r.threshold))
                           WHEN 'tool_errors_per_hour' THEN format('গত এক ঘণ্টায় %s টি টুল কলে ত্রুটি হয়েছে (সীমা %s)।', trim_scale(round(v_value, 4)), trim_scale(r.threshold))
                           ELSE format('গত ২৪ ঘণ্টায় AI খরচ %s USD (সীমা %s USD)।', trim_scale(round(v_value, 4)), trim_scale(r.threshold)) END
                       ELSE CASE r.kind
                           WHEN 'model_errors_per_hour' THEN format('%s model calls failed in the last hour (limit %s).', trim_scale(round(v_value, 4)), trim_scale(r.threshold))
                           WHEN 'tool_errors_per_hour' THEN format('%s tool calls failed in the last hour (limit %s).', trim_scale(round(v_value, 4)), trim_scale(r.threshold))
                           ELSE format('AI provider cost was %s USD in the last 24 hours (limit %s USD).', trim_scale(round(v_value, 4)), trim_scale(r.threshold)) END
                   END)
          FROM users u
          CROSS JOIN LATERAL (
              SELECT e.locale, max(e.version) AS version FROM email_templates e
               WHERE e.key = 'platform_alert' AND e.locale IN (u.locale, 'en')
               GROUP BY e.locale
               ORDER BY (e.locale = u.locale) DESC
               LIMIT 1) tpl
         WHERE u.status = 'active' AND u.email_verified_at IS NOT NULL
           AND EXISTS (SELECT 1 FROM platform_role_bindings b
                         JOIN role_permissions rp ON rp.role_key = b.role_key
                        WHERE b.user_id = u.id AND rp.permission_key = 'admin.monitoring.read');
        GET DIAGNOSTICS v_sent = ROW_COUNT;

        INSERT INTO platform_alert_events (id, kind, value, threshold, recipients)
        VALUES (gen_random_uuid(), r.kind, round(v_value, 4), r.threshold, v_sent);
        UPDATE platform_alert_rules SET last_fired_at = now() WHERE kind = r.kind;
        v_fired := v_fired + 1;
    END LOOP;
    RETURN v_fired;
END
$$;
REVOKE ALL ON FUNCTION fire_platform_alerts(text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION fire_platform_alerts(text) TO dhabok_app;

-- 5.
INSERT INTO email_templates (key, locale, version, subject, body_text, body_html) VALUES
('platform_alert', 'en', 1,
 'Platform alert on {{site_name}}',
 E'Hi,\n\n{{alert_text}}\n\nSee the details in the Admin Portal:\n\n{{link}}\n\nYou get this email because you can see platform monitoring. Alerts are changed in Admin → Monitoring.\n\n{{site_name}}',
 '<p>Hi,</p><p><strong>{{alert_text}}</strong></p><p><a href="{{link}}">See the details in the Admin Portal</a></p><p>You get this email because you can see platform monitoring. Alerts are changed in Admin → Monitoring.</p><p>{{site_name}}</p>'),
('platform_alert', 'bn-BD', 1,
 '{{site_name}}-এ প্ল্যাটফর্ম সতর্কবার্তা',
 E'শুভেচ্ছা,\n\n{{alert_text}}\n\nঅ্যাডমিন পোর্টালে বিস্তারিত দেখুন:\n\n{{link}}\n\nআপনি প্ল্যাটফর্ম মনিটরিং দেখতে পারেন বলে এই ইমেইল পাচ্ছেন। সতর্কবার্তা বদলানো যায় অ্যাডমিন → মনিটরিং-এ।\n\n{{site_name}}',
 '<p>শুভেচ্ছা,</p><p><strong>{{alert_text}}</strong></p><p><a href="{{link}}">অ্যাডমিন পোর্টালে বিস্তারিত দেখুন</a></p><p>আপনি প্ল্যাটফর্ম মনিটরিং দেখতে পারেন বলে এই ইমেইল পাচ্ছেন। সতর্কবার্তা বদলানো যায় অ্যাডমিন → মনিটরিং-এ।</p><p>{{site_name}}</p>');
