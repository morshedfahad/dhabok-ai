/** Template names the catalogue has a title for (`templates.names.*`). */
export const templateKeys = [
  "verify_email",
  "reset_password",
  "account_exists",
  "password_changed",
  "invitation",
  "alert",
  "platform_alert",
  "sign_in_code",
] as const;

/** Template names and languages are plain identifiers in URLs. */
export const TEMPLATE_PART = /^[a-z0-9_-]{1,40}$/i;

/** Whether `key` has a title in the catalogue. */
export function isKnownTemplate(key: string): key is (typeof templateKeys)[number] {
  return (templateKeys as readonly string[]).includes(key);
}
