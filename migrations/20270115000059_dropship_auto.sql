-- Dropshipping, step 4: the organization can let it run on its own.
--
-- * Automatic sending: a paid (or cash on delivery) order with supplied
--   products and a city is sent to the supplier by the worker, once.
-- * Automatic payment: right after the supplier has an order, it is paid
--   from the organization's balance at the supplier, within a limit per
--   order and per day.
-- * Agents may add supplier products without asking, within a price limit;
--   dearer ones are added hidden for a person to look at.
--
-- Everything is off until the organization turns it on. Additive only.

-- The buyer's city and postcode (optional at checkout); the supplier needs
-- them and the address field is free text.
ALTER TABLE shop_orders
    ADD COLUMN city text CHECK (char_length(city) BETWEEN 1 AND 50),
    ADD COLUMN zip text CHECK (char_length(zip) BETWEEN 1 AND 20),
    -- When the worker took the order to send it automatically (once).
    ADD COLUMN auto_sent_at timestamptz;

ALTER TABLE shop_suppliers
    ADD COLUMN auto_send boolean NOT NULL DEFAULT false,
    ADD COLUMN auto_pay boolean NOT NULL DEFAULT false,
    -- US cents. An order dearer than this, or one that would take the
    -- day's payments over the day limit, waits for a person.
    ADD COLUMN pay_order_limit_cents integer NOT NULL DEFAULT 5000
        CHECK (pay_order_limit_cents BETWEEN 0 AND 100000000),
    ADD COLUMN pay_day_limit_cents integer NOT NULL DEFAULT 20000
        CHECK (pay_day_limit_cents BETWEEN 0 AND 100000000),
    ADD COLUMN auto_add boolean NOT NULL DEFAULT false,
    -- Taka in poisha: products priced above this are added hidden.
    ADD COLUMN auto_add_max_price_minor bigint NOT NULL DEFAULT 500000
        CHECK (auto_add_max_price_minor BETWEEN 0 AND 999999999);

ALTER TABLE shop_supplier_orders
    -- What the supplier charges for it (US cents), as it said.
    ADD COLUMN amount_cents integer CHECK (amount_cents >= 0),
    -- `paying` (being paid), `paid`, or `failed` (see `pay_error`);
    -- `NULL` until payment is tried.
    ADD COLUMN pay_status text CHECK (pay_status IN ('paying', 'paid', 'failed')),
    ADD COLUMN pay_error text CHECK (char_length(pay_error) <= 100),
    ADD COLUMN paid_at timestamptz;
CREATE INDEX shop_supplier_orders_paid ON shop_supplier_orders (tenant_id, paid_at)
    WHERE pay_status IN ('paying', 'paid');

-- Orders to send automatically, oldest first; each is taken once.
CREATE FUNCTION claim_auto_forwards(p_limit integer)
    RETURNS TABLE (order_id uuid, tenant_id uuid, provider text)
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
    RETURN QUERY
    WITH due AS (
        SELECT o.id, sp.provider FROM shop_orders o
          JOIN tenants t ON t.id = o.tenant_id AND t.status = 'active'
          CROSS JOIN LATERAL (
              SELECT p.provider FROM shop_order_items i
                JOIN shop_supplies s ON s.product_id = i.product_id
                JOIN shop_suppliers p ON p.tenant_id = s.tenant_id AND p.provider = s.provider
                                     AND p.enabled AND p.auto_send
               WHERE i.order_id = o.id
                 AND NOT EXISTS (SELECT 1 FROM shop_supplier_orders so
                                  WHERE so.order_id = o.id AND so.provider = p.provider)
               LIMIT 1
          ) sp
         WHERE o.status = 'new'
           AND o.auto_sent_at IS NULL
           AND o.city IS NOT NULL
           AND (o.payment_status = 'paid' OR o.payment_method = 'cod')
           AND o.created_at > now() - interval '3 days'
         ORDER BY o.created_at
         LIMIT greatest(1, least(p_limit, 20))
         FOR UPDATE OF o SKIP LOCKED
    )
    UPDATE shop_orders o SET auto_sent_at = now()
      FROM due WHERE o.id = due.id
    RETURNING o.id, o.tenant_id, due.provider;
END;
$$;
REVOKE ALL ON FUNCTION claim_auto_forwards(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION claim_auto_forwards(integer) TO dhabok_app;
