-- Dropshipping, step 2: an order with supplied products is sent to the
-- supplier (CJ Dropshipping) when someone with `shop.manage` says so; the
-- supplier packs and ships it to the buyer. The worker reads the
-- supplier's tracking every few hours and moves the shop order to shipped
-- and delivered.
--
-- Additive only.

CREATE TABLE shop_supplier_orders (
    id                 uuid PRIMARY KEY,
    tenant_id          uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    order_id           uuid NOT NULL REFERENCES shop_orders (id) ON DELETE CASCADE,
    provider           text NOT NULL CHECK (provider IN ('cj')),
    -- `sending` (being sent), `placed` (the supplier has it; it ships once
    -- paid for there), `shipped`, `delivered`, `failed` (not sent: see
    -- `error`) or `cancelled` (by the supplier).
    status             text NOT NULL DEFAULT 'sending'
                       CHECK (status IN ('sending', 'placed', 'shipped', 'delivered', 'failed', 'cancelled')),
    supplier_order_id  text CHECK (char_length(supplier_order_id) <= 100),
    -- The supplier's own status word, as last read.
    supplier_status    text CHECK (char_length(supplier_status) <= 40),
    track_number       text CHECK (char_length(track_number) <= 100),
    tracking_url       text CHECK (char_length(tracking_url) <= 500),
    logistic_name      text CHECK (char_length(logistic_name) <= 100),
    -- Where it was sent (the shop's address field is free text).
    ship_city          text NOT NULL CHECK (char_length(ship_city) BETWEEN 1 AND 50),
    ship_province      text NOT NULL DEFAULT '' CHECK (char_length(ship_province) <= 50),
    ship_zip           text NOT NULL DEFAULT '' CHECK (char_length(ship_zip) <= 20),
    error              text CHECK (char_length(error) <= 100),
    sent_by            uuid REFERENCES users (id) ON DELETE SET NULL,
    checked_at         timestamptz NOT NULL DEFAULT now(),
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now(),
    UNIQUE (order_id, provider)
);
CREATE INDEX shop_supplier_orders_due ON shop_supplier_orders (checked_at)
    WHERE status IN ('placed', 'shipped');
ALTER TABLE shop_supplier_orders ENABLE ROW LEVEL SECURITY;
ALTER TABLE shop_supplier_orders FORCE ROW LEVEL SECURITY;
CREATE POLICY shop_supplier_orders_tenant ON shop_supplier_orders TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON shop_supplier_orders TO dhabok_app;

-- Sent orders due a tracking check (every six hours while placed or
-- shipped), oldest first; each is marked as checked now.
CREATE FUNCTION claim_supplier_order_checks(p_limit integer)
    RETURNS TABLE (order_id uuid, tenant_id uuid, provider text)
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
    RETURN QUERY
    WITH due AS (
        SELECT o.id FROM shop_supplier_orders o
          JOIN tenants t ON t.id = o.tenant_id AND t.status = 'active'
          JOIN shop_suppliers p ON p.tenant_id = o.tenant_id AND p.provider = o.provider AND p.enabled
         WHERE o.status IN ('placed', 'shipped')
           AND o.checked_at < now() - interval '6 hours'
         ORDER BY o.checked_at
         LIMIT greatest(1, least(p_limit, 20))
         FOR UPDATE OF o SKIP LOCKED
    )
    UPDATE shop_supplier_orders o SET checked_at = now()
      FROM due WHERE o.id = due.id
    RETURNING o.order_id, o.tenant_id, o.provider;
END;
$$;
REVOKE ALL ON FUNCTION claim_supplier_order_checks(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION claim_supplier_order_checks(integer) TO dhabok_app;
