-- Workforce Phase 3: capability registry and agent roles.
--
-- 1. `capabilities`: what an agent can do, as data (never a list in code).
--    Platform capabilities (tenant_id NULL) are set up by staff in the Admin
--    Portal and visible to every organization; an organization's own
--    capabilities (tenant_id set) are private to it. A capability may name
--    the tools that provide it and may require a person's approval on use.
-- 2. Agent versions gain a role, goal and background (free text), the
--    capabilities the agent offers, and a kind: `permanent` (a reusable
--    identity) or `temporary` (configured for one objective, kept for
--    history). Existing versions become permanent with no capabilities, so
--    they work exactly as before.
-- 3. A starter set of platform capabilities, editable and archivable by
--    staff. Nothing in code depends on these keys.
--
-- Additive only.

-- 1. Capabilities.
CREATE TABLE capabilities (
    id                uuid PRIMARY KEY,
    -- NULL: a platform capability every organization sees.
    tenant_id         uuid REFERENCES tenants (id) ON DELETE CASCADE,
    key               text NOT NULL CHECK (key ~ '^[a-z][a-z0-9_]{0,30}(\.[a-z][a-z0-9_]{0,30})?$'),
    name              jsonb NOT NULL CHECK (jsonb_typeof(name) = 'object'),
    description       jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(description) = 'object'),
    -- Tools that provide it; empty for skills the model has on its own.
    tool_ids          uuid[] NOT NULL DEFAULT '{}',
    -- Every use waits for a person's approval (enforced by the runtime).
    requires_approval boolean NOT NULL DEFAULT false,
    status            text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'archived')),
    sort_order        integer NOT NULL DEFAULT 0,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    updated_by        uuid REFERENCES users (id) ON DELETE SET NULL
);
CREATE UNIQUE INDEX capabilities_platform_key ON capabilities (key) WHERE tenant_id IS NULL;
CREATE UNIQUE INDEX capabilities_tenant_key ON capabilities (tenant_id, key) WHERE tenant_id IS NOT NULL;

-- 3. Starter platform capabilities (before row-level security, as the owner).
INSERT INTO capabilities (id, key, name, description, sort_order) VALUES
    (gen_random_uuid(), 'research.web',
     '{"en": "Web research", "bn-BD": "ওয়েব গবেষণা"}',
     '{"en": "Finds and summarises information from allowed web pages.", "bn-BD": "অনুমোদিত ওয়েব পেজ থেকে তথ্য খুঁজে সারাংশ করে।"}', 10),
    (gen_random_uuid(), 'content.write',
     '{"en": "Writing", "bn-BD": "লেখা"}',
     '{"en": "Drafts articles, emails, posts and other text.", "bn-BD": "প্রবন্ধ, ইমেইল, পোস্ট ও অন্যান্য লেখার খসড়া করে।"}', 20),
    (gen_random_uuid(), 'content.translate',
     '{"en": "Translation", "bn-BD": "অনুবাদ"}',
     '{"en": "Translates text between languages.", "bn-BD": "এক ভাষা থেকে অন্য ভাষায় অনুবাদ করে।"}', 30),
    (gen_random_uuid(), 'analysis.data',
     '{"en": "Data analysis", "bn-BD": "ডেটা বিশ্লেষণ"}',
     '{"en": "Reads tables and numbers and explains what they show.", "bn-BD": "টেবিল ও সংখ্যা পড়ে তার অর্থ ব্যাখ্যা করে।"}', 40),
    (gen_random_uuid(), 'planning.project',
     '{"en": "Project planning", "bn-BD": "প্রকল্প পরিকল্পনা"}',
     '{"en": "Breaks goals into steps, timelines and responsibilities.", "bn-BD": "লক্ষ্যকে ধাপ, সময়সূচি ও দায়িত্বে ভাগ করে।"}', 50),
    (gen_random_uuid(), 'support.answer',
     '{"en": "Customer support", "bn-BD": "গ্রাহক সহায়তা"}',
     '{"en": "Answers customer questions from the organization''s knowledge.", "bn-BD": "প্রতিষ্ঠানের তথ্য থেকে গ্রাহকের প্রশ্নের উত্তর দেয়।"}', 60),
    (gen_random_uuid(), 'teaching.tutor',
     '{"en": "Tutoring", "bn-BD": "টিউটরিং"}',
     '{"en": "Explains topics, sets practice and gives feedback.", "bn-BD": "বিষয় ব্যাখ্যা করে, অনুশীলন দেয় ও মতামত জানায়।"}', 70),
    (gen_random_uuid(), 'review.quality',
     '{"en": "Quality review", "bn-BD": "মান যাচাই"}',
     '{"en": "Checks work against requirements and lists problems.", "bn-BD": "চাহিদা অনুযায়ী কাজ যাচাই করে সমস্যার তালিকা দেয়।"}', 80);

ALTER TABLE capabilities ENABLE ROW LEVEL SECURITY;
ALTER TABLE capabilities FORCE ROW LEVEL SECURITY;
-- Organizations see platform capabilities and their own.
CREATE POLICY capabilities_app_read ON capabilities FOR SELECT TO dhabok_app
    USING (tenant_id IS NULL OR tenant_id = app_tenant_id());
-- Staff manage platform capabilities only; organizations' own stay private.
CREATE POLICY capabilities_admin ON capabilities TO dhabok_admin
    USING (tenant_id IS NULL) WITH CHECK (tenant_id IS NULL);
GRANT SELECT ON capabilities TO dhabok_app;
GRANT SELECT, INSERT, UPDATE ON capabilities TO dhabok_admin;

-- 2. Agent roles.
ALTER TABLE agent_versions
    ADD COLUMN role text NOT NULL DEFAULT '' CHECK (char_length(role) <= 100),
    ADD COLUMN goal text NOT NULL DEFAULT '' CHECK (char_length(goal) <= 1000),
    ADD COLUMN background text NOT NULL DEFAULT '' CHECK (char_length(background) <= 2000),
    ADD COLUMN capability_keys text[] NOT NULL DEFAULT '{}'
        CHECK (cardinality(capability_keys) <= 20),
    ADD COLUMN kind text NOT NULL DEFAULT 'permanent' CHECK (kind IN ('permanent', 'temporary'));

-- How many agents (current versions) offer a platform capability, across
-- organizations: a number only, for the Admin Portal.
CREATE FUNCTION capability_agent_count(p_key text) RETURNS bigint
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT count(*) FROM agents a
      JOIN agent_versions v ON v.agent_id = a.id AND v.version = a.current_version
     WHERE p_key = ANY (v.capability_keys)
$$;
REVOKE ALL ON FUNCTION capability_agent_count(text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION capability_agent_count(text) TO dhabok_admin;
