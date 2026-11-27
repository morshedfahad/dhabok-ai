-- Indexes from a review of every query in identity and tenancy, plus support
-- for the retention job that removes expired rows (worker, hourly).
--
-- Note for later, large tables: plain CREATE INDEX locks writes while it
-- builds. On a big production table, create indexes in a separate
-- `-- no-transaction` migration using CREATE INDEX CONCURRENTLY.

-- Foreign keys with ON DELETE CASCADE / SET NULL need an index on the
-- referencing column, or deleting a parent scans the whole child table.
CREATE INDEX sessions_user_idx ON sessions (user_id);
DROP INDEX sessions_user_active_idx;
CREATE INDEX auth_tokens_user_idx ON auth_tokens (user_id);
CREATE INDEX system_email_outbox_user_idx ON system_email_outbox (user_id) WHERE user_id IS NOT NULL;
CREATE INDEX role_bindings_workspace_idx ON role_bindings (tenant_id, workspace_id) WHERE workspace_id IS NOT NULL;
CREATE INDEX team_members_membership_idx ON team_members (tenant_id, membership_id);
CREATE INDEX invitations_workspace_idx ON invitations (tenant_id, workspace_id) WHERE workspace_id IS NOT NULL;
CREATE INDEX invitations_invited_by_idx ON invitations (invited_by);
CREATE INDEX tenants_created_by_idx ON tenants (created_by);

-- Pending invitations are looked up by tenant and email (create, replace, list).
CREATE INDEX invitations_pending_email_idx ON invitations (tenant_id, email)
    WHERE accepted_at IS NULL AND revoked_at IS NULL;

-- Retention job lookups.
CREATE INDEX sessions_expires_idx ON sessions (expires_at);
CREATE INDEX auth_tokens_expires_idx ON auth_tokens (expires_at);
CREATE INDEX system_email_outbox_finished_idx ON system_email_outbox (created_at)
    WHERE status IN ('sent', 'failed');
