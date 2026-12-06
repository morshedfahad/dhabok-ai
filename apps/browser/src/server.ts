/**
 * The browser worker (roadmap step 8, part C).
 *
 * `POST /read` opens one page in a fresh browser context and returns its
 * title and visible text. Only the API and worker reach this service (its
 * own network), with a shared token. Every request the page makes passes
 * through here first:
 * - pages and frames must be on the allowed domains, over HTTPS;
 * - everything must resolve to public addresses (never private networks);
 * - images, media and fonts are skipped; WebSockets and downloads are off;
 * - redirects are followed one step at a time, so each step is checked.
 */

import { timingSafeEqual } from "node:crypto";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";

import { chromium, type Browser, type Route } from "playwright-core";

import { BlockedAddress, safeFetch } from "./fetch.ts";
import { checkPageUrl, clampText, hostAllowed, parseReadRequest } from "./policy.ts";

const PORT = Number(process.env.PORT ?? 8090);
const TOKEN = process.env.BROWSER_WORKER_TOKEN ?? "";
const CHROMIUM = process.env.CHROMIUM_PATH ?? "/usr/bin/chromium-browser";
const MAX_PAGES = Math.max(1, Number(process.env.MAX_PAGES ?? 2));
const MAX_WAITING = 8;
const BODY_MAX = 16 * 1024;
const SKIPPED = new Set(["image", "media", "font"]);
/** The most one resource (page, script, data) may be. */
const RESOURCE_MAX = 5 * 1024 * 1024;

if (TOKEN.length < 24) {
  console.error("BROWSER_WORKER_TOKEN must be at least 24 characters");
  process.exit(1);
}

let browser: Promise<Browser> | null = null;

function getBrowser(): Promise<Browser> {
  if (!browser) {
    browser = chromium
      .launch({
        executablePath: CHROMIUM,
        // The container is the sandbox: no privileges, its own networks.
        args: [
          "--no-sandbox",
          "--disable-dev-shm-usage",
          "--disable-gpu",
          "--disable-extensions",
          "--disable-background-networking",
          "--disable-sync",
          "--disable-default-apps",
          "--mute-audio",
          "--no-first-run",
        ],
      })
      .then((b) => {
        b.on("disconnected", () => {
          browser = null;
        });
        return b;
      })
      .catch((e: unknown) => {
        browser = null;
        throw e;
      });
  }
  return browser;
}

// ---------- one page at a time per slot ----------

let running = 0;
const waiting: Array<() => void> = [];

async function slot<T>(work: () => Promise<T>): Promise<T | "busy"> {
  if (running >= MAX_PAGES) {
    if (waiting.length >= MAX_WAITING) return "busy";
    await new Promise<void>((resolve) => waiting.push(resolve));
  }
  running += 1;
  try {
    return await work();
  } finally {
    running -= 1;
    waiting.shift()?.();
  }
}

// ---------- reading a page ----------

interface ReadResult {
  error?: string;
  status?: number;
  final_url?: string;
  title?: string;
  text?: string;
  truncated?: boolean;
}

