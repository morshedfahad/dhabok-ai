-- Roadmap step 8, part B: connecting an organization's Google account.
--
-- 1. `oauth_clients`: the platform's Google OAuth client, entered by staff
--    in the Admin Portal (client ID, and the secret sealed with the master
--    key). Customers never read it.
-- 2. `google_connections`: one Google account per organization, connected
--    by an owner. The refresh token (and the latest access token) are
--    sealed, bound to the connection; only read-only scopes are asked for.
-- 3. Tools gain a kind: `http` (part A) or one of the built-in Google tools,
--    which use the organization's connection. They are added switched off;
--    staff switch them on in Admin → Tools.
-- 4. Permission `connection.manage` (organization owners).
--
-- Additive only.

-- 1.
CREATE TABLE oauth_clients (
    provider      text PRIMARY KEY CHECK (provider IN ('google')),
    client_id     text NOT NULL CHECK (char_length(client_id) BETWEEN 1 AND 300),
    secret_sealed bytea NOT NULL,
    enabled       boolean NOT NULL DEFAULT false,
    updated_at    timestamptz NOT NULL DEFAULT now(),
    updated_by    uuid REFERENCES users (id) ON DELETE SET NULL
);
GRANT SELECT, INSERT, UPDATE ON oauth_clients TO dhabok_admin;

-- 2.
CREATE TABLE google_connections (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL UNIQUE REFERENCES tenants (id) ON DELETE CASCADE,
    google_email    text NOT NULL CHECK (char_length(google_email) BETWEEN 3 AND 320),
    scopes          text NOT NULL DEFAULT '',
    refresh_sealed  bytea NOT NULL,
    access_sealed   bytea,
    access_expires_at timestamptz,
    -- `ok`, or `needs_reconnect` after Google refused the refresh token.
    status          text NOT NULL DEFAULT 'ok' CHECK (status IN ('ok', 'needs_reconnect')),
    connected_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE google_connections ENABLE ROW LEVEL SECURITY;
ALTER TABLE google_connections FORCE ROW LEVEL SECURITY;
CREATE POLICY google_connections_tenant_isolation ON google_connections
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON google_connections TO dhabok_app;

-- 3.
ALTER TABLE tools ADD COLUMN kind text NOT NULL DEFAULT 'http'
    CHECK (kind IN ('http', 'google_calendar_events', 'google_drive_search', 'google_drive_read'));
GRANT SELECT (kind) ON tools TO dhabok_app;
INSERT INTO tools (id, key, kind, name, summary, description, method, url_template, parameters, sort_order)
VALUES
    (gen_random_uuid(), 'google_calendar_events', 'google_calendar_events',
     '{"en": "Google Calendar", "bn-BD": "গুগল ক্যালেন্ডার"}',
     '{"en": "Reads upcoming events from the connected Google calendar.", "bn-BD": "সংযুক্ত গুগল ক্যালেন্ডার থেকে আসন্ন ইভেন্ট পড়ে।"}',
     'Lists upcoming events in the organization''s connected Google Calendar (primary calendar), soonest first. Use it for questions about schedules, meetings and free time.',
     'GET', 'https://www.googleapis.com/calendar/v3',
     '[{"name": "days", "type": "integer", "description": "How many days ahead to look, 1 to 60 (default 7).", "required": false},
       {"name": "query", "type": "string", "description": "Only events whose text matches these words.", "required": false}]',
     100),
    (gen_random_uuid(), 'google_drive_search', 'google_drive_search',
     '{"en": "Google Drive search", "bn-BD": "গুগল ড্রাইভ খোঁজা"}',
     '{"en": "Finds files in the connected Google Drive.", "bn-BD": "সংযুক্ত গুগল ড্রাইভে ফাইল খোঁজে।"}',
     'Searches the organization''s connected Google Drive by words in file names and contents. Returns up to 10 files with their IDs; read one with google_drive_read.',
     'GET', 'https://www.googleapis.com/drive/v3',
     '[{"name": "query", "type": "string", "description": "Words to look for.", "required": true}]',
     101),
    (gen_random_uuid(), 'google_drive_read', 'google_drive_read',
     '{"en": "Google Drive reader", "bn-BD": "গুগল ড্রাইভ পড়া"}',
     '{"en": "Reads the text of a file in the connected Google Drive.", "bn-BD": "সংযুক্ত গুগল ড্রাইভের একটি ফাইলের লেখা পড়ে।"}',
     'Reads the text of one file in the organization''s connected Google Drive (Google Docs, Sheets as CSV, Slides, and plain text files), by the ID google_drive_search returned.',
     'GET', 'https://www.googleapis.com/drive/v3',
     '[{"name": "file_id", "type": "string", "description": "The file ID from google_drive_search.", "required": true}]',
     102)
ON CONFLICT (key) DO NOTHING;

-- 4.
INSERT INTO permissions (key) VALUES ('connection.manage');
INSERT INTO role_permissions (role_key, permission_key) VALUES ('tenant_owner', 'connection.manage');
