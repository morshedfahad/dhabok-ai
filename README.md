# Dhabok AI

**Dhabok AI** (Bangla ধাবক, "runner") is a multi-tenant, modular AI agent platform: agents that run your work. Each agent is called a *doot* (দূত, "envoy").

Individuals, businesses, schools and enterprises subscribe to the modules they need, configure specialized agents, compose workflows, connect authorized tools, and monitor every execution, token and credit.

## Status

Early development. The engineering foundation is in place: the Rust API with health, readiness, request IDs, tracing and OpenAPI, the responsive web shell in English and Bangla, the local Docker stack and CI. Accounts (sign-up, email confirmation, sign-in, password reset) and organizations (workspaces, members, invitations, teams, audit log) work end to end in the web app. The admin module's API is in place (platform staff roles, two-step verification, users, organizations, roles, audit log); the Admin Portal web app comes next.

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

The owner must set up two-step verification (an authenticator app) before any admin endpoint answers. The command is recorded in the platform audit log.

`pnpm stack:down` stops the stack. `pnpm stack:down -v` also deletes local data. `pnpm stack:logs api` follows one service's logs.

Host ports avoid the usual defaults and the ports your other local projects use: web 6080, API 8110, Postgres 5442, Redis 6389. Change any of them in `.env`. To open the site by IP or domain, set `DHABOK_PUBLIC_HOST` (or `DHABOK_PUBLIC_URL` for HTTPS) in the "Site address" block of `.env`; everything else follows from it.

### Develop on the host

```sh
pnpm infra:up             # Postgres, Redis, SeaweedFS (S3) and Mailpit only
pnpm migrate              # apply database migrations
pnpm dev:api              # Rust API on http://localhost:8110
pnpm install && pnpm dev:web   # web app on http://localhost:3010
```

### Checks

| Command | Runs |
|---|---|
| `pnpm lint` | rustfmt, clippy (warnings are errors), ESLint, TypeScript |
| `pnpm test` | Rust unit and HTTP tests, web unit tests |
| `pnpm test:integration` | Adapters against the real services (needs `pnpm infra:up`) |
| `pnpm test:e2e` | Playwright: the shell at 375, 768, 1024 and 1440 px, in English and Bangla, light and dark, with accessibility checks (needs the API running) |
| `cargo deny check` | Dependency licences and security advisories |

After an intended API change, refresh the committed OpenAPI document with `UPDATE_OPENAPI=1 cargo test -p dhabok-api --test openapi_snapshot`.

### Repository layout

```
apps/api/               Rust HTTP API (Axum)
apps/web/               Next.js web app
crates/platform-core/   Shared types: IDs, error envelope (no I/O)
crates/infrastructure/  PostgreSQL, Redis, object storage, mail, encryption, telemetry adapters
crates/identity/        Accounts, sessions, passwords, two-step verification
crates/tenancy/         Organizations, workspaces, members, roles, invitations
crates/admin/           Admin module: platform staff access, users, organizations, audit
migrations/             SQL migrations (SQLx)
deploy/                 Dockerfiles, Nginx config and the Compose stack
scripts/                Cross-platform helper scripts
```

## License

All rights reserved. No license is granted at this time.
