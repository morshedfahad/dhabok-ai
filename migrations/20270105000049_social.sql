-- Social media, step A: an organization connects its Facebook Pages and
-- Instagram business accounts (more platforms later), writes posts (by hand
-- or with AI), and publishes them on time. Posts wait for approval unless
-- the account is switched to post automatically. Comments are read back and
-- can be answered; likes, comments and shares are kept per post.
--
-- 1. Meta (and later LinkedIn, X, TikTok) OAuth apps, entered by staff.
-- 2. The `social` module and its permissions.
-- 3. `social_accounts`: connected accounts; tokens sealed per account.
-- 4. `social_media`: pictures for posts (stored privately; Meta fetches
--    them through a short-lived signed address).
-- 5. `social_posts`: one post per account, with status and results.
-- 6. `social_comments`: comments read back, and replies.
-- 7. Notifications: a post waits for approval, or failed.
-- 8. Worker functions: claim due posts, record outcomes, sync results.
--
-- Additive only.

-- 1.
ALTER TABLE oauth_clients DROP CONSTRAINT oauth_clients_provider_check;
ALTER TABLE oauth_clients ADD CONSTRAINT oauth_clients_provider_check
    CHECK (provider IN ('google', 'meta', 'linkedin', 'x', 'tiktok'));

-- 2.
INSERT INTO modules (key, name, description, shipped, sort_order) VALUES
    ('social',
     '{"en": "Social media", "bn-BD": "সোশ্যাল মিডিয়া"}',
     '{"en": "Connect Facebook and Instagram, write posts with AI, schedule them, approve them, and answer comments.", "bn-BD": "ফেসবুক ও ইনস্টাগ্রাম যুক্ত করুন, এআই দিয়ে পোস্ট লিখুন, সময় ঠিক করুন, অনুমোদন দিন আর মন্তব্যের উত্তর দিন।"}',
     true, 10);

INSERT INTO permissions (key) VALUES ('social.read'), ('social.post'), ('social.publish');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('tenant_owner', 'social.read'), ('tenant_owner', 'social.post'), ('tenant_owner', 'social.publish'),
    ('workspace_admin', 'social.read'), ('workspace_admin', 'social.post'), ('workspace_admin', 'social.publish'),
    ('team_manager', 'social.read'), ('team_manager', 'social.post'),
    ('member', 'social.read'), ('member', 'social.post'),
    ('auditor', 'social.read');

-- 3.
CREATE TABLE social_accounts (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    platform      text NOT NULL CHECK (platform IN ('facebook', 'instagram', 'linkedin', 'x', 'youtube', 'tiktok')),
    external_id   text NOT NULL CHECK (char_length(external_id) BETWEEN 1 AND 200),
    name          text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 200),
    token_sealed  bytea NOT NULL,
    -- `ok`, or `reconnect` after the platform refused the token.
    status        text NOT NULL DEFAULT 'ok' CHECK (status IN ('ok', 'reconnect')),
    -- Posts and replies go out without approval.
    auto_post     boolean NOT NULL DEFAULT false,
    connected_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, platform, external_id)
);
ALTER TABLE social_accounts ENABLE ROW LEVEL SECURITY;
ALTER TABLE social_accounts FORCE ROW LEVEL SECURITY;
CREATE POLICY social_accounts_tenant ON social_accounts TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON social_accounts TO dhabok_app;

