import type { LooseTranslator } from "./i18n-dynamic";

/**
 * Roles a member can be invited with: tenant roles and permission bundles
 * from migration 20261127000004_tenancy.sql. The API is the authority and
 * rejects anything not allowed.
 *
 * TODO(admin foundation): load this list from a roles endpoint so roles
 * created in the Admin Portal appear here without a code change. Unknown
 * role keys already display as their key (see `roleLabelKey`).
 */
export const invitableRoles = [
  "member",
  "developer",
  "team_manager",
  "workspace_admin",
  "auditor",
  "builder",
  "operator",
  "reviewer",
  "tenant_owner",
] as const;

/** The translation key under `roles.*` for a role key. */
export function roleLabelKey(role: string): string {
  return role.replace(/[^a-z0-9_]/g, "_");
}

/** A role's translated name, or its key for roles added later (for example in the Admin Portal). */
export function roleLabel(t: LooseTranslator, role: string): string {
  const key = roleLabelKey(role);
  return t.has(key) ? t(key) : role;
}
