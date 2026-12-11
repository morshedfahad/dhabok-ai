-- Shop (e-commerce, step E): an organization sells its products from a
-- public storefront page. Buyers order without an account and pay cash on
-- delivery, or online through the organization's own SSLCommerz store or
-- bKash merchant account (credentials sealed with the master key).
--
-- 1. The `shop` module and its permissions.
-- 2. `shops`: one per organization (settings, public key, payment keys).
-- 3. `shop_products` (with an optional picture and stock count).
-- 4. `shop_orders` and `shop_order_items`.
-- 5. Buyers aren't signed in: functions find the organization from a
--    shop's public key or an order's id or buyer link.
--
-- Additive only.

-- 1.
INSERT INTO modules (key, name, description, shipped, sort_order) VALUES
    ('shop',
     '{"en": "Shop", "bn-BD": "দোকান"}',
     '{"en": "Sell your products from your own shop page. Buyers pay cash on delivery, by card or with bKash.", "bn-BD": "নিজের দোকানের পাতা থেকে পণ্য বিক্রি করুন। ক্রেতারা ক্যাশ অন ডেলিভারি, কার্ড বা বিকাশে টাকা দেন।"}',
     true, 11);

INSERT INTO permissions (key) VALUES ('shop.read'), ('shop.orders'), ('shop.manage');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('tenant_owner', 'shop.read'), ('tenant_owner', 'shop.orders'), ('tenant_owner', 'shop.manage'),
    ('workspace_admin', 'shop.read'), ('workspace_admin', 'shop.orders'), ('workspace_admin', 'shop.manage'),
    ('team_manager', 'shop.read'), ('team_manager', 'shop.orders'),
    ('member', 'shop.read'), ('member', 'shop.orders'),
    ('auditor', 'shop.read');

-- 2.
CREATE TABLE shops (
    tenant_id            uuid PRIMARY KEY REFERENCES tenants (id) ON DELETE CASCADE,
    name                 text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 120),
    about                text NOT NULL DEFAULT '' CHECK (char_length(about) <= 2000),
    -- The storefront's address: /shop/<public_key>.
    public_key           text NOT NULL UNIQUE CHECK (public_key ~ '^[A-Za-z0-9_-]{20,64}$'),
    -- The storefront takes orders.
    open                 boolean NOT NULL DEFAULT false,
    currency             text NOT NULL DEFAULT 'BDT' CHECK (currency = 'BDT'),
    delivery_fee_minor   bigint NOT NULL DEFAULT 0 CHECK (delivery_fee_minor BETWEEN 0 AND 100000000),
    contact_phone        text NOT NULL DEFAULT '' CHECK (char_length(contact_phone) <= 40),
    cod_enabled          boolean NOT NULL DEFAULT true,
    sslcommerz_enabled   boolean NOT NULL DEFAULT false,
    sslcommerz_sandbox   boolean NOT NULL DEFAULT true,
    sslcommerz_store_id  text,
    sslcommerz_sealed    bytea,
    bkash_enabled        boolean NOT NULL DEFAULT false,
    bkash_sandbox        boolean NOT NULL DEFAULT true,
    bkash_app_key        text,
    bkash_sealed         bytea,
    created_at           timestamptz NOT NULL DEFAULT now(),
    updated_at           timestamptz NOT NULL DEFAULT now(),
    CHECK (NOT sslcommerz_enabled OR (sslcommerz_store_id IS NOT NULL AND sslcommerz_sealed IS NOT NULL)),
    CHECK (NOT bkash_enabled OR (bkash_app_key IS NOT NULL AND bkash_sealed IS NOT NULL))
);
ALTER TABLE shops ENABLE ROW LEVEL SECURITY;
ALTER TABLE shops FORCE ROW LEVEL SECURITY;
CREATE POLICY shops_tenant ON shops TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON shops TO dhabok_app;

-- 3.
CREATE TABLE shop_products (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    name          text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 200),
    description   text NOT NULL DEFAULT '' CHECK (char_length(description) <= 5000),
    price_minor   bigint NOT NULL CHECK (price_minor BETWEEN 1 AND 999999999),
    -- NULL: not counted (always available).
    stock         integer CHECK (stock >= 0),
    -- Shown on the storefront.
    active        boolean NOT NULL DEFAULT true,
    image_key     text UNIQUE,
    image_type    text CHECK (image_type IN ('image/jpeg', 'image/png')),
    -- Kept in step with another store (step F): `shopify` or `woocommerce`.
    source        text NOT NULL DEFAULT 'dhabok' CHECK (source IN ('dhabok', 'shopify', 'woocommerce')),
    external_id   text CHECK (char_length(external_id) <= 200),
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    CHECK ((image_key IS NULL) = (image_type IS NULL)),
    CHECK ((source = 'dhabok') = (external_id IS NULL))
);
CREATE UNIQUE INDEX shop_products_external ON shop_products (tenant_id, source, external_id)
    WHERE external_id IS NOT NULL;
