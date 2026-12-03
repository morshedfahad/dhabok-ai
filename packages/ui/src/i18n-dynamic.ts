/**
 * next-intl checks translation keys at compile time. Some keys come from the
 * API at runtime (role names, error codes), so they can't be checked; this
 * gives those lookups a plain string signature. Always guard with `has` or a
 * known-key list so an unexpected value never shows a raw key.
 */
export interface LooseTranslator {
  (key: string, values?: Record<string, string | number>): string;
  has(key: string): boolean;
}

export function loose(t: unknown): LooseTranslator {
  return t as LooseTranslator;
}
