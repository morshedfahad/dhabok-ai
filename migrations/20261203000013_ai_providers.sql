-- Roadmap step 4, part A: AI providers, models and usage.
--
-- 1. The agent module's key becomes `agents` (it was `doots`), to match the
--    product's name for it: "Agents" / "এজেন্ট". Display names are updated
--    only where staff haven't changed them.
-- 2. `ai_providers`: a connection staff set up in the Admin Portal. The API
--    key is sealed with the master key (AES-256-GCM) and never returned.
-- 3. `ai_models`: a provider's deployment that agents may use, with its
--    limits and provider prices (US dollars per million tokens, used for
--    cost tracking; customer credits come with billing, step 5). One model
--    can be the default.
-- 4. `ai_usage`: every call, append-only: tokens, provider cost, latency,
--    outcome. Rows for an organization's calls carry its tenant_id.
--
-- Additive, except the module key rename above.

-- 1. doots → agents. Foreign keys don't cascade, so copy, repoint, drop.
INSERT INTO modules (key, name, description, shipped, available, sort_order, updated_at, updated_by)
SELECT 'agents',
       CASE WHEN name = '{"en": "Doots", "bn-BD": "দূত"}'::jsonb
            THEN '{"en": "Agents", "bn-BD": "এজেন্ট"}'::jsonb ELSE name END,
       CASE WHEN description = '{"en": "Configurable AI agents your team chats with.", "bn-BD": "কনফিগারযোগ্য এআই এজেন্ট, যাদের সাথে আপনার দল চ্যাট করে।"}'::jsonb
            THEN '{"en": "AI agents your team sets up and chats with.", "bn-BD": "এআই এজেন্ট, যাদের আপনার দল সেট আপ করে এবং যাদের সাথে চ্যাট করে।"}'::jsonb
            ELSE description END,
       shipped, available, sort_order, updated_at, updated_by
  FROM modules WHERE key = 'doots';
UPDATE bundle_modules SET module_key = 'agents' WHERE module_key = 'doots';
UPDATE tenant_modules SET module_key = 'agents' WHERE module_key = 'doots';
DELETE FROM modules WHERE key = 'doots';
-- Other modules' seeded descriptions said "doots".
UPDATE modules SET description = v.new
  FROM (VALUES
    ('knowledge',
     '{"en": "Upload documents so doots answer from them, with sources.", "bn-BD": "ডকুমেন্ট আপলোড করুন, যাতে দূতেরা সূত্রসহ সেখান থেকে উত্তর দেয়।"}'::jsonb,
     '{"en": "Upload documents so agents answer from them, with sources.", "bn-BD": "ডকুমেন্ট আপলোড করুন, যাতে এজেন্টরা সূত্রসহ সেখান থেকে উত্তর দেয়।"}'::jsonb),
    ('workflows',
     '{"en": "Chain doots into multi-step work that runs on a schedule.", "bn-BD": "দূতদের একাধিক ধাপের কাজে যুক্ত করুন, যা সময়সূচি অনুযায়ী চলে।"}'::jsonb,
     '{"en": "Chain agents into multi-step work that runs on a schedule.", "bn-BD": "এজেন্টদের একাধিক ধাপের কাজে যুক্ত করুন, যা সময়সূচি অনুযায়ী চলে।"}'::jsonb),
    ('tools',
     '{"en": "Connect doots to your accounts and approved websites.", "bn-BD": "দূতদের আপনার অ্যাকাউন্ট ও অনুমোদিত ওয়েবসাইটের সাথে যুক্ত করুন।"}'::jsonb,
     '{"en": "Connect agents to your accounts and approved websites.", "bn-BD": "এজেন্টদের আপনার অ্যাকাউন্ট ও অনুমোদিত ওয়েবসাইটের সাথে যুক্ত করুন।"}'::jsonb)
  ) AS v(key, old, new)
 WHERE modules.key = v.key AND modules.description = v.old;

-- 2. Providers.
CREATE TABLE ai_providers (
    id           uuid PRIMARY KEY,
    kind         text NOT NULL CHECK (kind IN ('azure_openai')),
    name         text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    endpoint     text NOT NULL CHECK (char_length(endpoint) BETWEEN 8 AND 200),
    -- NULL: the provider's v1 API; otherwise a dated API version.
    api_version  text CHECK (api_version ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}(-preview)?$'),
    key_sealed   bytea NOT NULL,
    enabled      boolean NOT NULL DEFAULT true,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    updated_by   uuid REFERENCES users (id) ON DELETE SET NULL
);

