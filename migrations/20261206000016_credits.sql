-- Roadmap step 5, part A: credits.
--
-- Organizations pay for AI use with credits, kept apart from tokens and from
-- what the provider charges us:
-- 1. `credit_entries`: every change to an organization's credits, never
--    changed or removed. Kinds: `starting` (once, when the organization is
--    created), `grant` / `adjustment` (staff), `usage` (an agent's reply).
-- 2. `credit_accounts`: the current balance, kept in step with the entries by
--    a trigger (nobody writes it directly).
-- 3. Setting `credits` (Admin Portal): credits charged per US dollar of
--    provider cost, and the credits a new organization starts with.
-- 4. Permissions: `billing.read` (organization owners, workspace admins,
--    auditors); `admin.billing.read` / `admin.billing.manage` for staff.
--
-- Existing organizations receive the starting credits now.

INSERT INTO platform_settings (key, value)
VALUES ('credits', '{"credits_per_usd": "1000", "starting_credits": "100"}')
ON CONFLICT (key) DO NOTHING;

CREATE TABLE credit_accounts (
    tenant_id  uuid PRIMARY KEY REFERENCES tenants (id) ON DELETE CASCADE,
    balance    numeric(20, 4) NOT NULL DEFAULT 0,
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE credit_entries (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    kind          text NOT NULL CHECK (kind IN ('starting', 'grant', 'adjustment', 'usage')),
    amount        numeric(20, 4) NOT NULL CHECK (amount <> 0),
    -- Set by the trigger below.
    balance_after numeric(20, 4) NOT NULL DEFAULT 0,
    reason        text CHECK (char_length(reason) <= 200),
    -- Usage: what used the credits.
    usage_id      uuid REFERENCES ai_usage (id) ON DELETE SET NULL,
    workspace_id  uuid,
    user_id       uuid REFERENCES users (id) ON DELETE SET NULL,
    -- Staff entries: who made it (also in the platform audit log).
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    CHECK (kind <> 'usage' OR amount < 0),
    CHECK (kind NOT IN ('starting', 'grant') OR amount > 0),
    CHECK (kind NOT IN ('grant', 'adjustment') OR (reason IS NOT NULL AND created_by IS NOT NULL))
);
CREATE INDEX credit_entries_tenant ON credit_entries (tenant_id, created_at DESC);
CREATE UNIQUE INDEX credit_entries_one_start ON credit_entries (tenant_id) WHERE kind = 'starting';

CREATE TRIGGER credit_entries_append_only BEFORE UPDATE ON credit_entries
    FOR EACH ROW EXECUTE FUNCTION reject_change();

-- Each entry moves the balance, under the account's row lock, and records
-- the balance it left. Runs as the table owner so no role needs to write
-- balances itself.
CREATE FUNCTION apply_credit_entry() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
BEGIN
    INSERT INTO credit_accounts (tenant_id) VALUES (NEW.tenant_id)
        ON CONFLICT (tenant_id) DO NOTHING;
    UPDATE credit_accounts
       SET balance = balance + NEW.amount, updated_at = now()
     WHERE tenant_id = NEW.tenant_id
    RETURNING balance INTO NEW.balance_after;
    RETURN NEW;
END
$$;
REVOKE ALL ON FUNCTION apply_credit_entry() FROM PUBLIC;
CREATE TRIGGER credit_entries_apply BEFORE INSERT ON credit_entries
    FOR EACH ROW EXECUTE FUNCTION apply_credit_entry();

-- Customer side: its own organization only; it may record usage and the
-- one starting entry, nothing else.
ALTER TABLE credit_accounts ENABLE ROW LEVEL SECURITY;
ALTER TABLE credit_accounts FORCE ROW LEVEL SECURITY;
ALTER TABLE credit_entries ENABLE ROW LEVEL SECURITY;
ALTER TABLE credit_entries FORCE ROW LEVEL SECURITY;
CREATE POLICY credit_accounts_tenant_isolation ON credit_accounts TO dhabok_app
    USING (tenant_id = app_tenant_id());
CREATE POLICY credit_entries_tenant_isolation ON credit_entries TO dhabok_app
    USING (tenant_id = app_tenant_id())
    WITH CHECK (tenant_id = app_tenant_id() AND kind IN ('starting', 'usage') AND created_by IS NULL);
CREATE POLICY credit_accounts_admin ON credit_accounts TO dhabok_admin USING (true);
CREATE POLICY credit_entries_admin ON credit_entries TO dhabok_admin
    USING (true) WITH CHECK (kind IN ('grant', 'adjustment'));

GRANT SELECT ON credit_accounts TO dhabok_app, dhabok_admin;
GRANT SELECT, INSERT ON credit_entries TO dhabok_app, dhabok_admin;

-- Starting credits for the organizations that already exist.
INSERT INTO credit_entries (id, tenant_id, kind, amount, reason)
SELECT gen_random_uuid(), t.id, 'starting', s.amount, NULL
  FROM tenants t
 CROSS JOIN (SELECT (value->>'starting_credits')::numeric AS amount
               FROM platform_settings WHERE key = 'credits') s
 WHERE s.amount > 0;
INSERT INTO credit_accounts (tenant_id)
SELECT id FROM tenants ON CONFLICT (tenant_id) DO NOTHING;

INSERT INTO permissions (key) VALUES ('billing.read');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('tenant_owner', 'billing.read'),
    ('workspace_admin', 'billing.read'),
    ('auditor', 'billing.read');

INSERT INTO permissions (key, scope) VALUES
    ('admin.billing.read', 'platform'),
    ('admin.billing.manage', 'platform');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('platform_owner', 'admin.billing.read'), ('platform_owner', 'admin.billing.manage'),
    ('platform_admin', 'admin.billing.read'), ('platform_admin', 'admin.billing.manage'),
    ('billing_admin', 'admin.billing.read'), ('billing_admin', 'admin.billing.manage'),
    ('security_admin', 'admin.billing.read'),
    ('support_operator', 'admin.billing.read');
