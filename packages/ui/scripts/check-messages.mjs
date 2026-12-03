#!/usr/bin/env node
// Fails when the locale files don't have exactly the same keys, or a value is
// empty, or the {placeholders} differ. Each app runs it in CI as
// `pnpm i18n:check`, passing its messages folder:
//   node ../../packages/ui/scripts/check-messages.mjs messages

import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const locales = ["en", "bn-BD"];

/** Flattens nested messages into { "a.b.c": "text" }. */
export function flatten(obj, prefix = "") {
  return Object.entries(obj).reduce((acc, [key, value]) => {
    const path = prefix ? `${prefix}.${key}` : key;
    if (value && typeof value === "object") {
      Object.assign(acc, flatten(value, path));
    } else {
      acc[path] = value;
    }
    return acc;
  }, {});
}

const placeholders = (text) => [...String(text).matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();

/** Returns a list of problems; empty when every locale matches the reference. */
export function compare(catalogs) {
  const [reference, ...others] = locales;
  const ref = flatten(catalogs[reference]);
  const problems = [];
  for (const [key, value] of Object.entries(ref)) {
    if (typeof value !== "string" || value.trim() === "")
      problems.push(`${reference}: empty value for ${key}`);
  }
  for (const locale of others) {
    const cur = flatten(catalogs[locale]);
    for (const key of Object.keys(ref)) {
      if (!(key in cur)) problems.push(`${locale}: missing key ${key}`);
      else if (typeof cur[key] !== "string" || cur[key].trim() === "")
        problems.push(`${locale}: empty value for ${key}`);
      else if (placeholders(ref[key]).join() !== placeholders(cur[key]).join())
        problems.push(`${locale}: placeholders differ for ${key}`);
    }
    for (const key of Object.keys(cur)) {
      if (!(key in ref)) problems.push(`${locale}: extra key ${key} (not in ${reference})`);
    }
  }
  return problems;
}

const isMain = process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1];
if (isMain) {
  const dir = resolve(process.argv[2] ?? "messages");
  const catalogs = Object.fromEntries(
    locales.map((l) => [l, JSON.parse(readFileSync(join(dir, `${l}.json`), "utf8"))]),
  );
  const problems = compare(catalogs);
  if (problems.length > 0) {
    console.error(`Translation check failed:\n  ${problems.join("\n  ")}`);
    process.exit(1);
  }
  console.warn(
    `Translation check passed: ${Object.keys(flatten(catalogs.en)).length} keys in ${locales.join(", ")}.`,
  );
}
