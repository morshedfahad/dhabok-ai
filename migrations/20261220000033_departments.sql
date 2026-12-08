-- Workforce Phase 7: departments.
--
-- 1. `department_templates` (platform): starting points staff publish from
--    the Admin Portal: a name, a description and suggested roles (each a
--    name, role, goal, background and capability keys; the first role leads).
--    Nine editable seed rows; nothing in code depends on them.
-- 2. `departments` (organization): a workspace's teams, from a template or
--    blank, with responsibilities in the organization's own words.
-- 3. `department_members`: which agents are in a department, their title and
--    whom they report to. Builds the org chart. An agent may be in several.
-- 4. Permissions `department.read` and `department.manage`.
--
-- Additive only.

-- 1. Templates.
CREATE TABLE department_templates (
    id          uuid PRIMARY KEY,
    name        jsonb NOT NULL CHECK (jsonb_typeof(name) = 'object'),
    description jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(description) = 'object'),
    roles       jsonb NOT NULL DEFAULT '[]'::jsonb
                CHECK (jsonb_typeof(roles) = 'array' AND jsonb_array_length(roles) <= 12),
    status      text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'archived')),
    sort_order  integer NOT NULL DEFAULT 0,
    version     integer NOT NULL DEFAULT 1 CHECK (version >= 1),
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    updated_by  uuid REFERENCES users (id) ON DELETE SET NULL
);

INSERT INTO department_templates (id, name, description, roles, sort_order) VALUES
    (gen_random_uuid(), '{"en": "Education", "bn-BD": "শিক্ষা"}',
     '{"en": "Courses, lessons, practice and student support.", "bn-BD": "কোর্স, পাঠ, অনুশীলন ও শিক্ষার্থী সহায়তা।"}',
     '[{"name": "Head of Education", "role": "Education Lead", "goal": "Plan courses that help students reach their goals.", "background": "Experienced teacher and curriculum planner.", "capability_keys": ["planning.project", "teaching.tutor", "review.quality"]}, {"name": "Course Designer", "role": "Course Designer", "goal": "Turn topics into clear lessons and practice sets.", "background": "Writes lessons, exercises and answer keys.", "capability_keys": ["content.write", "teaching.tutor"]}, {"name": "Student Tutor", "role": "Tutor", "goal": "Explain topics and give feedback on students'' work.", "background": "Patient tutor who checks understanding.", "capability_keys": ["teaching.tutor", "support.answer"]}]', 10),
    (gen_random_uuid(), '{"en": "Marketing", "bn-BD": "মার্কেটিং"}',
     '{"en": "Campaigns, content and audience research.", "bn-BD": "ক্যাম্পেইন, কনটেন্ট ও দর্শক গবেষণা।"}',
     '[{"name": "Marketing Manager", "role": "Marketing Manager", "goal": "Plan campaigns that reach the right people.", "background": "Plans campaigns and measures results.", "capability_keys": ["planning.project", "analysis.data", "review.quality"]}, {"name": "Content Writer", "role": "Content Writer", "goal": "Write posts, emails and pages in the brand''s voice.", "background": "Clear, persuasive writer.", "capability_keys": ["content.write", "content.translate"]}, {"name": "Market Researcher", "role": "Market Researcher", "goal": "Find out what customers and competitors do.", "background": "Researches markets from public sources.", "capability_keys": ["research.web", "analysis.data"]}]', 20),
    (gen_random_uuid(), '{"en": "Customer Service", "bn-BD": "গ্রাহক সেবা"}',
     '{"en": "Answers customers and keeps them happy.", "bn-BD": "গ্রাহকদের উত্তর দেয় ও সন্তুষ্ট রাখে।"}',
     '[{"name": "Support Lead", "role": "Support Lead", "goal": "Keep answers accurate, kind and fast.", "background": "Reviews answers and improves help content.", "capability_keys": ["support.answer", "review.quality"]}, {"name": "Support Agent", "role": "Support Agent", "goal": "Answer customer questions from the organization''s knowledge.", "background": "Friendly, precise and honest about what it doesn''t know.", "capability_keys": ["support.answer", "content.translate"]}]', 30),
    (gen_random_uuid(), '{"en": "Software Development", "bn-BD": "সফটওয়্যার উন্নয়ন"}',
     '{"en": "Specifications, code reviews and technical writing.", "bn-BD": "স্পেসিফিকেশন, কোড পর্যালোচনা ও কারিগরি লেখা।"}',
     '[{"name": "Tech Lead", "role": "Tech Lead", "goal": "Break features into clear technical tasks.", "background": "Senior engineer who plans and reviews.", "capability_keys": ["planning.project", "review.quality"]}, {"name": "Technical Writer", "role": "Technical Writer", "goal": "Write specifications and documentation.", "background": "Explains technical work plainly.", "capability_keys": ["content.write"]}, {"name": "Code Reviewer", "role": "Code Reviewer", "goal": "Check designs and code against requirements.", "background": "Careful reviewer who lists concrete problems.", "capability_keys": ["review.quality", "analysis.data"]}]', 40),
    (gen_random_uuid(), '{"en": "Research", "bn-BD": "গবেষণা"}',
     '{"en": "Finding, checking and summarising information.", "bn-BD": "তথ্য খোঁজা, যাচাই ও সারাংশ করা।"}',
     '[{"name": "Research Lead", "role": "Research Lead", "goal": "Plan research questions and check findings.", "background": "Plans studies and weighs sources.", "capability_keys": ["planning.project", "review.quality"]}, {"name": "Researcher", "role": "Researcher", "goal": "Find and summarise reliable information.", "background": "Cites sources and separates fact from opinion.", "capability_keys": ["research.web", "analysis.data", "content.write"]}]', 50),
    (gen_random_uuid(), '{"en": "Sales", "bn-BD": "বিক্রয়"}',
     '{"en": "Leads, proposals and follow-ups.", "bn-BD": "লিড, প্রস্তাব ও ফলো-আপ।"}',
     '[{"name": "Sales Manager", "role": "Sales Manager", "goal": "Plan how to reach and win customers.", "background": "Plans pipelines and reviews proposals.", "capability_keys": ["planning.project", "analysis.data"]}, {"name": "Sales Writer", "role": "Sales Writer", "goal": "Write proposals and follow-up messages.", "background": "Writes clear offers that answer customer needs.", "capability_keys": ["content.write", "research.web"]}]', 60),
    (gen_random_uuid(), '{"en": "Finance", "bn-BD": "অর্থ"}',
     '{"en": "Budgets, reports and numbers explained.", "bn-BD": "বাজেট, প্রতিবেদন ও সংখ্যার ব্যাখ্যা।"}',
     '[{"name": "Finance Lead", "role": "Finance Lead", "goal": "Keep budgets realistic and reports correct.", "background": "Plans budgets and checks figures.", "capability_keys": ["analysis.data", "planning.project", "review.quality"]}, {"name": "Financial Analyst", "role": "Financial Analyst", "goal": "Explain what the numbers show.", "background": "Reads tables and writes short reports.", "capability_keys": ["analysis.data", "content.write"]}]', 70),
    (gen_random_uuid(), '{"en": "Operations", "bn-BD": "অপারেশনস"}',
     '{"en": "Processes, schedules and checklists.", "bn-BD": "প্রক্রিয়া, সময়সূচি ও চেকলিস্ট।"}',
     '[{"name": "Operations Manager", "role": "Operations Manager", "goal": "Make work run smoothly and on time.", "background": "Designs processes and schedules.", "capability_keys": ["planning.project", "review.quality"]}, {"name": "Operations Assistant", "role": "Operations Assistant", "goal": "Write checklists, procedures and status reports.", "background": "Organised and precise.", "capability_keys": ["content.write", "analysis.data"]}]', 80),
    (gen_random_uuid(), '{"en": "Voice AI", "bn-BD": "ভয়েস এআই"}',
     '{"en": "Scripts and answers for phone and voice channels.", "bn-BD": "ফোন ও ভয়েস চ্যানেলের জন্য স্ক্রিপ্ট ও উত্তর।"}',
     '[{"name": "Voice Lead", "role": "Voice Lead", "goal": "Keep voice answers short, clear and on brand.", "background": "Designs call flows and reviews scripts.", "capability_keys": ["planning.project", "review.quality"]}, {"name": "Voice Script Writer", "role": "Voice Script Writer", "goal": "Write natural spoken scripts and answers.", "background": "Writes for the ear in English and Bangla.", "capability_keys": ["content.write", "content.translate", "support.answer"]}]', 90);