-- 4.
CREATE TABLE social_media (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    storage_key   text NOT NULL UNIQUE,
    content_type  text NOT NULL CHECK (content_type IN ('image/jpeg', 'image/png')),
    bytes         integer NOT NULL CHECK (bytes > 0 AND bytes <= 8388608),
    -- `upload` or `ai` (drawn by a picture model).
    source        text NOT NULL DEFAULT 'upload' CHECK (source IN ('upload', 'ai')),
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE social_media ENABLE ROW LEVEL SECURITY;
ALTER TABLE social_media FORCE ROW LEVEL SECURITY;
CREATE POLICY social_media_tenant ON social_media TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON social_media TO dhabok_app;

-- 5.
CREATE TABLE social_posts (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    account_id    uuid NOT NULL REFERENCES social_accounts (id) ON DELETE CASCADE,
    body          text NOT NULL CHECK (char_length(body) <= 63206),
    media_id      uuid REFERENCES social_media (id),
    -- pending: waits for approval · approved: goes out at scheduled_at (or
    -- now) · publishing: the worker has it · published · failed · declined
    -- · cancelled.
    status        text NOT NULL CHECK (status IN ('pending', 'approved', 'publishing', 'published',
                                                  'failed', 'declined', 'cancelled')),
    scheduled_at  timestamptz,
    -- `person`, `ai` (written with AI) or `kotha` (asked of Kotha ko).
    source        text NOT NULL DEFAULT 'person' CHECK (source IN ('person', 'ai', 'kotha')),
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    decided_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    decided_at    timestamptz,
    attempts      integer NOT NULL DEFAULT 0,
    lease_until   timestamptz,
    published_at  timestamptz,
    external_id   text,
    external_url  text,
    error_code    text CHECK (char_length(error_code) <= 64),
    likes         bigint NOT NULL DEFAULT 0,
    comments      bigint NOT NULL DEFAULT 0,
    shares        bigint NOT NULL DEFAULT 0,
    metrics_at    timestamptz,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX social_posts_tenant ON social_posts (tenant_id, coalesce(scheduled_at, created_at) DESC);
CREATE INDEX social_posts_due ON social_posts (scheduled_at) WHERE status IN ('approved', 'publishing');
ALTER TABLE social_posts ENABLE ROW LEVEL SECURITY;
ALTER TABLE social_posts FORCE ROW LEVEL SECURITY;
CREATE POLICY social_posts_tenant ON social_posts TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON social_posts TO dhabok_app;

-- 6.
CREATE TABLE social_comments (
    id                 uuid PRIMARY KEY,
    tenant_id          uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    post_id            uuid NOT NULL REFERENCES social_posts (id) ON DELETE CASCADE,
    external_id        text NOT NULL CHECK (char_length(external_id) <= 200),
    author             text NOT NULL DEFAULT '' CHECK (char_length(author) <= 200),
    body               text NOT NULL CHECK (char_length(body) <= 8000),
    posted_at          text CHECK (char_length(posted_at) <= 40),
    -- none · pending (waits for approval) · sent · failed · declined.
    reply_status       text NOT NULL DEFAULT 'none' CHECK (reply_status IN ('none', 'pending', 'sent', 'failed', 'declined')),
    reply_body         text CHECK (char_length(reply_body) <= 8000),
    reply_external_id  text,
    reply_error        text CHECK (char_length(reply_error) <= 64),
    replied_by         uuid REFERENCES users (id) ON DELETE SET NULL,
    replied_at         timestamptz,
    created_at         timestamptz NOT NULL DEFAULT now(),
    UNIQUE (post_id, external_id)
);
CREATE INDEX social_comments_tenant ON social_comments (tenant_id, created_at DESC);
ALTER TABLE social_comments ENABLE ROW LEVEL SECURITY;
ALTER TABLE social_comments FORCE ROW LEVEL SECURITY;
CREATE POLICY social_comments_tenant ON social_comments TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON social_comments TO dhabok_app;

-- 7.
ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check;
ALTER TABLE notifications ADD CONSTRAINT notifications_kind_check
    CHECK (kind IN ('plan_ready', 'goal_done', 'goal_failed', 'approval_waiting',
                    'visitor_waiting', 'price_alert', 'post_waiting', 'post_failed'));

CREATE FUNCTION social_posts_notify() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
    IF NEW.status = 'pending' AND (TG_OP = 'INSERT' OR OLD.status IS DISTINCT FROM 'pending') THEN
        PERFORM notify_users(NEW.tenant_id, tenant_owner_ids(NEW.tenant_id), 'post_waiting',
                             left(NEW.body, 120), format('/orgs/%s/social?tab=approvals', NEW.tenant_id));
    ELSIF NEW.status = 'failed' AND TG_OP = 'UPDATE' AND OLD.status IS DISTINCT FROM 'failed' THEN
        PERFORM notify_users(NEW.tenant_id,
                             array(SELECT DISTINCT u FROM unnest(tenant_owner_ids(NEW.tenant_id) || NEW.created_by) u),
                             'post_failed', left(NEW.body, 120),
                             format('/orgs/%s/social?tab=posts', NEW.tenant_id));
    END IF;
    RETURN NEW;
END
$$;
REVOKE ALL ON FUNCTION social_posts_notify() FROM PUBLIC;
CREATE TRIGGER social_posts_notify AFTER INSERT OR UPDATE OF status ON social_posts
    FOR EACH ROW EXECUTE FUNCTION social_posts_notify();

CREATE OR REPLACE FUNCTION email_notifications(p_base_url text)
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
                                   WHEN 'price_alert' THEN 'দামের সতর্কবার্তা: '
                                   WHEN 'post_waiting' THEN 'একটি পোস্ট আপনার অনুমোদনের অপেক্ষায়: '
                                   WHEN 'post_failed' THEN 'পোস্ট প্রকাশ করা যায়নি: '
                                   ELSE 'একজন ওয়েবসাইট ভিজিটর মানুষের অপেক্ষায়: ' END
                   ELSE
                       CASE m.kind WHEN 'plan_ready' THEN 'A plan is ready for you to confirm: '
                                   WHEN 'goal_done' THEN 'Goal finished: '
                                   WHEN 'goal_failed' THEN 'Goal could not be finished: '
                                   WHEN 'approval_waiting' THEN 'A step is waiting for your approval: '
                                   WHEN 'price_alert' THEN 'Price alert: '
                                   WHEN 'post_waiting' THEN 'A post is waiting for your approval: '
                                   WHEN 'post_failed' THEN 'A post could not be published: '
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

-- 8. The worker publishes due posts. It claims one at a time with a lease
-- (a crash lets another try after it ends), at most 3 tries.
CREATE FUNCTION claim_social_post(p_lease_seconds integer)
    RETURNS TABLE (post_id uuid, tenant_id uuid, account_id uuid, platform text, external_account text,
                   token_sealed bytea, body text, media_id uuid, attempts integer)
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    v_id uuid;
BEGIN
    SELECT p.id INTO v_id FROM social_posts p
      JOIN social_accounts a ON a.id = p.account_id AND a.status = 'ok'
     WHERE (p.status = 'approved' OR (p.status = 'publishing' AND p.lease_until < now()))
       AND coalesce(p.scheduled_at, p.decided_at, p.created_at) <= now()
       AND p.attempts < 3
     ORDER BY coalesce(p.scheduled_at, p.decided_at, p.created_at)
     LIMIT 1
       FOR UPDATE OF p SKIP LOCKED;
    IF v_id IS NULL THEN
        RETURN;
    END IF;
    UPDATE social_posts SET status = 'publishing', attempts = social_posts.attempts + 1,
           lease_until = now() + make_interval(secs => p_lease_seconds), updated_at = now()
     WHERE id = v_id;
    RETURN QUERY
    SELECT p.id, p.tenant_id, a.id, a.platform, a.external_id, a.token_sealed, p.body, p.media_id, p.attempts
      FROM social_posts p JOIN social_accounts a ON a.id = p.account_id
     WHERE p.id = v_id;
END
$$;
REVOKE ALL ON FUNCTION claim_social_post(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION claim_social_post(integer) TO dhabok_app;

-- The outcome: published (with its id and address), retry later, or failed.
-- `p_reconnect` marks the account as needing to be connected again.
CREATE FUNCTION finish_social_post(p_post uuid, p_outcome text, p_external_id text,
                                   p_url text, p_error text, p_reconnect boolean)
    RETURNS void
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
    IF p_outcome NOT IN ('published', 'retry', 'failed') THEN
        RAISE EXCEPTION 'bad outcome';
    END IF;
    UPDATE social_posts p
       SET status = CASE WHEN p_outcome = 'retry' AND p.attempts < 3 THEN 'approved'
                         WHEN p_outcome = 'published' THEN 'published' ELSE 'failed' END,
           scheduled_at = CASE WHEN p_outcome = 'retry' THEN now() + interval '5 minutes' ELSE p.scheduled_at END,
           published_at = CASE WHEN p_outcome = 'published' THEN now() END,
           external_id = left(p_external_id, 200), external_url = left(p_url, 500),
           error_code = CASE WHEN p_outcome = 'published' THEN NULL ELSE left(p_error, 64) END,
           lease_until = NULL, updated_at = now()
     WHERE p.id = p_post AND p.status = 'publishing';
    IF p_reconnect THEN
        UPDATE social_accounts SET status = 'reconnect', updated_at = now()
         WHERE id = (SELECT account_id FROM social_posts WHERE id = p_post);
    END IF;
END
$$;
REVOKE ALL ON FUNCTION finish_social_post(uuid, text, text, text, text, boolean) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION finish_social_post(uuid, text, text, text, text, boolean) TO dhabok_app;

-- A post's picture, for the signed public address (no session there).
CREATE FUNCTION social_media_object(p_media uuid)
    RETURNS TABLE (tenant_id uuid, content_type text)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT tenant_id, content_type FROM social_media WHERE id = p_media;
$$;
REVOKE ALL ON FUNCTION social_media_object(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION social_media_object(uuid) TO dhabok_app;

-- Posts published in the last 30 days whose results are older than 15
-- minutes, for the worker to refresh (oldest first).
CREATE FUNCTION social_posts_to_sync(p_limit integer)
    RETURNS TABLE (post_id uuid, tenant_id uuid, platform text, external_id text, token_sealed bytea, account_id uuid,
                   account_external text)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT p.id, p.tenant_id, a.platform, p.external_id, a.token_sealed, a.id, a.external_id
      FROM social_posts p JOIN social_accounts a ON a.id = p.account_id AND a.status = 'ok'
     WHERE p.status = 'published' AND p.external_id IS NOT NULL
       AND p.published_at > now() - interval '30 days'
       AND (p.metrics_at IS NULL OR p.metrics_at < now() - interval '15 minutes')
     ORDER BY p.metrics_at NULLS FIRST
     LIMIT least(p_limit, 100);
$$;
REVOKE ALL ON FUNCTION social_posts_to_sync(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION social_posts_to_sync(integer) TO dhabok_app;

CREATE FUNCTION store_social_results(p_post uuid, p_likes bigint, p_comments bigint, p_shares bigint,
                                     p_new jsonb)
    RETURNS integer
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    v_tenant uuid;
    n integer;
BEGIN
    UPDATE social_posts SET likes = greatest(p_likes, 0), comments = greatest(p_comments, 0),
           shares = greatest(p_shares, 0), metrics_at = now()
     WHERE id = p_post RETURNING tenant_id INTO v_tenant;
    IF v_tenant IS NULL THEN
        RETURN 0;
    END IF;
    WITH ins AS (
        INSERT INTO social_comments (id, tenant_id, post_id, external_id, author, body, posted_at)
        SELECT gen_random_uuid(), v_tenant, p_post, left(c->>'external_id', 200),
               left(coalesce(c->>'author', ''), 200), left(c->>'text', 8000), left(c->>'posted_at', 40)
          FROM jsonb_array_elements(coalesce(p_new, '[]')) c
         WHERE c->>'external_id' IS NOT NULL AND c->>'text' IS NOT NULL
        ON CONFLICT (post_id, external_id) DO NOTHING
        RETURNING 1)
    SELECT count(*) INTO n FROM ins;
    RETURN n;
END
$$;
REVOKE ALL ON FUNCTION store_social_results(uuid, bigint, bigint, bigint, jsonb) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION store_social_results(uuid, bigint, bigint, bigint, jsonb) TO dhabok_app;

-- Accounts whose token was refused while syncing.
CREATE FUNCTION social_account_reconnect(p_account uuid)
    RETURNS void
    LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    UPDATE social_accounts SET status = 'reconnect', updated_at = now() WHERE id = p_account;
$$;
REVOKE ALL ON FUNCTION social_account_reconnect(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION social_account_reconnect(uuid) TO dhabok_app;

-- Usage of the new kinds.
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_purpose_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_purpose_check
    CHECK (purpose IN ('test', 'agent', 'knowledge', 'workflow', 'planner', 'task', 'widget',
                       'voice', 'assistant', 'image', 'social'));
ALTER TABLE ai_usage DROP CONSTRAINT ai_usage_tenant_check;
ALTER TABLE ai_usage ADD CONSTRAINT ai_usage_tenant_check
    CHECK ((purpose IN ('agent', 'knowledge', 'workflow', 'planner', 'task', 'widget', 'voice',
                        'assistant', 'image', 'social')) = (tenant_id IS NOT NULL));
