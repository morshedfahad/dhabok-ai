-- Roadmap step 9, part A: monitoring for organizations.
--
-- 1. Each model call (`ai_usage`) records what it belonged to: the agent,
--    and the chat reply or workflow run (`source_id`). Runs can then show
--    their cost and credits.
-- 2. Permissions `monitoring.read` (organization owners, workspace admins,
--    auditors; like `billing.read`) and `alert.manage` (owners).
-- 3. Alert rules, one per kind per organization: too many failed runs in an
--    hour, too many credits used in a day, a low balance. Alerts that fired
--    are kept in `alert_events`.
-- 4. `fire_alerts()`: the worker's check, across organizations with the
--    monitoring module. It records each alert and queues an email to the
--    organization's owners, at most once an hour (failures) or once a day.
-- 5. Email template `alert` (English and Bangla); staff can edit it.
-- 6. The monitoring module is shipped.
--
-- Additive only. Message text is never shown in monitoring: chat stays
-- private to its author (the existing row-level security).

-- 1.
ALTER TABLE ai_usage ADD COLUMN agent_id uuid;
ALTER TABLE ai_usage ADD COLUMN source_id uuid;
CREATE INDEX ai_usage_source ON ai_usage (tenant_id, source_id) WHERE source_id IS NOT NULL;
CREATE INDEX credit_entries_usage ON credit_entries (usage_id) WHERE usage_id IS NOT NULL;
CREATE INDEX tool_calls_source ON tool_calls (tenant_id, source_id);
CREATE INDEX workflow_runs_tenant_created ON workflow_runs (tenant_id, created_at DESC);

-- 2.
INSERT INTO permissions (key) VALUES ('monitoring.read'), ('alert.manage');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('tenant_owner', 'monitoring.read'),
    ('workspace_admin', 'monitoring.read'),
    ('auditor', 'monitoring.read'),
    ('tenant_owner', 'alert.manage');

-- 3.
CREATE TABLE alert_rules (
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    kind          text NOT NULL CHECK (kind IN ('failures_per_hour', 'credits_per_day', 'low_balance')),
    threshold     numeric(20, 4) NOT NULL CHECK (threshold > 0 AND threshold <= 1000000000),
    enabled       boolean NOT NULL DEFAULT true,
    last_fired_at timestamptz,
    updated_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, kind)
);
ALTER TABLE alert_rules ENABLE ROW LEVEL SECURITY;
ALTER TABLE alert_rules FORCE ROW LEVEL SECURITY;
CREATE POLICY alert_rules_tenant_isolation ON alert_rules TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE (threshold, enabled, updated_by, updated_at) ON alert_rules TO dhabok_app;

