#!/usr/bin/env node
// Cross-platform wrapper for the local Docker Compose stack.
//
//   node scripts/compose.mjs infra               start Postgres, Redis, SeaweedFS, Mailpit
//   node scripts/compose.mjs up                  build and start everything
//   node scripts/compose.mjs up --observability  also start the OTel Collector and Jaeger
//   node scripts/compose.mjs down [-v]           stop (-v also deletes local data)
//   node scripts/compose.mjs logs [service]      follow logs
//
// It always passes the repository's .env, so the commands work from any shell.

import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const envFile = join(root, ".env");
const composeFile = join(root, "deploy", "compose", "docker-compose.yml");

if (!existsSync(envFile)) {
  console.error("Missing .env. Create it first:  cp .env.example .env");
  process.exit(1);
}

const [command = "up", ...rest] = process.argv.slice(2);
const observability = rest.includes("--observability");
const extra = rest.filter((arg) => arg !== "--observability");

const base = ["compose", "--env-file", envFile, "-f", composeFile];
const env = { ...process.env };
if (observability) {
  base.push("--profile", "observability");
  env.COMPOSE_OTLP_ENDPOINT = "http://otel-collector:4317";
}

const commands = {
  infra: [["up", "-d", "--wait", "postgres", "redis", "storage", "mailpit"], ["up", "storage-init"]],
  up: [["up", "-d", "--build", "--wait", ...extra]],
  // Include the observability profile so "down" also stops the Collector and Jaeger.
  down: [["--profile", "observability", "down", ...extra]],
  logs: [["logs", "-f", ...extra]],
};

const steps = commands[command];
if (!steps) {
  console.error(`Unknown command "${command}". Use: ${Object.keys(commands).join(", ")}`);
  process.exit(1);
}

for (const args of steps) {
  const result = spawnSync("docker", [...base, ...args], { stdio: "inherit", env });
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
}
