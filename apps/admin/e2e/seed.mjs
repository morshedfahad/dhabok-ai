#!/usr/bin/env node
// Prepares accounts for the admin end-to-end tests, through the API and the
// test mail inbox (Mailpit), like a person would:
//   - a staff account (made platform owner afterwards with the CLI command)
//   - a customer account that owns one organization
// Writes them to e2e/.accounts.json and prints the staff email, so CI can run
//   docker exec dhabok-api-1 /usr/local/bin/dhabok-api create-platform-owner --email <it>
//
// Env: E2E_API_URL (default http://127.0.0.1:8110), E2E_SITE_ORIGIN (an
// allowed origin, default http://localhost:6080), MAILPIT_URL (default
// http://127.0.0.1:8025).

import { randomBytes } from "node:crypto";
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const API = process.env.E2E_API_URL ?? "http://127.0.0.1:8110";
const ORIGIN = process.env.E2E_SITE_ORIGIN ?? "http://localhost:6080";
const MAILPIT = process.env.MAILPIT_URL ?? "http://127.0.0.1:8025";

const run = randomBytes(4).toString("hex");
const password = `e2e-admin-${randomBytes(9).toString("base64url")}`;
const staff = { email: `staff-${run}@example.com`, password, name: `E2E Staff ${run}` };
const member = { email: `member-${run}@example.com`, password, name: `E2E Member ${run}` };

/** Calls the API like the site's proxy does, keeping cookies in `jar`. */
async function call(method, path, body, jar = new Map()) {
  const headers = { origin: ORIGIN, "content-type": "application/json" };
  if (jar.size > 0) {
    headers.cookie = [...jar].map(([k, v]) => `${k}=${v}`).join("; ");
    const csrf = jar.get("dhabok_csrf");
    if (csrf) headers["x-csrf-token"] = decodeURIComponent(csrf);
  }
  const res = await fetch(`${API}/api/v1${path}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  for (const c of res.headers.getSetCookie()) {
    const [pair] = c.split(";");
    const i = pair.indexOf("=");
    jar.set(pair.slice(0, i), pair.slice(i + 1));
  }
  if (!res.ok) throw new Error(`${method} ${path}: ${res.status} ${await res.text()}`);
  return res;
}

/** Waits for the confirmation email and returns its token. */
async function verificationToken(to) {
  for (let i = 0; i < 60; i++) {
    const list = await (
      await fetch(`${MAILPIT}/api/v1/search?query=${encodeURIComponent(`to:${to}`)}`)
    ).json();
    for (const m of list.messages ?? []) {
      const body = await (await fetch(`${MAILPIT}/api/v1/message/${m.ID}`)).json();
      const hit = String(body.Text).match(/verify-email\?token=([\w-]+)/);
      if (hit) return hit[1];
    }
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error(`no confirmation email for ${to}`);
}

async function createVerified(account) {
  await call("POST", "/auth/sign-up", {
    email: account.email,
    password: account.password,
    display_name: account.name,
  });
  await call("POST", "/auth/verify-email", { token: await verificationToken(account.email) });
}

await createVerified(staff);
await createVerified(member);
const jar = new Map();
await call("POST", "/auth/sign-in", { email: member.email, password }, jar);
const orgName = `E2E Org ${run}`;
await call("POST", "/tenants", { name: orgName }, jar);

const file = join(dirname(fileURLToPath(import.meta.url)), ".accounts.json");
writeFileSync(file, JSON.stringify({ staff, member, orgName }, null, 2));
console.warn(`Wrote ${file}`);
process.stdout.write(`${staff.email}\n`);
