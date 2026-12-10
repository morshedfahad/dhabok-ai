-- LinkedIn and X: X's access tokens last two hours and each refresh
-- replaces the refresh token, so the worker refreshes under a row lock (one
-- refresh at a time per account) and keeps the new tokens.
--
-- Additive only.

-- The sealed token, locked until the caller's transaction ends.
CREATE FUNCTION social_account_token_lock(p_account uuid)
    RETURNS bytea
    LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    SELECT token_sealed FROM social_accounts WHERE id = p_account FOR UPDATE;
$$;
REVOKE ALL ON FUNCTION social_account_token_lock(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION social_account_token_lock(uuid) TO dhabok_app;

-- Keeps refreshed tokens (sealed by the caller).
CREATE FUNCTION social_account_set_token(p_account uuid, p_sealed bytea)
    RETURNS void
    LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, public AS $$
    UPDATE social_accounts SET token_sealed = p_sealed, status = 'ok', updated_at = now()
     WHERE id = p_account;
$$;
REVOKE ALL ON FUNCTION social_account_set_token(uuid, bytea) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION social_account_set_token(uuid, bytea) TO dhabok_app;
