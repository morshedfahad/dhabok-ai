# Dhabok AI

**Dhabok AI** (Bangla ধাবক, "runner") is a multi-tenant, modular AI agent platform: agents that run your work. Each agent is called a *doot* (দূত, "envoy").

Individuals, businesses, schools and enterprises subscribe to the modules they need, configure specialized agents, compose workflows, connect authorized tools, and monitor every execution, token and credit.

## Status

Early development. The architecture and plan are complete. The engineering foundation (Phase 1) is next.

## Technology

- **Backend:** Rust (Axum, Tokio, SQLx, Serde). A modular monolith with isolated workers.
- **Frontend:** Next.js, React, TypeScript, Tailwind CSS, shadcn/ui.
- **Browser automation:** an isolated Node.js + Playwright worker.
- **Data:** PostgreSQL (system of record), Redis (cache only), S3-compatible object storage.
- **Observability:** OpenTelemetry.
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

Setup instructions arrive with Phase 1 (Docker Compose stack, Rust API and web app).

## License

All rights reserved. No license is granted at this time.
