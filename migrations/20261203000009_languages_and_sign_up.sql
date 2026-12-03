-- Phase 2, slice 3, part C2: languages and the sign-up policy, managed in the
-- Admin Portal.
--
-- 1. `locales`: the language catalogue. Staff turn languages on or off and
--    choose the default. A language can only be offered where the apps ship
--    its translations; new codes arrive with those translations (migrations).
--    The fixed `CHECK (locale IN ('en', 'bn-BD'))` lists become foreign keys,
--    so existing rows stay valid and the list lives in one place.
-- 2. The sign-up policy is a row in `platform_settings` (key `sign_up`); the
--    default, with no row, is open sign-up.
--
-- Additive except for the three CHECK constraints, which the foreign keys
-- replace with the same allowed values.

CREATE TABLE locales (
    -- BCP 47 tag, like `en` or `bn-BD`.
    code         text PRIMARY KEY CHECK (code ~ '^[a-z]{2,3}(-[A-Za-z0-9]{2,8})*$'),
    english_name text NOT NULL,
    native_name  text NOT NULL,
    enabled      boolean NOT NULL DEFAULT false,
    is_default   boolean NOT NULL DEFAULT false,
    sort_order   integer NOT NULL DEFAULT 0,
    updated_at   timestamptz NOT NULL DEFAULT now(),
    updated_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    -- The default language is always on.
    CHECK (enabled OR NOT is_default)
);
-- Exactly one default (at most one here; the admin module keeps one).
CREATE UNIQUE INDEX locales_single_default ON locales (is_default) WHERE is_default;

INSERT INTO locales (code, english_name, native_name, enabled, is_default, sort_order) VALUES
    ('en', 'English', 'English', true, true, 1),
    ('bn-BD', 'Bangla (Bangladesh)', 'বাংলা', true, false, 2);

ALTER TABLE users DROP CONSTRAINT users_locale_check,
    ADD CONSTRAINT users_locale_fkey FOREIGN KEY (locale) REFERENCES locales (code);
ALTER TABLE email_templates DROP CONSTRAINT email_templates_locale_check,
    ADD CONSTRAINT email_templates_locale_fkey FOREIGN KEY (locale) REFERENCES locales (code);
ALTER TABLE tenants DROP CONSTRAINT tenants_default_locale_check,
    ADD CONSTRAINT tenants_default_locale_fkey FOREIGN KEY (default_locale) REFERENCES locales (code);

GRANT SELECT ON locales TO dhabok_app;
GRANT SELECT ON locales TO dhabok_admin;
GRANT UPDATE (enabled, is_default, sort_order, updated_at, updated_by) ON locales TO dhabok_admin;
