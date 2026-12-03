-- Roadmap step 3, part A: modules, bundles and entitlements.
--
-- 1. `modules`: the product's modules. A module is code, so its key arrives
--    with a migration (like permission keys) and `shipped` says whether this
--    version contains it. Staff manage everything else: names and
--    descriptions per language, order, and `available` (off removes access
--    for every organization, for incidents or retirement).
-- 2. `bundles`: sets of modules staff put together and give to
--    organizations. `is_default` bundles go to every new organization.
--    Prices arrive with billing (roadmap step 5).
-- 3. What an organization has: whole bundles (`tenant_bundles`) and single
--    modules (`tenant_modules`). A module is enabled for an organization when
--    it is shipped, available, and reached through either.
--
-- Names and descriptions are maps from language code to text; the default
-- language is required, others fall back to it.
--
-- Additive only.

CREATE TABLE modules (
    key          text PRIMARY KEY CHECK (key ~ '^[a-z][a-z0-9_]{1,39}$'),
    name         jsonb NOT NULL CHECK (jsonb_typeof(name) = 'object'),
    description  jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(description) = 'object'),
    shipped      boolean NOT NULL DEFAULT false,
    available    boolean NOT NULL DEFAULT true,
    sort_order   integer NOT NULL DEFAULT 0,
    updated_at   timestamptz NOT NULL DEFAULT now(),
    updated_by   uuid REFERENCES users (id) ON DELETE SET NULL
);

-- The roadmap's modules. None ships yet: each one's migration sets
-- `shipped` when its code arrives.
INSERT INTO modules (key, name, description, sort_order) VALUES
    ('doots',
     '{"en": "Doots", "bn-BD": "দূত"}',
     '{"en": "Configurable AI agents your team chats with.", "bn-BD": "কনফিগারযোগ্য এআই এজেন্ট, যাদের সাথে আপনার দল চ্যাট করে।"}',
     1),
    ('knowledge',
     '{"en": "Knowledge", "bn-BD": "জ্ঞানভান্ডার"}',
     '{"en": "Upload documents so doots answer from them, with sources.", "bn-BD": "ডকুমেন্ট আপলোড করুন, যাতে দূতেরা সূত্রসহ সেখান থেকে উত্তর দেয়।"}',
     2),
    ('workflows',
     '{"en": "Workflows", "bn-BD": "ওয়ার্কফ্লো"}',
     '{"en": "Chain doots into multi-step work that runs on a schedule.", "bn-BD": "দূতদের একাধিক ধাপের কাজে যুক্ত করুন, যা সময়সূচি অনুযায়ী চলে।"}',
     3),
    ('tools',
     '{"en": "Tools", "bn-BD": "টুলস"}',
     '{"en": "Connect doots to your accounts and approved websites.", "bn-BD": "দূতদের আপনার অ্যাকাউন্ট ও অনুমোদিত ওয়েবসাইটের সাথে যুক্ত করুন।"}',
     4),
    ('monitoring',
     '{"en": "Monitoring", "bn-BD": "মনিটরিং"}',
     '{"en": "Traces, costs and alerts for every run.", "bn-BD": "প্রতিটি রানের ট্রেস, খরচ ও সতর্কবার্তা।"}',
     5);

CREATE TABLE bundles (
    id          uuid PRIMARY KEY,
    key         text NOT NULL UNIQUE CHECK (key ~ '^[a-z0-9](?:[a-z0-9-]{0,38}[a-z0-9])?$'),
    name        jsonb NOT NULL CHECK (jsonb_typeof(name) = 'object'),
    description jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(description) = 'object'),
    -- Archived bundles can't be given any more; organizations keep them.
    status      text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'archived')),
    is_default  boolean NOT NULL DEFAULT false,
    sort_order  integer NOT NULL DEFAULT 0,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    updated_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    CHECK (status = 'active' OR NOT is_default)
);

CREATE TABLE bundle_modules (
    bundle_id  uuid NOT NULL REFERENCES bundles (id) ON DELETE CASCADE,
    module_key text NOT NULL REFERENCES modules (key),
    PRIMARY KEY (bundle_id, module_key)
);

CREATE TABLE tenant_bundles (
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    bundle_id  uuid NOT NULL REFERENCES bundles (id),
    -- `default` when given at sign-up, `staff` from the Admin Portal;
    -- billing adds its own source in step 5.
    source     text NOT NULL CHECK (source IN ('default', 'staff')),
    created_at timestamptz NOT NULL DEFAULT now(),
    created_by uuid REFERENCES users (id) ON DELETE SET NULL,
    PRIMARY KEY (tenant_id, bundle_id)
);

CREATE TABLE tenant_modules (
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    module_key text NOT NULL REFERENCES modules (key),
    source     text NOT NULL CHECK (source IN ('staff')),
    created_at timestamptz NOT NULL DEFAULT now(),
    created_by uuid REFERENCES users (id) ON DELETE SET NULL,
    PRIMARY KEY (tenant_id, module_key)
);

-- The customer side reads the catalogue, and only its own organization's
-- bundles and modules. It adds default bundles to an organization it is
-- creating, and nothing else.
GRANT SELECT ON modules, bundles, bundle_modules TO dhabok_app;
GRANT SELECT ON tenant_bundles, tenant_modules TO dhabok_app;
GRANT INSERT ON tenant_bundles TO dhabok_app;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['tenant_bundles', 'tenant_modules'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format(
            'CREATE POLICY %I ON %I TO dhabok_app USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id())',
            t || '_tenant_isolation', t);
        EXECUTE format('CREATE POLICY %I ON %I TO dhabok_admin USING (true) WITH CHECK (true)',
            t || '_admin', t);
    END LOOP;
END
$$;
-- New organizations may only receive default bundles.
CREATE POLICY tenant_bundles_default_only ON tenant_bundles AS RESTRICTIVE FOR INSERT TO dhabok_app
    WITH CHECK (source = 'default'
                AND EXISTS (SELECT 1 FROM bundles b WHERE b.id = bundle_id AND b.is_default));

-- The admin side manages all of it.
GRANT SELECT ON modules, bundles, bundle_modules, tenant_bundles, tenant_modules TO dhabok_admin;
GRANT UPDATE (name, description, available, sort_order, updated_at, updated_by) ON modules TO dhabok_admin;
GRANT INSERT, UPDATE ON bundles TO dhabok_admin;
GRANT INSERT, DELETE ON bundle_modules, tenant_bundles, tenant_modules TO dhabok_admin;

-- Staff permissions for the catalogue and bundles. Giving bundles to an
-- organization uses admin.tenants.manage.
INSERT INTO permissions (key, scope) VALUES
    ('admin.modules.read', 'platform'),
    ('admin.modules.manage', 'platform');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('platform_owner', 'admin.modules.read'), ('platform_owner', 'admin.modules.manage'),
    ('platform_admin', 'admin.modules.read'), ('platform_admin', 'admin.modules.manage'),
    ('billing_admin', 'admin.modules.read'), ('billing_admin', 'admin.modules.manage'),
    ('security_admin', 'admin.modules.read'),
    ('support_operator', 'admin.modules.read');
