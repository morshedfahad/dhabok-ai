-- Like every table that holds an organization's data, the entitlement tables
-- apply their row-level security even to the table owner.

ALTER TABLE tenant_bundles FORCE ROW LEVEL SECURITY;
ALTER TABLE tenant_modules FORCE ROW LEVEL SECURITY;
