-- Phase 2, slice 3, part C: settings managed in the Admin Portal.
--
-- 1. `platform_settings`: one row per setting group (`site`, `email`). Plain
--    values are JSON; a secret (the SMTP password) is sealed with the master
--    key (AES-256-GCM) in `secret_sealed` and is never stored in clear.
--    The customer app and the email worker (`dhabok_app`) may only read it;
--    only the admin module (`dhabok_admin`) changes it.
-- 2. Email templates become editable: staff publish new versions (rows are
--    never changed or removed, so every email sent can still be traced to
--    the exact text it used).
-- 3. The site name becomes a placeholder, `{{site_name}}`, in a new version
--    of each template, so renaming the site renames it in emails too.
--
-- Additive only.

CREATE TABLE platform_settings (
    key           text PRIMARY KEY,
    value         jsonb NOT NULL DEFAULT '{}'::jsonb,
    secret_sealed bytea,
    updated_at    timestamptz NOT NULL DEFAULT now(),
    updated_by    uuid REFERENCES users (id) ON DELETE SET NULL
);

GRANT SELECT ON platform_settings TO dhabok_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON platform_settings TO dhabok_admin;

-- Who published a template version (NULL for versions from migrations).
-- No foreign key: rows never change (below), so "ON DELETE SET NULL" could
-- never run; the platform audit log has the full record anyway.
ALTER TABLE email_templates ADD COLUMN published_by uuid;

-- Published versions never change.
CREATE TRIGGER email_templates_append_only BEFORE UPDATE OR DELETE ON email_templates
    FOR EACH ROW EXECUTE FUNCTION reject_change();

GRANT SELECT, INSERT ON email_templates TO dhabok_admin;

INSERT INTO email_templates (key, locale, version, subject, body_text, body_html)
SELECT t.key, t.locale, t.version + 1,
       replace(t.subject, 'Dhabok AI', '{{site_name}}'),
       replace(t.body_text, 'Dhabok AI', '{{site_name}}'),
       replace(t.body_html, 'Dhabok AI', '{{site_name}}')
  FROM email_templates t
 WHERE t.version = (SELECT max(x.version) FROM email_templates x
                     WHERE x.key = t.key AND x.locale = t.locale)
   AND (t.subject || t.body_text || t.body_html) LIKE '%Dhabok AI%';
