-- Phase 2, slice 1: accounts, sessions, single-use tokens, email templates and
-- the system email outbox. These tables are "global" scope (ERD): they belong
-- to a person, not a tenant, so they carry no tenant_id. Tenancy arrives in
-- the next migration.

CREATE TABLE users (
    id                uuid PRIMARY KEY,
    email             citext NOT NULL UNIQUE,
    email_verified_at timestamptz,
    display_name      text NOT NULL CHECK (char_length(display_name) BETWEEN 1 AND 100),
    locale            text NOT NULL DEFAULT 'en' CHECK (locale IN ('en', 'bn-BD')),
    status            text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'disabled')),
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now()
);

-- How a user can sign in. A user may have a password and a Google identity.
CREATE TABLE user_identities (
    id               uuid PRIMARY KEY,
    user_id          uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    provider         text NOT NULL CHECK (provider IN ('password', 'google')),
    -- For 'password' this is the user ID; for 'google' the OIDC `sub` claim.
    provider_subject text NOT NULL,
    password_hash    text,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (provider, provider_subject),
    UNIQUE (user_id, provider),
    CHECK ((provider = 'password') = (password_hash IS NOT NULL))
);

-- Server-side sessions. Only a SHA-256 hash of the token is stored.
CREATE TABLE sessions (
    id               uuid PRIMARY KEY,
    user_id          uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    token_hash       bytea NOT NULL UNIQUE,
    csrf_hash        bytea NOT NULL,
    mfa_verified_at  timestamptz,
    created_at       timestamptz NOT NULL DEFAULT now(),
    last_seen_at     timestamptz NOT NULL DEFAULT now(),
    idle_expires_at  timestamptz NOT NULL,
    expires_at       timestamptz NOT NULL,
    revoked_at       timestamptz,
    ip               inet,
    user_agent       text CHECK (char_length(user_agent) <= 512)
);
CREATE INDEX sessions_user_active_idx ON sessions (user_id) WHERE revoked_at IS NULL;

-- Single-use, short-lived tokens for email verification and password reset.
CREATE TABLE auth_tokens (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    purpose     text NOT NULL CHECK (purpose IN ('verify_email', 'reset_password')),
    token_hash  bytea NOT NULL UNIQUE,
    expires_at  timestamptz NOT NULL,
    used_at     timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX auth_tokens_user_purpose_idx ON auth_tokens (user_id, purpose) WHERE used_at IS NULL;

-- Versioned, localized email templates. Placeholders are {{name}} and are
-- always escaped when rendered; templates can never contain script.
CREATE TABLE email_templates (
    key          text NOT NULL,
    locale       text NOT NULL CHECK (locale IN ('en', 'bn-BD')),
    version      integer NOT NULL CHECK (version > 0),
    subject      text NOT NULL,
    body_text    text NOT NULL,
    body_html    text NOT NULL,
    published_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (key, locale, version)
);

-- Mail sent before a user belongs to a tenant (verification, reset). This is
-- also a durable queue (ADR-005): workers claim rows with SKIP LOCKED.
CREATE TABLE system_email_outbox (
    id               uuid PRIMARY KEY,
    user_id          uuid REFERENCES users (id) ON DELETE SET NULL,
    template_key     text NOT NULL,
    template_version integer NOT NULL,
    locale           text NOT NULL,
    to_email         citext NOT NULL,
    -- Values for the template placeholders. Contains single-use links, so it
    -- is cleared once the mail is sent.
    payload          jsonb NOT NULL DEFAULT '{}'::jsonb,
    status           text NOT NULL DEFAULT 'pending'
                     CHECK (status IN ('pending', 'sending', 'sent', 'failed')),
    attempts         integer NOT NULL DEFAULT 0,
    max_attempts     integer NOT NULL DEFAULT 8,
    next_attempt_at  timestamptz NOT NULL DEFAULT now(),
    lease_expires_at timestamptz,
    last_error       text,
    created_at       timestamptz NOT NULL DEFAULT now(),
    sent_at          timestamptz,
    FOREIGN KEY (template_key, locale, template_version)
        REFERENCES email_templates (key, locale, version)
);
CREATE INDEX system_email_outbox_due_idx ON system_email_outbox (next_attempt_at)
    WHERE status IN ('pending', 'sending');
