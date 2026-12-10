-- Markets: research, price alerts and practice trading. No real orders.
--
-- Staff switch each market's data source on (Admin → Markets): the Dhaka
-- Stock Exchange's public site needs no key; US stocks use Finnhub with a
-- key staff enter. An organization keeps a watchlist per market, sets price
-- alerts (the worker checks them and sends a notification), and practises
-- with play money: trades are kept forever, a reset starts the account again.
-- Additive only.

-- 1. Markets and their data sources (platform-wide; staff only change them).
CREATE TABLE market_sources (
    market        text PRIMARY KEY CHECK (market ~ '^[a-z]{2,10}$'),
    kind          text NOT NULL CHECK (kind IN ('dse_site', 'finnhub')),
    name          jsonb NOT NULL,
    currency      text NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    enabled       boolean NOT NULL DEFAULT false,
    key_sealed    bytea,
    -- Play money a practice account starts with.
    practice_cash numeric(20, 2) NOT NULL CHECK (practice_cash > 0 AND practice_cash <= 1000000000),
    sort_order    integer NOT NULL DEFAULT 0,
    updated_at    timestamptz NOT NULL DEFAULT now(),
    updated_by    uuid REFERENCES users (id) ON DELETE SET NULL
);
INSERT INTO market_sources (market, kind, name, currency, enabled, practice_cash, sort_order) VALUES
    ('dse', 'dse_site', '{"en": "Dhaka Stock Exchange", "bn-BD": "ঢাকা স্টক এক্সচেঞ্জ"}', 'BDT', true, 1000000, 1),
    ('us', 'finnhub', '{"en": "US stocks", "bn-BD": "মার্কিন শেয়ার"}', 'USD', false, 10000, 2);
GRANT SELECT, UPDATE ON market_sources TO dhabok_admin;
GRANT SELECT (market, kind, name, currency, enabled, practice_cash, sort_order) ON market_sources TO dhabok_app;

-- 2. Latest prices, shared by everyone (public market data).
CREATE TABLE market_quotes (
    market     text NOT NULL REFERENCES market_sources (market) ON DELETE CASCADE,
    symbol     text NOT NULL CHECK (symbol ~ '^[A-Z0-9][A-Z0-9.-]{0,19}$'),
    price      numeric(20, 4) NOT NULL CHECK (price > 0),
    change_pct numeric(12, 4),
    fetched_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (market, symbol)
);
GRANT SELECT, INSERT, UPDATE ON market_quotes TO dhabok_app, dhabok_admin;

-- 3. An organization's watchlist.
CREATE TABLE market_watchlist (
    id         uuid PRIMARY KEY,
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    market     text NOT NULL REFERENCES market_sources (market),
    symbol     text NOT NULL CHECK (symbol ~ '^[A-Z0-9][A-Z0-9.-]{0,19}$'),
    added_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, market, symbol)
);
ALTER TABLE market_watchlist ENABLE ROW LEVEL SECURITY;
ALTER TABLE market_watchlist FORCE ROW LEVEL SECURITY;
CREATE POLICY market_watchlist_tenant ON market_watchlist TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, DELETE ON market_watchlist TO dhabok_app;

-- 4. Price alerts: fire once, then stay as history.
CREATE TABLE price_alerts (
    id          uuid PRIMARY KEY,
    tenant_id   uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    market      text NOT NULL REFERENCES market_sources (market),
    symbol      text NOT NULL CHECK (symbol ~ '^[A-Z0-9][A-Z0-9.-]{0,19}$'),
    direction   text NOT NULL CHECK (direction IN ('above', 'below')),
    target      numeric(20, 4) NOT NULL CHECK (target > 0),
    status      text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'fired')),
    created_by  uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at  timestamptz NOT NULL DEFAULT now(),
    fired_at    timestamptz,
    fired_price numeric(20, 4),
    CHECK ((status = 'fired') = (fired_at IS NOT NULL))
);
CREATE INDEX price_alerts_active ON price_alerts (market, symbol) WHERE status = 'active';
CREATE INDEX price_alerts_tenant ON price_alerts (tenant_id, created_at DESC);
ALTER TABLE price_alerts ENABLE ROW LEVEL SECURITY;
ALTER TABLE price_alerts FORCE ROW LEVEL SECURITY;
CREATE POLICY price_alerts_tenant ON price_alerts TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, DELETE ON price_alerts TO dhabok_app;

-- 5. Practice trading with play money.
CREATE TABLE practice_accounts (
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    market     text NOT NULL REFERENCES market_sources (market),
    -- Trades from this moment count; a reset moves it.
    started_at timestamptz NOT NULL DEFAULT now(),
    cash_start numeric(20, 2) NOT NULL CHECK (cash_start > 0),
    PRIMARY KEY (tenant_id, market)
);
ALTER TABLE practice_accounts ENABLE ROW LEVEL SECURITY;
ALTER TABLE practice_accounts FORCE ROW LEVEL SECURITY;
CREATE POLICY practice_accounts_tenant ON practice_accounts TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE (started_at, cash_start) ON practice_accounts TO dhabok_app;

