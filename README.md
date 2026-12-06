# Dhabok AI

**Dhabok AI** (Bangla ধাবক, "runner") is a multi-tenant, modular AI agent platform: agents that run your work. Each agent is called a *doot* (দূত, "envoy").

Individuals, businesses, schools and enterprises subscribe to the modules they need, configure specialized agents, compose workflows, connect authorized tools, and monitor every execution, token and credit.

## Status

Early development. The engineering foundation is in place: the Rust API with health, readiness, request IDs, tracing and OpenAPI, the responsive web shell in English and Bangla, the local Docker stack and CI. Accounts (sign-up, email confirmation, sign-in, password reset) and organizations (workspaces, members, invitations, teams, audit log) work end to end in the web app. The Admin Portal works end to end on its own address: staff sign-in with required two-step verification (authenticator app and recovery codes), accounts (search, view, disable), organizations (search, suspend), roles, settings (site name; who can sign up: anyone or by invitation only; email/SMTP server with a test email), languages (turn on or off, choose the default), branding (logo for light and dark mode; brand colour, checked for readable contrast) and email templates (edit, preview, publish versions in English and Bangla), and the platform audit log. Modules have a catalogue, bundles and per-organization entitlements, checked on the server, managed in the Admin Portal (Modules, Bundles, and each organization's modules) and shown on each organization's Modules page. AI providers: staff connect Azure OpenAI in the Admin Portal (endpoint restricted to Azure, API key stored encrypted), add deployments as models with prices and limits, choose the default model, and test a model; every call is recorded with tokens and provider cost. Agents: each workspace sets up agents (name, instructions, model) on the site; every change to the instructions or model is kept as a version and old versions can be restored. Staff publish agent templates (in each language) that organizations start from. Members chat with agents, with replies streamed as they are written; each person's conversations are private. Credits pay for AI use: every reply uses credits for its provider cost (at a price staff set), each organization sees its balance and history, and staff set starting credits and add or remove credits with a reason. Knowledge: members upload documents (text, Markdown, CSV, PDF, Word) to a workspace; agents set to use them answer from the passages that match each question, in English or Bangla, and name their sources. Staff set the allowed file types, the largest file and each organization's storage.

## Technology

- **Backend:** Rust (Axum, Tokio, SQLx, Serde). A modular monolith with isolated workers.
- **Frontend:** Next.js, React, TypeScript, Tailwind CSS, shadcn/ui.
- **Browser automation:** an isolated Node.js + Playwright worker.
- **Data:** PostgreSQL (system of record), Redis (cache only), S3-compatible object storage.
- **Observability:** OpenTelemetry.
- **Edge:** Nginx (its own container): TLS in production, real client IP, request IDs, static caching, compression, rate limits.
- **Local development:** Docker Compose. **CI:** GitHub Actions.

## Principles

1. Strong tenant isolation: Tenant → Workspaces → Teams, enforced on the server.
2. Modules can be bought individually or in bundles.
3. Agents, workflows, models, pricing and themes are data-driven, versioned and schema-validated.
4. Configuration never executes arbitrary code.
5. Every agent execution is observable, traceable and cost-accounted.
6. Tokens, provider cost and customer credits are tracked separately, using decimal arithmetic.
7. English and Bangla from the first release. Accessibility is built in.

## Getting started

### Prerequisites

| Tool | Version | Notes |
|---|---|---|
| Git | 2.40+ | |
| Docker | Docker Desktop (WSL 2 on Windows) or Docker Engine with Compose v2 | Runs the whole stack |
| Node.js | 24 LTS (see `.nvmrc`) | |
| pnpm | pinned in `package.json` | Run `corepack enable` once |
| Rust | pinned in `rust-toolchain.toml` | Install [rustup](https://rustup.rs); on Windows also the Visual Studio C++ build tools. Only needed to run the API outside Docker |

### Run everything in Docker

```sh
cp .env.example .env      # local-only values; .env is never committed
pnpm stack:up             # builds and starts every service, waits until healthy
```

| URL | What |
|---|---|
| http://localhost:6080 | Web app, through Dhabok's Nginx edge proxy |
| http://admin.localhost:6080 | Admin Portal (same proxy; host names starting with `admin.` go to it) |
| http://localhost:8110/api/v1/health | API liveness (returns the request ID) |
| http://localhost:8110/api/v1/ready | API readiness (Postgres, Redis, storage, email) |
| http://localhost:8110/api/v1/openapi.json | OpenAPI document |
| http://localhost:8025 | Mailpit: every email the platform sends locally |


`pnpm stack:up:obs` also starts the OpenTelemetry Collector and Jaeger. Traces are at http://localhost:16686.

#### The first platform owner

Admin access is never hardcoded. Sign up on the site with the owner's email and confirm it, then run:

```sh
docker compose -p dhabok exec api dhabok-api create-platform-owner --email owner@example.com
```

In staging and production the API container has no owner login (see `APP_DATABASE_URL` in `.env.example`), so run the command in the migrate job instead: `docker compose -p dhabok run --rm migrate create-platform-owner --email owner@example.com`.

Then sign in to the Admin Portal (http://admin.localhost:6080 locally, or the address in `DHABOK_ADMIN_URL`). The owner sets up two-step verification with an authenticator app on first sign-in; no admin page or endpoint answers before that. The command is recorded in the platform audit log.

The Admin Portal has its own host name, so its session cookie is separate from the customer site's, and the customer site never forwards `/api/v1/admin/*`.

Settings live in the database and take effect within seconds, without a restart. Until email settings are saved in the portal, the server sends mail with the `SMTP_*` and `MAIL_FROM` values from its environment, so a new install can send its first emails. The SMTP password is encrypted with `DHABOK_MASTER_KEY`; if that key changes, enter the password again in the portal. Email templates are versioned: publishing adds a version, older versions are kept and can be published again.

`pnpm stack:down` stops the stack. `pnpm stack:down -v` also deletes local data. `pnpm stack:logs api` follows one service's logs.

Host ports avoid the usual defaults and the ports your other local projects use: web 6080, API 8110, Postgres 5442, Redis 6389. Change any of them in `.env`. To open the site by IP or domain, set `DHABOK_PUBLIC_HOST` (or `DHABOK_PUBLIC_URL` for HTTPS) in the "Site address" block of `.env`; everything else follows from it.

### Develop on the host

```sh
pnpm infra:up             # Postgres, Redis, SeaweedFS (S3) and Mailpit only
pnpm migrate              # apply database migrations
pnpm dev:api              # Rust API on http://localhost:8110
pnpm install && pnpm dev:web   # web app on http://localhost:3010
pnpm dev:admin            # Admin Portal on http://localhost:3011 (add it to ALLOWED_ORIGINS)
```

### Checks

| Command | Runs |
|---|---|
| `pnpm lint` | rustfmt, clippy (warnings are errors), ESLint, TypeScript |
| `pnpm test` | Rust unit and HTTP tests, web, admin and shared-package unit tests |
| `pnpm test:integration` | Adapters against the real services (needs `pnpm infra:up`) |
| `pnpm test:e2e` | Playwright: the shell at 375, 768, 1024 and 1440 px, in English and Bangla, light and dark, with accessibility checks (needs the API running); then the Admin Portal (needs the stack and `apps/admin/e2e/seed.mjs`, see CI) |
| `cargo deny check` | Dependency licences and security advisories |

After an intended API change, refresh the committed OpenAPI document with `UPDATE_OPENAPI=1 cargo test -p dhabok-api --test openapi_snapshot`.

### Release gate

Run before each production release, on the staging stack.

- **Security headers.** Every page has a Content Security Policy with a fresh nonce per request (`apps/*/src/proxy.ts`, `packages/ui/src/csp.ts`): only scripts carrying the nonce run, and everything loads from the site itself. The end-to-end tests fail if the browser blocks anything. API responses have their own stricter policy (`default-src 'none'`).
- **Rate limits.** The edge allows 50 requests a second per IP (5 a second on `/api/v1/auth/`). Behind it, the API limits each account and IP on sign-up, sign-in, email sending, two-step codes, AI chat, uploads, workflows, invitations and payments; it refuses those requests if Redis is down.
- **Load test.** `scripts/load-test.mjs`, run from inside the stack's network so the edge's per-IP limit doesn't apply:

  ```sh
  docker run --rm --network dhabok-net -v "$PWD/scripts:/s:ro" node:24-alpine \
    node /s/load-test.mjs --base http://web:3000 --paths /,/status,/sign-in --duration 20 --concurrency 30 --max-p95 800
  docker run --rm --network dhabok-net -v "$PWD/scripts:/s:ro" node:24-alpine \
    node /s/load-test.mjs --base http://api:8080 --paths /api/v1/health,/api/v1/site --duration 20 --concurrency 30 --max-p95 200
  ```

  On the 4-CPU test server, December 2026: pages about 90 a second (p95 about 0.5 s), API about 2,400 requests a second (p95 under 50 ms), no errors.
- **Restore drill.** `scripts/restore-drill.sh` takes a fresh backup (or restores the one given), restores it into a throwaway Postgres container with no network, and checks every table and the latest migration against the live database. It prints how long the restore took.

### Repository layout

```
apps/api/               Rust HTTP API (Axum)
apps/web/               Next.js web app (customer site)
apps/admin/             Next.js Admin Portal (admin.<domain>)
packages/ui/            Components, styles and API helpers shared by both apps
crates/platform-core/   Shared types: IDs, error envelope (no I/O)
crates/infrastructure/  PostgreSQL, Redis, object storage, mail, encryption, telemetry adapters
crates/identity/        Accounts, sessions, passwords, two-step verification
crates/tenancy/         Organizations, workspaces, members, roles, invitations
crates/admin/           Admin module: platform staff access, users, organizations, settings, templates, audit
crates/settings/        Reads admin-managed settings; the mailer that follows them
migrations/             SQL migrations (SQLx)
deploy/                 Dockerfiles, Nginx config and the Compose stack
scripts/                Helper scripts: Compose wrapper, load test, restore drill
```

## License

All rights reserved. No license is granted at this time.
