-- Roadmap step 5, part B: buying credits.
--
-- Organizations buy credit packs through a payment provider's own page
-- (Stripe or SSLCommerz), so card and wallet details never reach Dhabok.
-- 1. `payment_providers`: one row per provider, set up in the Admin Portal:
--    sandbox or real money, switched on or off, and its credentials (sealed
--    with the master key; never returned).
-- 2. `credit_packs`: what can be bought: credits for a price in BDT or USD.
-- 3. `payment_orders`: one purchase attempt. It starts `pending`; only a
--    payment the provider itself confirms (checked again here: amount and
--    currency) makes it `paid`, through `complete_payment_order`, which adds
--    the credits once.
-- 4. `credit_entries` gains the kind `purchase`, tied to its order.
-- 5. Permission `billing.manage` (buy credits): organization owners.
--
-- Additive only.

CREATE TABLE payment_providers (
    kind                  text PRIMARY KEY CHECK (kind IN ('stripe', 'sslcommerz')),
    -- true: the provider's sandbox (test payments, no real money).
    sandbox               boolean NOT NULL DEFAULT true,
    enabled               boolean NOT NULL DEFAULT false,
    -- SSLCommerz: the store id (not secret). Stripe: unused.
    account_id            text CHECK (char_length(account_id) <= 100),
    -- Stripe: the secret key. SSLCommerz: the store password.
    secret_sealed         bytea,
    -- Stripe: the webhook signing secret (optional).
    webhook_secret_sealed bytea,
    updated_at            timestamptz NOT NULL DEFAULT now(),
    updated_by            uuid REFERENCES users (id) ON DELETE SET NULL,
    CHECK (NOT enabled OR secret_sealed IS NOT NULL)
);
INSERT INTO payment_providers (kind) VALUES ('stripe'), ('sslcommerz');

CREATE TABLE credit_packs (
    id          uuid PRIMARY KEY,
    credits     numeric(20, 4) NOT NULL CHECK (credits > 0),
    price       numeric(12, 2) NOT NULL CHECK (price > 0),
    currency    text NOT NULL CHECK (currency IN ('BDT', 'USD')),
    active      boolean NOT NULL DEFAULT true,
    sort_order  integer NOT NULL DEFAULT 0,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    updated_by  uuid REFERENCES users (id) ON DELETE SET NULL
);

CREATE TABLE payment_orders (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    pack_id      uuid REFERENCES credit_packs (id) ON DELETE SET NULL,
    provider     text NOT NULL CHECK (provider IN ('stripe', 'sslcommerz')),
    sandbox      boolean NOT NULL,
    -- Copied from the pack, so later price changes don't touch old orders.
    credits      numeric(20, 4) NOT NULL CHECK (credits > 0),
    amount       numeric(12, 2) NOT NULL CHECK (amount > 0),
    currency     text NOT NULL CHECK (currency IN ('BDT', 'USD')),
    status       text NOT NULL DEFAULT 'pending'
                 CHECK (status IN ('pending', 'paid', 'failed', 'cancelled')),
    -- The provider's checkout session, then its payment reference.
    provider_ref text CHECK (char_length(provider_ref) <= 255),
    -- Why it failed (a short code).
    failure      text CHECK (char_length(failure) <= 60),
    created_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    paid_at      timestamptz,
    CHECK ((status = 'paid') = (paid_at IS NOT NULL))
);
CREATE INDEX payment_orders_tenant ON payment_orders (tenant_id, created_at DESC);
CREATE INDEX payment_orders_recent ON payment_orders (created_at DESC);

-- 4. Purchases in the credit history.
ALTER TABLE credit_entries DROP CONSTRAINT credit_entries_kind_check;
ALTER TABLE credit_entries ADD CONSTRAINT credit_entries_kind_check
    CHECK (kind IN ('starting', 'grant', 'adjustment', 'usage', 'purchase'));
ALTER TABLE credit_entries ADD COLUMN order_id uuid UNIQUE REFERENCES payment_orders (id);
ALTER TABLE credit_entries ADD CONSTRAINT credit_entries_purchase_check
    CHECK (kind <> 'purchase' OR (amount > 0 AND order_id IS NOT NULL));