-- 3. Models.
CREATE TABLE ai_models (
    id                 uuid PRIMARY KEY,
    provider_id        uuid NOT NULL REFERENCES ai_providers (id),
    -- The provider's deployment name, as sent in requests.
    deployment         text NOT NULL CHECK (deployment ~ '^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$'),
    name               text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    enabled            boolean NOT NULL DEFAULT true,
    is_default         boolean NOT NULL DEFAULT false,
    input_price        numeric(12, 6) NOT NULL DEFAULT 0 CHECK (input_price >= 0),
    output_price       numeric(12, 6) NOT NULL DEFAULT 0 CHECK (output_price >= 0),
    max_output_tokens  integer NOT NULL DEFAULT 4000 CHECK (max_output_tokens BETWEEN 16 AND 128000),
    sort_order         integer NOT NULL DEFAULT 0,
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now(),
    updated_by         uuid REFERENCES users (id) ON DELETE SET NULL,
    UNIQUE (provider_id, deployment),
    CHECK (enabled OR NOT is_default)
);
CREATE UNIQUE INDEX ai_models_one_default ON ai_models (is_default) WHERE is_default;

-- 4. Usage.
CREATE TABLE ai_usage (
    id             uuid PRIMARY KEY,
    created_at     timestamptz NOT NULL DEFAULT now(),
    model_id       uuid NOT NULL REFERENCES ai_models (id),
    tenant_id      uuid REFERENCES tenants (id),
    workspace_id   uuid,
    user_id        uuid REFERENCES users (id) ON DELETE SET NULL,
    purpose        text NOT NULL CHECK (purpose IN ('test', 'agent')),
    input_tokens   integer NOT NULL CHECK (input_tokens >= 0),
    output_tokens  integer NOT NULL CHECK (output_tokens >= 0),
    cost_usd       numeric(18, 8) NOT NULL CHECK (cost_usd >= 0),
    latency_ms     integer NOT NULL CHECK (latency_ms >= 0),
    status         text NOT NULL CHECK (status IN ('ok', 'error')),
    error_code     text CHECK (char_length(error_code) <= 64),
    CHECK ((status = 'ok') = (error_code IS NULL)),
    CHECK ((purpose = 'agent') = (tenant_id IS NOT NULL))
);
CREATE INDEX ai_usage_created ON ai_usage (created_at DESC);
CREATE INDEX ai_usage_tenant ON ai_usage (tenant_id, created_at DESC) WHERE tenant_id IS NOT NULL;
CREATE INDEX ai_usage_model ON ai_usage (model_id, created_at DESC);

ALTER TABLE ai_usage ENABLE ROW LEVEL SECURITY;
ALTER TABLE ai_usage FORCE ROW LEVEL SECURITY;
CREATE POLICY ai_usage_tenant_isolation ON ai_usage TO dhabok_app
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
CREATE POLICY ai_usage_admin ON ai_usage TO dhabok_admin USING (true) WITH CHECK (true);

-- The customer side reads the model list and records its own organization's
-- calls (agents, part C). It can't read provider keys.
GRANT SELECT ON ai_models TO dhabok_app;
GRANT SELECT, INSERT ON ai_usage TO dhabok_app;

-- The admin side manages providers and models and reads all usage. Usage is
-- append-only for everyone.
GRANT SELECT, INSERT, UPDATE ON ai_providers, ai_models TO dhabok_admin;
GRANT SELECT, INSERT ON ai_usage TO dhabok_admin;

INSERT INTO permissions (key, scope) VALUES
    ('admin.ai.read', 'platform'),
    ('admin.ai.manage', 'platform');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('platform_owner', 'admin.ai.read'), ('platform_owner', 'admin.ai.manage'),
    ('platform_admin', 'admin.ai.read'), ('platform_admin', 'admin.ai.manage'),
    ('billing_admin', 'admin.ai.read'),
    ('security_admin', 'admin.ai.read'),
    ('support_operator', 'admin.ai.read');
