-- Help for Dhabok's own users: questions and answers and the support chat
-- box are platform settings (key 'help', edited in the Admin Portal); the
-- contact form's messages are kept here for staff to answer.
--
-- Additive only.

CREATE TABLE support_requests (
    id          uuid PRIMARY KEY,
    -- Set when the sender was signed in.
    user_id     uuid REFERENCES users (id) ON DELETE SET NULL,
    name        text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    email       text NOT NULL CHECK (char_length(email) BETWEEN 3 AND 254 AND email LIKE '%_@_%'),
    topic       text NOT NULL CHECK (topic IN ('account', 'billing', 'agents', 'bug', 'other')),
    message     text NOT NULL CHECK (char_length(message) BETWEEN 1 AND 8000),
    status      text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'handled')),
    handled_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    handled_at  timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now(),
    CHECK ((status = 'handled') = (handled_at IS NOT NULL))
);
CREATE INDEX support_requests_open ON support_requests (status, created_at DESC);

GRANT INSERT ON support_requests TO dhabok_app;
GRANT SELECT, UPDATE (status, handled_by, handled_at) ON support_requests TO dhabok_admin;
