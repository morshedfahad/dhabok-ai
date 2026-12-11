-- Shop, step F: keep the shop's products in step with a Shopify or
-- WooCommerce store. The worker reads the store's products every 30
-- minutes (or when someone asks) and adds or updates them here; products
-- gone from the store are hidden, never deleted.
--
-- Additive only.

CREATE TABLE shop_connections (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    provider        text NOT NULL CHECK (provider IN ('shopify', 'woocommerce')),
    -- Shopify: `name.myshopify.com`; WooCommerce: the site's https address.
    store_url       text NOT NULL CHECK (char_length(store_url) BETWEEN 4 AND 300),
    -- WooCommerce: the consumer key (Shopify needs only its token).
    api_key         text CHECK (char_length(api_key) <= 200),
    -- Shopify: the Admin API access token; WooCommerce: the consumer
    -- secret. Sealed with the master key.
    secret_sealed   bytea NOT NULL,
    enabled         boolean NOT NULL DEFAULT true,
    last_synced_at  timestamptz,
    -- Why the last sync failed (a short code), or NULL.
    last_error      text CHECK (char_length(last_error) <= 100),
    products_seen   integer NOT NULL DEFAULT 0,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, provider)
);
ALTER TABLE shop_connections ENABLE ROW LEVEL SECURITY;
ALTER TABLE shop_connections FORCE ROW LEVEL SECURITY;
CREATE POLICY shop_connections_tenant ON shop_connections TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON shop_connections TO dhabok_app;

-- Connections due a sync (switched on, shop module on, last sync older than
-- 30 minutes), oldest first; each is marked as started so two workers
-- don't take the same one.
CREATE FUNCTION claim_shop_syncs(p_limit integer)
    RETURNS TABLE (id uuid, tenant_id uuid, provider text, store_url text, api_key text,
                   secret_sealed bytea)
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
    RETURN QUERY
    WITH due AS (
        SELECT c.id FROM shop_connections c
          JOIN tenants t ON t.id = c.tenant_id AND t.status = 'active'
         WHERE c.enabled
           AND (c.last_synced_at IS NULL OR c.last_synced_at < now() - interval '30 minutes')
         ORDER BY c.last_synced_at NULLS FIRST
         LIMIT greatest(1, least(p_limit, 20))
         FOR UPDATE OF c SKIP LOCKED
    )
    UPDATE shop_connections c SET last_synced_at = now()
      FROM due WHERE c.id = due.id
    RETURNING c.id, c.tenant_id, c.provider, c.store_url, c.api_key, c.secret_sealed;
END;
$$;
REVOKE ALL ON FUNCTION claim_shop_syncs(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION claim_shop_syncs(integer) TO dhabok_app;
