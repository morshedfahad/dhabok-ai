-- The contact form also takes ideas and feedback. Additive: widens a CHECK.
ALTER TABLE support_requests DROP CONSTRAINT support_requests_topic_check;
ALTER TABLE support_requests ADD CONSTRAINT support_requests_topic_check
    CHECK (topic IN ('account', 'billing', 'agents', 'bug', 'feedback', 'other'));
