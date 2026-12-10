"use client";

import { useEffect } from "react";

/** Registers the offline-page service worker (production only). */
export function RegisterServiceWorker() {
  useEffect(() => {
    if (process.env.NODE_ENV !== "production" || !("serviceWorker" in navigator)) return;
    navigator.serviceWorker.register("/sw.js").catch(() => {
      // Without it the site still works; only the offline page is missing.
    });
  }, []);
  return null;
}