CREATE TABLE alert_events (
    id         uuid PRIMARY KEY,
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    kind       text NOT NULL,
    value      numeric(20, 4) NOT NULL,
    threshold  numeric(20, 4) NOT NULL,
    recipients integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX alert_events_tenant ON alert_events (tenant_id, created_at DESC);
ALTER TABLE alert_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE alert_events FORCE ROW LEVEL SECURITY;
CREATE POLICY alert_events_tenant_isolation ON alert_events TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT ON alert_events TO dhabok_app;

-- 4. Returns how many alerts fired. `p_base_url` is the site address, for
-- the link in the email.
CREATE FUNCTION fire_alerts(p_base_url text)
    RETURNS integer
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    r       record;
    v_value numeric;
    v_hit   boolean;
    v_event uuid;
    v_sent  integer;
    v_fired integer := 0;
BEGIN
    FOR r IN
        SELECT a.tenant_id, a.kind, a.threshold, t.name AS tenant_name
          FROM alert_rules a
          JOIN tenants t ON t.id = a.tenant_id AND t.status = 'active'
          JOIN tenant_modules m ON m.tenant_id = a.tenant_id AND m.module_key = 'monitoring'
         WHERE a.enabled
           AND (a.last_fired_at IS NULL
                OR a.last_fired_at < now() - CASE a.kind WHEN 'failures_per_hour' THEN interval '1 hour'
                                                         ELSE interval '1 day' END)
         ORDER BY a.tenant_id, a.kind
           FOR UPDATE OF a SKIP LOCKED
    LOOP
        IF r.kind = 'failures_per_hour' THEN
            SELECT (SELECT count(*) FROM ai_usage u
                     WHERE u.tenant_id = r.tenant_id AND u.purpose = 'agent' AND u.status = 'error'
                       AND u.created_at > now() - interval '1 hour')
                 + (SELECT count(*) FROM workflow_runs w
                     WHERE w.tenant_id = r.tenant_id AND w.status = 'failed'
                       AND w.finished_at > now() - interval '1 hour')
              INTO v_value;
            v_hit := v_value >= r.threshold;
        ELSIF r.kind = 'credits_per_day' THEN
            SELECT coalesce(-sum(e.amount), 0) INTO v_value FROM credit_entries e
             WHERE e.tenant_id = r.tenant_id AND e.kind = 'usage'
               AND e.created_at > now() - interval '1 day';
            v_hit := v_value >= r.threshold;
        ELSE
            SELECT coalesce((SELECT c.balance FROM credit_accounts c WHERE c.tenant_id = r.tenant_id), 0)
              INTO v_value;
            v_hit := v_value < r.threshold;
        END IF;
        CONTINUE WHEN NOT v_hit;

        v_event := gen_random_uuid();
        INSERT INTO system_email_outbox (id, user_id, template_key, template_version, locale, to_email, payload)
        SELECT gen_random_uuid(), u.id, 'alert', tpl.version, tpl.locale, u.email,
               jsonb_build_object(
                   'tenant_name', r.tenant_name,
                   'link', rtrim(p_base_url, '/') || '/orgs/' || r.tenant_id || '/monitoring',
                   'alert_text', CASE
                       WHEN tpl.locale = 'bn-BD' THEN CASE r.kind
                           WHEN 'failures_per_hour' THEN format('গত এক ঘণ্টায় %s টি রান ব্যর্থ হয়েছে (সীমা %s)।', trim_scale(v_value), trim_scale(r.threshold))
                           WHEN 'credits_per_day' THEN format('গত ২৪ ঘণ্টায় %s ক্রেডিট খরচ হয়েছে (সীমা %s)।', trim_scale(v_value), trim_scale(r.threshold))
                           ELSE format('ক্রেডিট ব্যালান্স %s, যা %s-এর কম।', trim_scale(v_value), trim_scale(r.threshold)) END
                       ELSE CASE r.kind
                           WHEN 'failures_per_hour' THEN format('%s runs failed in the last hour (limit %s).', trim_scale(v_value), trim_scale(r.threshold))
                           WHEN 'credits_per_day' THEN format('%s credits were used in the last 24 hours (limit %s).', trim_scale(v_value), trim_scale(r.threshold))
                           ELSE format('The credit balance is %s, below %s.', trim_scale(v_value), trim_scale(r.threshold)) END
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
        GET DIAGNOSTICS v_sent = ROW_COUNT;

        INSERT INTO alert_events (id, tenant_id, kind, value, threshold, recipients)
        VALUES (v_event, r.tenant_id, r.kind, v_value, r.threshold, v_sent);
        UPDATE alert_rules SET last_fired_at = now() WHERE tenant_id = r.tenant_id AND kind = r.kind;
        v_fired := v_fired + 1;
    END LOOP;
    RETURN v_fired;
END
$$;
REVOKE ALL ON FUNCTION fire_alerts(text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION fire_alerts(text) TO dhabok_app;

-- 5.
INSERT INTO email_templates (key, locale, version, subject, body_text, body_html) VALUES
('alert', 'en', 1,
 'Alert for {{tenant_name}} on {{site_name}}',
 E'Hi,\n\n{{alert_text}}\n\nSee the details in Monitoring:\n\n{{link}}\n\nYou get this email because you own {{tenant_name}}. Organization owners can change alerts in Monitoring.\n\n{{site_name}}',
 '<p>Hi,</p><p><strong>{{alert_text}}</strong></p><p><a href="{{link}}">See the details in Monitoring</a></p><p>You get this email because you own {{tenant_name}}. Organization owners can change alerts in Monitoring.</p><p>{{site_name}}</p>'),
('alert', 'bn-BD', 1,
 '{{site_name}}-এ {{tenant_name}}-এর সতর্কবার্তা',
 E'শুভেচ্ছা,\n\n{{alert_text}}\n\nমনিটরিং-এ বিস্তারিত দেখুন:\n\n{{link}}\n\nআপনি {{tenant_name}}-এর মালিক বলে এই ইমেইল পাচ্ছেন। প্রতিষ্ঠানের মালিকেরা মনিটরিং-এ সতর্কবার্তা বদলাতে পারেন।\n\n{{site_name}}',
 '<p>শুভেচ্ছা,</p><p><strong>{{alert_text}}</strong></p><p><a href="{{link}}">মনিটরিং-এ বিস্তারিত দেখুন</a></p><p>আপনি {{tenant_name}}-এর মালিক বলে এই ইমেইল পাচ্ছেন। প্রতিষ্ঠানের মালিকেরা মনিটরিং-এ সতর্কবার্তা বদলাতে পারেন।</p><p>{{site_name}}</p>');

-- 6.
UPDATE modules SET shipped = true WHERE key = 'monitoring';
