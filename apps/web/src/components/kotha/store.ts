/** Settings and the conversation, kept in this browser per organization. */

import { useSyncExternalStore } from "react";

const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  window.addEventListener("storage", listener);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", listener);
  };
}

function read(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

/** Saves a value and tells every reader. */
export function save(key: string, value: unknown) {
  try {
    window.localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Full or blocked: keep going without saving.
  }
  for (const l of listeners) l();
}

const parsed = new Map<string, { raw: string | null; value: unknown }>();

/** The value saved under `key`, parsed once per saved text. */
function snapshot<T>(key: string, raw: string | null, parse: (raw: string | null) => T): T {
  const last = parsed.get(key);
  if (last && last.raw === raw) return last.value as T;
  const value = parse(raw);
  parsed.set(key, { raw, value });
  return value;
}

/** A saved value, parsed with `parse`; the same text gives the same object. */
export function useStored<T>(key: string, parse: (raw: string | null) => T): T {
  return useSyncExternalStore(
    subscribe,
    () => snapshot(key, read(key), parse),
    () => snapshot(`${key}:server`, null, parse),
  );
}
