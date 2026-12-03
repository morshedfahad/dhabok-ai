-- Phase 2, slice 3, part C3: branding managed in the Admin Portal.
--
-- Brand colours are a row in `platform_settings` (key `branding`). Logos are
-- small images kept in the database, so they need no public file storage:
-- the API serves them at /api/v1/site/logo/{light|dark}. The admin module
-- checks each file's real type and refuses scripts in SVG files; the size
-- and type limits are repeated here as a last line of defence.
--
-- Additive only.

CREATE TABLE site_assets (
    key          text PRIMARY KEY CHECK (key IN ('logo_light', 'logo_dark')),
    content_type text NOT NULL CHECK (content_type IN ('image/png', 'image/webp', 'image/svg+xml')),
    data         bytea NOT NULL CHECK (octet_length(data) BETWEEN 1 AND 262144),
    sha256       bytea NOT NULL CHECK (octet_length(sha256) = 32),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    updated_by   uuid REFERENCES users (id) ON DELETE SET NULL
);

GRANT SELECT ON site_assets TO dhabok_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON site_assets TO dhabok_admin;