GRANT SELECT ON department_templates TO dhabok_app;
GRANT SELECT, INSERT, UPDATE ON department_templates TO dhabok_admin;

-- 2. Departments.
CREATE TABLE departments (
    id               uuid PRIMARY KEY,
    tenant_id        uuid NOT NULL,
    workspace_id     uuid NOT NULL,
    name             text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    description      text NOT NULL DEFAULT '' CHECK (char_length(description) <= 1000),
    responsibilities text NOT NULL DEFAULT '' CHECK (char_length(responsibilities) <= 4000),
    template_id      uuid REFERENCES department_templates (id) ON DELETE SET NULL,
    status           text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'archived')),
    created_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE,
    UNIQUE (tenant_id, id)
);
CREATE UNIQUE INDEX departments_name ON departments (tenant_id, workspace_id, lower(name));

-- 3. Members.
CREATE TABLE department_members (
    tenant_id     uuid NOT NULL,
    department_id uuid NOT NULL,
    agent_id      uuid NOT NULL,
    title         text NOT NULL DEFAULT '' CHECK (char_length(title) <= 100),
    -- Another member of the same department (checked by the application).
    reports_to    uuid CHECK (reports_to IS NULL OR reports_to <> agent_id),
    sort_order    integer NOT NULL DEFAULT 0,
    created_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (department_id, agent_id),
    FOREIGN KEY (tenant_id, department_id) REFERENCES departments (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, agent_id) REFERENCES agents (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX department_members_agent ON department_members (tenant_id, agent_id);

ALTER TABLE departments ENABLE ROW LEVEL SECURITY;
ALTER TABLE departments FORCE ROW LEVEL SECURITY;
CREATE POLICY departments_tenant_isolation ON departments
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
ALTER TABLE department_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE department_members FORCE ROW LEVEL SECURITY;
CREATE POLICY department_members_tenant_isolation ON department_members
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON departments, department_members TO dhabok_app;

-- 4. Permissions.
INSERT INTO permissions (key) VALUES ('department.read'), ('department.manage');
INSERT INTO role_permissions (role_key, permission_key) VALUES
    ('tenant_owner', 'department.read'), ('tenant_owner', 'department.manage'),
    ('workspace_admin', 'department.read'), ('workspace_admin', 'department.manage'),
    ('developer', 'department.read'), ('developer', 'department.manage'),
    ('builder', 'department.read'), ('builder', 'department.manage'),
    ('team_manager', 'department.read'),
    ('member', 'department.read'),
    ('operator', 'department.read'),
    ('auditor', 'department.read'),
    ('reviewer', 'department.read');

-- How many departments started from a template, across organizations: a
-- number only, for the Admin Portal.
CREATE FUNCTION department_template_count(p_template uuid) RETURNS bigint
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT count(*) FROM departments WHERE template_id = p_template
$$;
REVOKE ALL ON FUNCTION department_template_count(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION department_template_count(uuid) TO dhabok_admin;
