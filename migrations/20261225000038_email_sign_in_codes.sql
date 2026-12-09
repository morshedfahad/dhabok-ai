-- Sign in with a code sent by email.
--
-- 1. `sign_in_codes`: one-time 6-digit codes, keyed by email address (the
--    person may not have an account yet). Only a hash is stored; a code
--    works once, for 10 minutes, and is spent after 5 wrong tries.
--    `may_create` records whether a new account may be made with it (the
--    sign-up policy when it was sent). Old rows are removed by retention.
-- 2. The email that carries the code (en, bn-BD).
-- The switch itself lives in the existing `sign_up` platform setting
-- (`email_code`, off unless staff turn it on).

-- 1.
CREATE TABLE sign_in_codes (
    id          uuid PRIMARY KEY,
    email       citext NOT NULL CHECK (char_length(email) BETWEEN 3 AND 254),
    code_hash   bytea NOT NULL,
    attempts    integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    may_create  boolean NOT NULL DEFAULT false,
    locale      text,
    expires_at  timestamptz NOT NULL,
    used_at     timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX sign_in_codes_email_idx ON sign_in_codes (email, created_at DESC);
GRANT SELECT, INSERT, UPDATE, DELETE ON sign_in_codes TO dhabok_app;

-- 2.
INSERT INTO email_templates (key, locale, version, subject, body_text, body_html) VALUES
('sign_in_code', 'en', 1,
 '{{code}} is your sign-in code for {{site_name}}',
 E'Hi,\n\nYour sign-in code for {{site_name}} is:\n\n{{code}}\n\nIt works once and expires in {{expires_minutes}} minutes. If you didn''t ask for it, you can ignore this email: nobody can sign in without the code.\n\n{{site_name}}',
 '<p>Hi,</p><p>Your sign-in code for {{site_name}} is:</p><p style="font-size:24px;font-weight:bold;letter-spacing:4px">{{code}}</p><p>It works once and expires in {{expires_minutes}} minutes. If you didn''t ask for it, you can ignore this email: nobody can sign in without the code.</p><p>{{site_name}}</p>'),
('sign_in_code', 'bn-BD', 1,
 '{{site_name}}-এ সাইন ইনের কোড: {{code}}',
 E'শুভেচ্ছা,\n\n{{site_name}}-এ সাইন ইনের জন্য আপনার কোড:\n\n{{code}}\n\nকোডটি একবারই কাজ করবে এবং {{expires_minutes}} মিনিট পর মেয়াদ শেষ হবে। আপনি না চাইলে এই ইমেইলটি উপেক্ষা করুন: কোড ছাড়া কেউ সাইন ইন করতে পারবে না।\n\n{{site_name}}',
 '<p>শুভেচ্ছা,</p><p>{{site_name}}-এ সাইন ইনের জন্য আপনার কোড:</p><p style="font-size:24px;font-weight:bold;letter-spacing:4px">{{code}}</p><p>কোডটি একবারই কাজ করবে এবং {{expires_minutes}} মিনিট পর মেয়াদ শেষ হবে। আপনি না চাইলে এই ইমেইলটি উপেক্ষা করুন: কোড ছাড়া কেউ সাইন ইন করতে পারবে না।</p><p>{{site_name}}</p>');