-- Row-level security: the customer side sees its own orders and may start
-- one and note its checkout session; staff see all. Nobody marks an order
-- paid directly: only the functions below do.
ALTER TABLE payment_orders ENABLE ROW LEVEL SECURITY;
ALTER TABLE payment_orders FORCE ROW LEVEL SECURITY;
CREATE POLICY payment_orders_tenant_isolation ON payment_orders TO dhabok_app
    USING (tenant_id = app_tenant_id())
    WITH CHECK (tenant_id = app_tenant_id() AND status = 'pending' AND paid_at IS NULL);
CREATE POLICY payment_orders_admin ON payment_orders FOR SELECT TO dhabok_admin USING (true);
GRANT SELECT, INSERT ON payment_orders TO dhabok_app;
GRANT UPDATE (provider_ref, updated_at) ON payment_orders TO dhabok_app;
GRANT SELECT ON payment_orders TO dhabok_admin;

-- Packs are platform data: anyone may read them, staff change them.
GRANT SELECT ON credit_packs TO dhabok_app;
GRANT SELECT, INSERT, UPDATE ON credit_packs TO dhabok_admin;
-- Providers: the customer side may see which are on; staff manage them.
GRANT SELECT (kind, sandbox, enabled) ON payment_providers TO dhabok_app;
GRANT SELECT, UPDATE ON payment_providers TO dhabok_admin;

-- 3. Completing an order: only when the provider confirmed the payment of
-- exactly this order's amount and currency. Paid once; credits added once.
-- Returns `paid`, `already_paid`, `mismatch` or `not_found`.
CREATE FUNCTION complete_payment_order(p_order uuid, p_reference text, p_minor bigint, p_currency text)
    RETURNS text LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
DECLARE
    o payment_orders%ROWTYPE;
BEGIN
    SELECT * INTO o FROM payment_orders WHERE id = p_order FOR UPDATE;
    IF NOT FOUND THEN
        RETURN 'not_found';
    END IF;
    IF o.status = 'paid' THEN
        RETURN 'already_paid';
    END IF;
    IF round(o.amount * 100)::bigint <> p_minor OR o.currency <> p_currency THEN
        UPDATE payment_orders SET status = 'failed', failure = 'amount_mismatch', updated_at = now()
         WHERE id = p_order;
        RETURN 'mismatch';
    END IF;
    -- A cancelled or failed order still becomes paid if the money arrived.
    UPDATE payment_orders
       SET status = 'paid', paid_at = now(), provider_ref = left(p_reference, 255),
           failure = NULL, updated_at = now()
     WHERE id = p_order;
    INSERT INTO credit_entries (id, tenant_id, kind, amount, order_id)
    VALUES (gen_random_uuid(), o.tenant_id, 'purchase', o.credits, o.id);
    RETURN 'paid';
END
$$;

-- Closing an unpaid order: `failed` or `cancelled`, with a short reason.
-- Paid orders never change. Returns whether it changed.
CREATE FUNCTION close_payment_order(p_order uuid, p_status text, p_failure text)
    RETURNS boolean LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
    IF p_status NOT IN ('failed', 'cancelled') THEN
        RAISE EXCEPTION 'invalid status %', p_status;
    END IF;
    UPDATE payment_orders SET status = p_status, failure = left(p_failure, 60), updated_at = now()
     WHERE id = p_order AND status = 'pending';
    RETURN FOUND;
END
$$;

REVOKE ALL ON FUNCTION complete_payment_order(uuid, text, bigint, text) FROM PUBLIC;
REVOKE ALL ON FUNCTION close_payment_order(uuid, text, text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION complete_payment_order(uuid, text, bigint, text) TO dhabok_app, dhabok_admin;
GRANT EXECUTE ON FUNCTION close_payment_order(uuid, text, text) TO dhabok_app, dhabok_admin;

-- 5. Permissions.
INSERT INTO permissions (key) VALUES ('billing.manage');
INSERT INTO role_permissions (role_key, permission_key) VALUES ('tenant_owner', 'billing.manage');
