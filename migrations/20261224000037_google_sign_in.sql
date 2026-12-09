-- Sign in with Google.
--
-- The platform's Google OAuth client (Admin → Tools) gains its own switch
-- for signing in, separate from organizations connecting Google for tools.
-- Accounts already have a place for a Google identity
-- (`user_identities.provider = 'google'`, keyed by Google's subject).

ALTER TABLE oauth_clients
    ADD COLUMN sign_in_enabled boolean NOT NULL DEFAULT false;
