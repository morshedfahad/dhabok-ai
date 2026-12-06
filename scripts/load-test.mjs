#!/usr/bin/env node
// Load test (release gate). No dependencies: Node 22+ fetch.
//
// Sends requests from many concurrent clients for a fixed time and reports,
// per path: requests, requests per second, p50/p95/p99 latency and errors.
// Exits with code 1 if the error rate or p95 latency is over the limit.
//
// Usage:
//   node scripts/load-test.mjs --base http://web:3000 --paths /,/status \
//     [--duration 30] [--concurrency 50] [--max-p95 500] [--max-errors 0.01] \
//     [--cookie "name=value"]
//
// The edge proxy limits each IP address (50 requests a second), so test the
// apps directly from inside the stack's network to measure their capacity;
// through the edge, from one address, most requests are expected to get 429.
// 429 responses are counted separately and are not errors.

import { parseArgs } from "node:util";

const { values } = parseArgs({
  options: {
    base: { type: "string" },
    paths: { type: "string", default: "/" },
    duration: { type: "string", default: "30" },
    concurrency: { type: "string", default: "50" },
    "max-p95": { type: "string", default: "500" },
    "max-errors": { type: "string", default: "0.01" },
    cookie: { type: "string" },
  },
});
if (!values.base) {
  console.error("--base is required, e.g. --base http://web:3000");
  process.exit(2);
}

const base = values.base.replace(/\/$/, "");
const paths = values.paths.split(",").map((p) => p.trim()).filter(Boolean);
const durationMs = Number(values.duration) * 1000;
const concurrency = Number(values.concurrency);
const maxP95 = Number(values["max-p95"]);
const maxErrors = Number(values["max-errors"]);
const headers = values.cookie ? { cookie: values.cookie } : {};

const stats = new Map(paths.map((p) => [p, { times: [], errors: 0, limited: 0, codes: {} }]));

async function client(id) {
  const end = Date.now() + durationMs;
  let i = id;
  while (Date.now() < end) {
    const path = paths[i++ % paths.length];
    const s = stats.get(path);
    const start = performance.now();
    try {
      const res = await fetch(base + path, { headers, redirect: "manual" });
      await res.arrayBuffer();
      s.codes[res.status] = (s.codes[res.status] ?? 0) + 1;
      if (res.status === 429) s.limited++;
      else if (res.status >= 500 || res.status === 0) s.errors++;
      else s.times.push(performance.now() - start);
    } catch {
      s.errors++;
    }
  }
}

function percentile(sorted, p) {
  if (sorted.length === 0) return 0;
  return sorted[Math.min(sorted.length - 1, Math.floor((p / 100) * sorted.length))];
}

console.log(`${concurrency} clients for ${durationMs / 1000} s against ${base}`);
const started = performance.now();
await Promise.all(Array.from({ length: concurrency }, (_, i) => client(i)));
const seconds = (performance.now() - started) / 1000;

let failed = false;
const rows = [];
for (const [path, s] of stats) {
  const sorted = s.times.sort((a, b) => a - b);
  const total = sorted.length + s.errors + s.limited;
  const errorRate = total ? s.errors / total : 0;
  const p95 = percentile(sorted, 95);
  const ok = errorRate <= maxErrors && p95 <= maxP95;
  failed ||= !ok;
  rows.push({
    path,
    requests: total,
    "req/s": Math.round(total / seconds),
    "p50 ms": Math.round(percentile(sorted, 50)),
    "p95 ms": Math.round(p95),
    "p99 ms": Math.round(percentile(sorted, 99)),
    errors: s.errors,
    "429": s.limited,
    statuses: JSON.stringify(s.codes),
    result: ok ? "ok" : "OVER LIMIT",
  });
}
console.table(rows);
console.log(failed ? "LOAD TEST FAILED" : `LOAD TEST PASSED (p95 ≤ ${maxP95} ms, errors ≤ ${maxErrors * 100}%)`);
process.exit(failed ? 1 : 0);
