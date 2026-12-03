import type { LooseTranslator } from "@dhabok/ui/i18n-dynamic";

import type { AssignableRole } from "./types";

/**
 * Role keys a member can be invited with, from `GET /api/v1/roles` (the
 * database, so roles added in the Admin Portal appear without a code change).
 * `member` comes first because the form selects it by default. The API is the
 * authority and rejects anything not allowed.
 */
export function invitableRoles(catalog: readonly AssignableRole[]): string[] {
  const keys = catalog.map((r) => r.key);
  return keys.includes("member") ? ["member", ...keys.filter((k) => k !== "member")] : keys;
}

/** The translation key under `roles.*` for a role key. */
export function roleLabelKey(role: string): string {
  return role.replace(/[^a-z0-9_]/g, "_");
}

/** A role's translated name, or its key for roles added later (for example in the Admin Portal). */
export function roleLabel(t: LooseTranslator, role: string): string {
  const key = roleLabelKey(role);
  return t.has(key) ? t(key) : role;
}