async function readPage(
  url: string,
  allowed: string[],
  timeoutMs: number,
  maxChars: number,
): Promise<ReadResult> {
  const refused = checkPageUrl(url, allowed);
  if (refused) return { error: refused };
  const b = await getBrowser();
  const context = await b.newContext({
    acceptDownloads: false,
    javaScriptEnabled: true,
    serviceWorkers: "block",
    locale: "en-US",
    viewport: { width: 1280, height: 900 },
    userAgent:
      "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/146.0 Safari/537.36 DhabokAI-Browser/1.0",
  });
  let blocked: string | null = null;
  try {
    await context.routeWebSocket(/.*/, (ws) => {
      void ws.close();
    });
    const page = await context.newPage();
    const handle = async (route: Route) => {
      const req = route.request();
      let target: URL;
      try {
        target = new URL(req.url());
      } catch {
        return route.abort("blockedbyclient");
      }
      if (target.protocol !== "https:" && target.protocol !== "http:") {
        return route.abort("blockedbyclient");
      }
      const main = req.isNavigationRequest() && req.frame() === page.mainFrame();
      if (SKIPPED.has(req.resourceType())) return route.abort("blockedbyclient");
      if (req.isNavigationRequest()) {
        if (target.protocol !== "https:" || !hostAllowed(target.hostname, allowed)) {
          if (main) blocked ??= "domain_not_allowed";
          return route.abort("blockedbyclient");
        }
      }
      try {
        // Fetched here, one hop at a time, connecting only to public
        // addresses: a redirect goes back to the page, whose next request
        // comes through these checks again.
        const fetched = await safeFetch(
          target,
          req.method(),
          await req.allHeaders(),
          req.postDataBuffer(),
          timeoutMs,
          RESOURCE_MAX,
        );
        return route.fulfill({
          status: fetched.status,
          headers: fetched.headers,
          body: fetched.body,
        });
      } catch (e) {
        if (e instanceof BlockedAddress) {
          if (main) blocked ??= "blocked_address";
          return route.abort("blockedbyclient");
        }
        return route.abort("failed");
      }
    };
    await page.route("**/*", handle);
    let status: number | undefined;
    try {
      const res = await page.goto(url, { waitUntil: "domcontentloaded", timeout: timeoutMs });
      status = res?.status();
    } catch (e) {
      if (blocked) return { error: blocked };
      const timedOut = e instanceof Error && e.name === "TimeoutError";
      return { error: timedOut ? "timeout" : "unreachable" };
    }
    if (blocked) return { error: blocked };
    // Give scripts a moment to fill the page.
    await page
      .waitForLoadState("networkidle", { timeout: Math.min(3000, timeoutMs) })
      .catch(() => {});
    const title = (await page.title()).slice(0, 300);
    const raw = await page.evaluate(() => document.body?.innerText ?? "");
    const { text, truncated } = clampText(raw, maxChars);
    return {
      ...(status === undefined ? {} : { status }),
      final_url: page.url(),
      title,
      text,
      truncated,
    };
  } finally {
    await context.close().catch(() => {});
  }
}

// ---------- HTTP ----------

function send(res: ServerResponse, status: number, body: unknown): void {
  const json = JSON.stringify(body);
  res.writeHead(status, {
    "content-type": "application/json",
    "content-length": Buffer.byteLength(json),
    "cache-control": "no-store",
  });
  res.end(json);
}

function authorized(req: IncomingMessage): boolean {
  const given = Buffer.from(req.headers.authorization ?? "");
  const expected = Buffer.from(`Bearer ${TOKEN}`);
  return given.length === expected.length && timingSafeEqual(given, expected);
}

async function readBody(req: IncomingMessage): Promise<unknown> {
  const chunks: Buffer[] = [];
  let size = 0;
  for await (const chunk of req) {
    const buf = chunk as Buffer;
    size += buf.length;
    if (size > BODY_MAX) throw new Error("too large");
    chunks.push(buf);
  }
  return JSON.parse(Buffer.concat(chunks).toString("utf8"));
}

const server = createServer((req, res) => {
  void (async () => {
    if (req.method === "GET" && req.url === "/health") return send(res, 200, { ok: true });
    if (req.method !== "POST" || req.url !== "/read") return send(res, 404, { error: "not_found" });
    if (!authorized(req)) return send(res, 401, { error: "unauthorized" });
    let body: unknown;
    try {
      body = await readBody(req);
    } catch {
      return send(res, 400, { error: "bad_request" });
    }
    const input = parseReadRequest(body);
    if (!input) return send(res, 400, { error: "bad_request" });
    const deadline = input.timeoutMs + 3000;
    const result = await slot(() =>
      Promise.race([
        readPage(input.url, input.allowedDomains, input.timeoutMs, input.maxChars),
        new Promise<ReadResult>((resolve) =>
          setTimeout(() => resolve({ error: "timeout" }), deadline),
        ),
      ]),
    ).catch((e: unknown) => {
      console.error("reading a page failed", e instanceof Error ? e.message : e);
      return { error: "unreachable" } satisfies ReadResult;
    });
    if (result === "busy") return send(res, 503, { error: "busy" });
    return send(res, 200, result);
  })().catch(() => {
    if (!res.headersSent) send(res, 500, { error: "internal" });
  });
});

server.requestTimeout = 90_000;
server.listen(PORT, "0.0.0.0", () => {
  console.log(`browser worker listening on ${PORT}`);
});

for (const signal of ["SIGTERM", "SIGINT"] as const) {
  process.on(signal, () => {
    server.close();
    void (browser ?? Promise.resolve(null)).then((b) => b?.close()).finally(() => process.exit(0));
  });
}
