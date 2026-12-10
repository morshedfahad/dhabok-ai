"use client";

import { useEffect, useSyncExternalStore } from "react";

/** The organization the person is in (or was in last), for navigation. */
export interface CurrentOrg {
  id: string;
  name: string;
  entries: string[];
}

const KEY = "dhabok.org";
let current: CurrentOrg | null = null;
let loaded = false;
const listeners = new Set<() => void>();

function load(): CurrentOrg | null {
  if (loaded) return current;
  loaded = true;
  try {
    const raw = window.localStorage.getItem(KEY);
    const v: unknown = raw ? JSON.parse(raw) : null;
    if (
      v &&
      typeof v === "object" &&
      typeof (v as CurrentOrg).id === "string" &&
      typeof (v as CurrentOrg).name === "string" &&
      Array.isArray((v as CurrentOrg).entries)
    ) {
      current = v as CurrentOrg;
    }
  } catch {
    current = null;
  }
  return current;
}

function subscribe(fn: () => void) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** Remembers the organization; everything showing it updates. */
export function rememberOrg(org: CurrentOrg | null) {
  load();
  if (JSON.stringify(org) === JSON.stringify(current)) return;
  current = org;
  try {
    if (org) window.localStorage.setItem(KEY, JSON.stringify(org));
    else window.localStorage.removeItem(KEY);
  } catch {
    // Private browsing: kept for this page only.
  }
  listeners.forEach((fn) => fn());
}

/** The remembered organization (`null` on the server and before loading). */
export function useCurrentOrg(): CurrentOrg | null {
  return useSyncExternalStore(subscribe, load, () => null);
}

/** Placed in the organization's layout: remembers it for navigation. */
export function OrgPublisher({ org }: { org: CurrentOrg }) {
  const { id, name } = org;
  const entries = org.entries.join(",");
  useEffect(() => {
    rememberOrg({ id, name, entries: entries ? entries.split(",") : [] });
  }, [id, name, entries]);
  return null;
}
