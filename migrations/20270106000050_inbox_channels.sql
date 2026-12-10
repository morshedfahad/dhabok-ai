-- Inbox channels: messages to an organization's Facebook Page, Instagram
-- account or WhatsApp number come into the customer-chat inbox. A chat box
-- (its team member, credit cap) answers them, as on the website; people can
-- take over. Answers go back through an outbox the worker sends.
--
-- Additive only; one constraint on social_accounts is widened.

-- 1. WhatsApp numbers are connected accounts too (messages only, no posts).
ALTER TABLE social_accounts DROP CONSTRAINT social_accounts_platform_check;
ALTER TABLE social_accounts ADD CONSTRAINT social_accounts_platform_check
    CHECK (platform IN ('facebook', 'instagram', 'whatsapp', 'linkedin', 'x', 'youtube', 'tiktok'));

-- Which chat box answers the account's messages (none: they aren't taken in).
ALTER TABLE social_accounts
    ADD COLUMN chat_widget_id uuid REFERENCES chat_widgets (id) ON DELETE SET NULL;

-- 2. Where a conversation came from. Website conversations stay `web`.
ALTER TABLE visitor_conversations
    ADD COLUMN channel text NOT NULL DEFAULT 'web'
        CHECK (channel IN ('web', 'facebook', 'instagram', 'whatsapp')),
    ADD COLUMN social_account_id uuid REFERENCES social_accounts (id) ON DELETE SET NULL,
    -- The person's id on the platform (a phone number on WhatsApp).
    ADD COLUMN external_user text CHECK (char_length(external_user) <= 200),
    ADD CONSTRAINT visitor_conversations_channel_user
        CHECK ((channel = 'web') = (external_user IS NULL));
CREATE UNIQUE INDEX visitor_conversations_external
    ON visitor_conversations (tenant_id, social_account_id, external_user)
    WHERE social_account_id IS NOT NULL;

-- The platform's id of a message that came in, so a repeated delivery is
-- stored once.
ALTER TABLE visitor_messages
    ADD COLUMN external_id text CHECK (char_length(external_id) <= 200);
CREATE UNIQUE INDEX visitor_messages_external
    ON visitor_messages (tenant_id, external_id) WHERE external_id IS NOT NULL;

-- 3. Answers to send back: one row per answer, sent by the worker with a
-- lease, up to 5 tries.
CREATE TABLE channel_outbox (
    id               uuid PRIMARY KEY,
    tenant_id        uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    conversation_id  uuid NOT NULL REFERENCES visitor_conversations (id) ON DELETE CASCADE,
    message_id       uuid NOT NULL UNIQUE REFERENCES visitor_messages (id) ON DELETE CASCADE,
    status           text NOT NULL DEFAULT 'pending'
                     CHECK (status IN ('pending', 'sending', 'sent', 'failed')),
    attempts         integer NOT NULL DEFAULT 0,
    next_attempt_at  timestamptz NOT NULL DEFAULT now(),
    lease_until      timestamptz,
    external_id      text CHECK (char_length(external_id) <= 200),
    error_code       text CHECK (char_length(error_code) <= 64),
    created_at       timestamptz NOT NULL DEFAULT now(),
    sent_at          timestamptz
);
CREATE INDEX channel_outbox_due ON channel_outbox (next_attempt_at) WHERE status IN ('pending', 'sending');
ALTER TABLE channel_outbox ENABLE ROW LEVEL SECURITY;
ALTER TABLE channel_outbox FORCE ROW LEVEL SECURITY;
CREATE POLICY channel_outbox_tenant ON channel_outbox TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON channel_outbox TO dhabok_app;

-- 4. The webhook knows only the platform's account id: which organization
-- and account it belongs to, and which chat box answers.
CREATE FUNCTION channel_account(p_platform text, p_external text)
    RETURNS TABLE (tenant_id uuid, account_id uuid, chat_widget_id uuid)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT a.tenant_id, a.id, a.chat_widget_id
      FROM social_accounts a JOIN tenants t ON t.id = a.tenant_id AND t.status = 'active'
     WHERE a.platform = p_platform AND a.external_id = p_external
     ORDER BY a.created_at
     LIMIT 1;
$$;
REVOKE ALL ON FUNCTION channel_account(text, text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION channel_account(text, text) TO dhabok_app;

-- 5. The worker claims one answer to send.
CREATE FUNCTION claim_channel_message(p_lease_seconds integer)
    RETURNS TABLE (outbox_id uuid, tenant_id uuid, account_id uuid, platform text,
                   external_account text, token_sealed bytea, recipient text, body text,
                   attempts integer)
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    v_id uuid;
BEGIN
    SELECT o.id INTO v_id FROM channel_outbox o
     WHERE (o.status = 'pending' OR (o.status = 'sending' AND o.lease_until < now()))
       AND o.next_attempt_at <= now()
     ORDER BY o.next_attempt_at
     LIMIT 1
       FOR UPDATE SKIP LOCKED;
    IF v_id IS NULL THEN
        RETURN;
    END IF;
    UPDATE channel_outbox SET status = 'sending', attempts = channel_outbox.attempts + 1,
           lease_until = now() + make_interval(secs => p_lease_seconds)
     WHERE id = v_id;
    RETURN QUERY
    SELECT o.id, o.tenant_id, a.id, a.platform, a.external_id, a.token_sealed,
           c.external_user, m.body, o.attempts
      FROM channel_outbox o
      JOIN visitor_conversations c ON c.id = o.conversation_id
      JOIN visitor_messages m ON m.id = o.message_id
      LEFT JOIN social_accounts a ON a.id = c.social_account_id
     WHERE o.id = v_id;
END
$$;
REVOKE ALL ON FUNCTION claim_channel_message(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION claim_channel_message(integer) TO dhabok_app;

-- Sent, try again in a minute (up to 5 tries), or failed. `p_reconnect`
-- marks the account as needing to be connected again.
CREATE FUNCTION finish_channel_message(p_outbox uuid, p_outcome text, p_external_id text,
                                       p_error text, p_reconnect boolean)
    RETURNS void
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
    IF p_outcome NOT IN ('sent', 'retry', 'failed') THEN
        RAISE EXCEPTION 'bad outcome';
    END IF;
    UPDATE channel_outbox o
       SET status = CASE WHEN p_outcome = 'sent' THEN 'sent'
                         WHEN p_outcome = 'retry' AND o.attempts < 5 THEN 'pending'
                         ELSE 'failed' END,
           next_attempt_at = now() + make_interval(secs => 60 * o.attempts),
           external_id = left(p_external_id, 200),
           error_code = CASE WHEN p_outcome = 'sent' THEN NULL ELSE left(p_error, 64) END,
           sent_at = CASE WHEN p_outcome = 'sent' THEN now() END,
           lease_until = NULL
     WHERE o.id = p_outbox AND o.status = 'sending';
    IF p_reconnect THEN
        UPDATE social_accounts SET status = 'reconnect', updated_at = now()
         WHERE id = (SELECT c.social_account_id FROM channel_outbox o
                       JOIN visitor_conversations c ON c.id = o.conversation_id
                      WHERE o.id = p_outbox);
    END IF;
END
$$;
REVOKE ALL ON FUNCTION finish_channel_message(uuid, text, text, text, boolean) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION finish_channel_message(uuid, text, text, text, boolean) TO dhabok_app;
