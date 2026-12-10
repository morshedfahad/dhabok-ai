/*
 * Dhabok service worker: only shows a small offline page when a page can't
 * load. Nothing else is cached, so no private data is kept on the device.
 */
const CACHE = "dhabok-offline-v2";
const OFFLINE = ["/offline.html", "/offline.css"];

self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(CACHE).then((c) => c.addAll(OFFLINE)));
  self.skipWaiting();
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (event) => {
  const req = event.request;
  if (req.method !== "GET") return;
  // Pages load normally; only when the device reports it is offline does
  // the worker step in, so redirects and errors behave as without it.
  if (req.mode === "navigate" && self.navigator.onLine === false) {
    event.respondWith(fetch(req).catch(() => caches.match("/offline.html")));
  } else if (new URL(req.url).pathname === "/offline.css") {
    event.respondWith(caches.match(req).then((hit) => hit ?? fetch(req)));
  }
});
