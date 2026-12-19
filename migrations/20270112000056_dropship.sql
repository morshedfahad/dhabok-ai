-- Dropshipping, step 1: an organization connects its CJ Dropshipping
-- account, finds products there and adds them to its shop at its own
-- price. CJ keeps the stock and ships to buyers; the worker checks each
-- added product's cost and stock once a day and keeps the price in step
-- (when the organization wants that).
--
-- Money is kept in whole units to stay exact: US cents for the supplier's
-- prices, poisha per US dollar for the exchange rate.
--
-- Additive only.

CREATE TABLE shop_suppliers (
    tenant_id         uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    -- `cj` (CJ Dropshipping).
    provider          text NOT NULL CHECK (provider IN ('cj')),
    -- The account's API key, and the access token got with it, sealed with
    -- the master key.
    api_key_sealed    bytea NOT NULL,
    token_sealed      bytea,
    token_expires_at  timestamptz,
    -- Taka per US dollar ×100 (12250 = ৳122.50).
    usd_rate_poisha   integer NOT NULL DEFAULT 12250 CHECK (usd_rate_poisha BETWEEN 100 AND 10000000),
    -- Added on top of cost and shipping.
    markup_percent    integer NOT NULL DEFAULT 40 CHECK (markup_percent BETWEEN 0 AND 1000),
    -- Where buyers are (two letters).
    ship_to           text NOT NULL DEFAULT 'BD' CHECK (ship_to ~ '^[A-Z]{2}$'),
    -- The daily check changes shop prices when costs change.
    keep_prices       boolean NOT NULL DEFAULT true,
    enabled           boolean NOT NULL DEFAULT true,
    last_error        text CHECK (char_length(last_error) <= 100),
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, provider),
    CHECK ((token_sealed IS NULL) = (token_expires_at IS NULL))
);
ALTER TABLE shop_suppliers ENABLE ROW LEVEL SECURITY;
ALTER TABLE shop_suppliers FORCE ROW LEVEL SECURITY;
CREATE POLICY shop_suppliers_tenant ON shop_suppliers TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON shop_suppliers TO dhabok_app;

-- A shop product the supplier sends: which of its products and variants,
-- what it costs and how it ships.
CREATE TABLE shop_supplies (
    product_id           uuid PRIMARY KEY REFERENCES shop_products (id) ON DELETE CASCADE,
    tenant_id            uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    provider             text NOT NULL CHECK (provider IN ('cj')),
    supplier_product_id  text NOT NULL CHECK (char_length(supplier_product_id) BETWEEN 1 AND 100),
    supplier_variant_id  text NOT NULL CHECK (char_length(supplier_variant_id) BETWEEN 1 AND 100),
    variant_name         text NOT NULL DEFAULT '' CHECK (char_length(variant_name) <= 200),
    cost_cents           integer NOT NULL CHECK (cost_cents BETWEEN 0 AND 100000000),
    shipping_cents       integer NOT NULL CHECK (shipping_cents BETWEEN 0 AND 100000000),
    ship_from            text NOT NULL DEFAULT 'CN' CHECK (ship_from ~ '^[A-Z]{2}$'),
    -- The supplier's shipping method, and how long it takes ("7-12" days).
    logistic_name        text NOT NULL CHECK (char_length(logistic_name) BETWEEN 1 AND 100),
    shipping_days        text NOT NULL DEFAULT '' CHECK (char_length(shipping_days) <= 40),
    -- NULL: not known.
    supplier_stock       integer CHECK (supplier_stock >= 0),
    checked_at           timestamptz NOT NULL DEFAULT now(),
    -- Why the last check failed (`gone`, …), or NULL.
    last_error           text CHECK (char_length(last_error) <= 100),
    created_at           timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, provider, supplier_variant_id)
);
CREATE INDEX shop_supplies_due ON shop_supplies (checked_at);
ALTER TABLE shop_supplies ENABLE ROW LEVEL SECURITY;
ALTER TABLE shop_supplies FORCE ROW LEVEL SECURITY;
CREATE POLICY shop_supplies_tenant ON shop_supplies TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON shop_supplies TO dhabok_app;

-- Products due their daily check (supplier switched on, organization
-- active), oldest first; each is marked as checked now so two workers
-- don't take the same one.
CREATE FUNCTION claim_supply_checks(p_limit integer)
    RETURNS TABLE (product_id uuid, tenant_id uuid, provider text)
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
    RETURN QUERY
    WITH due AS (
        SELECT s.product_id FROM shop_supplies s
          JOIN tenants t ON t.id = s.tenant_id AND t.status = 'active'
          JOIN shop_suppliers p ON p.tenant_id = s.tenant_id AND p.provider = s.provider AND p.enabled
         WHERE s.checked_at < now() - interval '24 hours'
         ORDER BY s.checked_at
         LIMIT greatest(1, least(p_limit, 20))
         FOR UPDATE OF s SKIP LOCKED
    )
    UPDATE shop_supplies s SET checked_at = now()
      FROM due WHERE s.product_id = due.product_id
    RETURNING s.product_id, s.tenant_id, s.provider;
END;
$$;
REVOKE ALL ON FUNCTION claim_supply_checks(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION claim_supply_checks(integer) TO dhabok_app;
