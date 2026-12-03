/** The `audit.actions.*` key for an action such as `admin.user.status_changed`. */
export function actionKey(action: string): string {
  return action.replace(/[^a-z0-9_]/g, "_");
}

/** Short `key: value` text for the details of a record; nested values as JSON. */
export function detailsText(details: Record<string, unknown>): string {
  return Object.entries(details)
    .map(([k, v]) => `${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`)
    .join(", ");
}
