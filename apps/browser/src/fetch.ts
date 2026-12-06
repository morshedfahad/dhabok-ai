/**
 * Fetches one resource for the page, connecting only to public addresses.
 *
 * The address is checked when the connection is made (inside `lookup`), so
 * a name that resolves to a public address first and a private one later
 * (DNS rebinding) still can't reach a private network. Redirects are not
 * followed here: they go back to the page, and its next request comes
 * through the checks again.
 */

import { lookup as dnsLookup, type LookupAddress } from "node:dns";
import { request as httpRequest, type IncomingHttpHeaders } from "node:http";
import { request as httpsRequest } from "node:https";
import { isIP, type LookupFunction } from "node:net";

import { isPublicAddress } from "./policy.ts";

export class BlockedAddress extends Error {
  constructor() {
    super("blocked_address");
    this.name = "BlockedAddress";
  }
}

/** A `lookup` that refuses names with any private address. */
export const publicLookup: LookupFunction = (hostname, options, callback) => {
  dnsLookup(hostname, { ...options, all: true, verbatim: true }, (err, found) => {
    if (err) return callback(err, "", 4);
    const list = (found as unknown as LookupAddress[]) ?? [];
    if (list.length === 0 || !list.every((a) => isPublicAddress(a.address))) {
      return callback(new BlockedAddress(), "", 4);
    }
    if (options.all) {
      return (callback as unknown as (e: null, a: LookupAddress[]) => void)(null, list);
    }
    const first = list[0] as LookupAddress;
    return callback(null, first.address, first.family);
  });
};

const DROPPED_REQUEST = new Set([
  "host",
  "connection",
  "content-length",
  "accept-encoding",
  "keep-alive",
  "proxy-connection",
  "transfer-encoding",
  "upgrade",
]);
const DROPPED_RESPONSE = new Set([
  "connection",
  "content-length",
  "content-encoding",
  "keep-alive",
  "transfer-encoding",
]);

export interface Fetched {
  status: number;
  headers: Record<string, string>;
  body: Buffer;
}

function flatten(headers: IncomingHttpHeaders): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [name, value] of Object.entries(headers)) {
    if (value === undefined || DROPPED_RESPONSE.has(name)) continue;
    out[name] = Array.isArray(value) ? value.join("\n") : value;
  }
  return out;
}

/** Fetches `url` once. Rejects with `BlockedAddress` for private networks. */
export function safeFetch(
  url: URL,
  method: string,
  headers: Record<string, string>,
  body: Buffer | null,
  timeoutMs: number,
  maxBytes: number,
): Promise<Fetched> {
  const sent: Record<string, string> = { "accept-encoding": "identity" };
  for (const [name, value] of Object.entries(headers)) {
    const n = name.toLowerCase();
    if (!DROPPED_REQUEST.has(n) && !n.startsWith(":")) sent[n] = value;
  }
  // Node connects to IP addresses without calling `lookup`, so check them here.
  const literal = url.hostname.replace(/^\[|\]$/g, "");
  if (isIP(literal) && !isPublicAddress(literal)) return Promise.reject(new BlockedAddress());
  const send = url.protocol === "https:" ? httpsRequest : httpRequest;
  return new Promise((resolve, reject) => {
    const req = send(
      url,
      { method, headers: sent, lookup: publicLookup, timeout: timeoutMs, agent: false },
      (res) => {
        const chunks: Buffer[] = [];
        let size = 0;
        res.on("data", (chunk: Buffer) => {
          size += chunk.length;
          if (size > maxBytes) {
            req.destroy(new Error("too_large"));
            return;
          }
          chunks.push(chunk);
        });
        res.on("end", () =>
          resolve({
            status: res.statusCode ?? 502,
            headers: flatten(res.headers),
            body: Buffer.concat(chunks),
          }),
        );
        res.on("error", reject);
      },
    );
    req.on("timeout", () => req.destroy(new Error("timeout")));
    req.on("error", reject);
    req.end(body ?? undefined);
  });
}
