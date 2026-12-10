/** One thing on the platform that needs a staff member, with where to fix it. */
export interface AttentionItem {
  key: "support" | "alerts" | "noPayments" | "testPayments" | "noModels";
  href: string;
  count?: number;
}

/**
 * What needs attention, from what this staff member may see (`undefined`:
 * not loaded or not allowed, so nothing is said about it).
 */
export function attentionItems(input: {
  openSupport?: number | undefined;
  alertsLastDay?: number | undefined;
  payments?: { enabled: boolean; sandbox: boolean }[] | undefined;
  models?: { enabled: boolean; provider_enabled: boolean }[] | undefined;
}): AttentionItem[] {
  const out: AttentionItem[] = [];
  if (input.alertsLastDay)
    out.push({ key: "alerts", href: "/monitoring", count: input.alertsLastDay });
  if (input.openSupport) out.push({ key: "support", href: "/support", count: input.openSupport });
  if (input.models && !input.models.some((m) => m.enabled && m.provider_enabled))
    out.push({ key: "noModels", href: "/ai" });
  if (input.payments) {
    const on = input.payments.filter((p) => p.enabled);
    if (on.length === 0) out.push({ key: "noPayments", href: "/payments" });
    else if (on.some((p) => p.sandbox)) out.push({ key: "testPayments", href: "/payments" });
  }
  return out;
}

/** Sections whose name or keywords contain every word typed (any case). */
export function searchSections<T extends { label: string; keywords: string }>(
  items: readonly T[],
  query: string,
): T[] {
  const words = query.toLocaleLowerCase().split(/\s+/u).filter(Boolean);
  if (words.length === 0) return [];
  return items.filter((i) => {
    const text = `${i.label} ${i.keywords}`.toLocaleLowerCase();
    return words.every((w) => text.includes(w));
  });
}

/** How many of `events` happened in the last `hours` hours. */
export function countRecent(events: readonly { created_at: string }[], hours = 24): number {
  const since = Date.now() - hours * 60 * 60 * 1000;
  return events.filter((e) => new Date(e.created_at).getTime() > since).length;
}