CREATE INDEX shop_products_tenant ON shop_products (tenant_id, created_at DESC);
ALTER TABLE shop_products ENABLE ROW LEVEL SECURITY;
ALTER TABLE shop_products FORCE ROW LEVEL SECURITY;
CREATE POLICY shop_products_tenant ON shop_products TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON shop_products TO dhabok_app;

-- 4.
CREATE TABLE shop_orders (
    id                uuid PRIMARY KEY,
    tenant_id         uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    -- 1, 2, 3, … per organization.
    number            bigint NOT NULL,
    -- The buyer's private link to the order: /shop/<key>/orders/<buyer_token>.
    buyer_token       text NOT NULL UNIQUE CHECK (buyer_token ~ '^[A-Za-z0-9_-]{32,64}$'),
    buyer_name        text NOT NULL CHECK (char_length(buyer_name) BETWEEN 1 AND 120),
    buyer_phone       text NOT NULL CHECK (char_length(buyer_phone) BETWEEN 5 AND 40),
    buyer_email       text CHECK (char_length(buyer_email) <= 254),
    address           text NOT NULL CHECK (char_length(address) BETWEEN 1 AND 1000),
    note              text NOT NULL DEFAULT '' CHECK (char_length(note) <= 1000),
    subtotal_minor    bigint NOT NULL CHECK (subtotal_minor > 0),
    delivery_minor    bigint NOT NULL CHECK (delivery_minor >= 0),
    total_minor       bigint NOT NULL CHECK (total_minor = subtotal_minor + delivery_minor),
    currency          text NOT NULL DEFAULT 'BDT',
    payment_method    text NOT NULL CHECK (payment_method IN ('cod', 'sslcommerz', 'bkash')),
    -- `unpaid` (cash on delivery, or waiting for the online payment),
    -- `paid`, or `failed` (the online payment didn't go through).
    payment_status    text NOT NULL DEFAULT 'unpaid' CHECK (payment_status IN ('unpaid', 'paid', 'failed')),
    -- The provider's session or payment id, then its transaction id.
    payment_session   text CHECK (char_length(payment_session) <= 200),
    payment_reference text CHECK (char_length(payment_reference) <= 200),
    paid_at           timestamptz,
    -- `new`, `confirmed`, `shipped`, `delivered` or `cancelled`.
    status            text NOT NULL DEFAULT 'new'
                      CHECK (status IN ('new', 'confirmed', 'shipped', 'delivered', 'cancelled')),
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, number),
    CHECK ((payment_status = 'paid') = (paid_at IS NOT NULL))
);
CREATE INDEX shop_orders_tenant ON shop_orders (tenant_id, created_at DESC);
ALTER TABLE shop_orders ENABLE ROW LEVEL SECURITY;
ALTER TABLE shop_orders FORCE ROW LEVEL SECURITY;
CREATE POLICY shop_orders_tenant ON shop_orders TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON shop_orders TO dhabok_app;

CREATE TABLE shop_order_items (
    order_id      uuid NOT NULL REFERENCES shop_orders (id) ON DELETE CASCADE,
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    line          smallint NOT NULL CHECK (line BETWEEN 1 AND 50),
    -- The product as it was when ordered (it may change or go later).
    product_id    uuid REFERENCES shop_products (id) ON DELETE SET NULL,
    name          text NOT NULL,
    price_minor   bigint NOT NULL CHECK (price_minor > 0),
    quantity      integer NOT NULL CHECK (quantity BETWEEN 1 AND 999),
    PRIMARY KEY (order_id, line)
);
ALTER TABLE shop_order_items ENABLE ROW LEVEL SECURITY;
ALTER TABLE shop_order_items FORCE ROW LEVEL SECURITY;
CREATE POLICY shop_order_items_tenant ON shop_order_items TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON shop_order_items TO dhabok_app;

-- 5.
CREATE FUNCTION shop_tenant(p_key text) RETURNS uuid
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT s.tenant_id FROM shops s
      JOIN tenants t ON t.id = s.tenant_id AND t.status = 'active'
     WHERE s.public_key = p_key
$$;
REVOKE ALL ON FUNCTION shop_tenant(text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION shop_tenant(text) TO dhabok_app;

CREATE FUNCTION shop_order_tenant(p_order uuid, p_token text) RETURNS uuid
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT o.tenant_id FROM shop_orders o
      JOIN tenants t ON t.id = o.tenant_id AND t.status = 'active'
     WHERE (p_order IS NOT NULL AND o.id = p_order)
        OR (p_token IS NOT NULL AND o.buyer_token = p_token)
     LIMIT 1
$$;
REVOKE ALL ON FUNCTION shop_order_tenant(uuid, text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION shop_order_tenant(uuid, text) TO dhabok_app;