CREATE TABLE practice_trades (
    id         uuid PRIMARY KEY,
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    market     text NOT NULL REFERENCES market_sources (market),
    symbol     text NOT NULL CHECK (symbol ~ '^[A-Z0-9][A-Z0-9.-]{0,19}$'),
    side       text NOT NULL CHECK (side IN ('buy', 'sell')),
    quantity   integer NOT NULL CHECK (quantity > 0 AND quantity <= 10000000),
    price      numeric(20, 4) NOT NULL CHECK (price > 0),
    user_id    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX practice_trades_account ON practice_trades (tenant_id, market, created_at DESC);
CREATE TRIGGER practice_trades_append_only BEFORE UPDATE ON practice_trades
    FOR EACH ROW EXECUTE FUNCTION reject_change();
ALTER TABLE practice_trades ENABLE ROW LEVEL SECURITY;
ALTER TABLE practice_trades FORCE ROW LEVEL SECURITY;
CREATE POLICY practice_trades_tenant ON practice_trades TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON practice_trades TO dhabok_app;

-- 6. The module organizations get it through.
INSERT INTO modules (key, name, description, shipped, sort_order) VALUES
    ('markets',
     '{"en": "Markets", "bn-BD": "বাজার"}',
     '{"en": "Market research, price alerts and practice trading with play money. No real orders.", "bn-BD": "বাজার গবেষণা, দামের সতর্কবার্তা আর খেলার টাকায় অনুশীলন ট্রেডিং। আসল অর্ডার নয়।"}',
     true, 9);

-- 7. Price alert notifications, fired by the worker.
ALTER TABLE notifications DROP CONSTRAINT notifications_kind_check;
ALTER TABLE notifications ADD CONSTRAINT notifications_kind_check
    CHECK (kind IN ('plan_ready', 'goal_done', 'goal_failed', 'approval_waiting',
                    'visitor_waiting', 'price_alert'));

-- Symbols with active alerts, for the worker to price.
CREATE FUNCTION market_alert_symbols()
    RETURNS TABLE (market text, symbol text)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT DISTINCT a.market, a.symbol FROM price_alerts a
      JOIN market_sources s ON s.market = a.market AND s.enabled
     WHERE a.status = 'active'
     ORDER BY 1, 2 LIMIT 500;
$$;
REVOKE ALL ON FUNCTION market_alert_symbols() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION market_alert_symbols() TO dhabok_app;

-- Fires the alerts a price crosses, and tells whoever set each one.
CREATE FUNCTION fire_price_alerts(p_market text, p_symbol text, p_price numeric)
    RETURNS integer
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    n integer := 0;
    a record;
BEGIN
    IF p_price IS NULL OR p_price <= 0 THEN
        RETURN 0;
    END IF;
    FOR a IN
        UPDATE price_alerts
           SET status = 'fired', fired_at = now(), fired_price = p_price
         WHERE market = p_market AND symbol = p_symbol AND status = 'active'
           AND ((direction = 'above' AND p_price >= target)
                OR (direction = 'below' AND p_price <= target))
        RETURNING tenant_id, created_by, direction, target
    LOOP
        PERFORM notify_users(a.tenant_id, ARRAY[a.created_by], 'price_alert',
                             format('%s %s %s (%s %s)', p_symbol,
                                    CASE a.direction WHEN 'above' THEN '▲' ELSE '▼' END,
                                    trim_scale(p_price),
                                    CASE a.direction WHEN 'above' THEN '≥' ELSE '≤' END,
                                    trim_scale(a.target)),
                             format('/orgs/%s/markets?m=%s', a.tenant_id, p_market));
        n := n + 1;
    END LOOP;
    RETURN n;
END
$$;
REVOKE ALL ON FUNCTION fire_price_alerts(text, text, numeric) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION fire_price_alerts(text, text, numeric) TO dhabok_app;

-- 8. Notification emails name price alerts.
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
                                   ELSE 'একজন ওয়েবসাইট ভিজিটর মানুষের অপেক্ষায়: ' END
                   ELSE
                       CASE m.kind WHEN 'plan_ready' THEN 'A plan is ready for you to confirm: '
                                   WHEN 'goal_done' THEN 'Goal finished: '
                                   WHEN 'goal_failed' THEN 'Goal could not be finished: '
                                   WHEN 'approval_waiting' THEN 'A step is waiting for your approval: '
                                   WHEN 'price_alert' THEN 'Price alert: '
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
