# syntax=docker/dockerfile:1.7
# Dhabok AI admin image (the Admin Portal): Next.js standalone build, non-root runtime.
# Build from the repository root:
#   docker build -f deploy/docker/admin.Dockerfile -t dhabok-admin .

FROM node:24.22.3-alpine AS base
ENV PNPM_HOME=/pnpm \
    NEXT_TELEMETRY_DISABLED=1 \
    COREPACK_ENABLE_DOWNLOAD_PROMPT=0
RUN corepack enable
WORKDIR /app

FROM base AS deps
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY apps/admin/package.json apps/admin/package.json
COPY packages/ui/package.json packages/ui/package.json
RUN --mount=type=cache,id=pnpm-store,target=/pnpm/store \
    pnpm install --frozen-lockfile --filter @dhabok/admin...

FROM deps AS build
COPY packages/ui packages/ui
COPY apps/admin apps/admin
RUN pnpm --filter @dhabok/admin build

FROM node:24.22.3-alpine AS runtime
ENV NODE_ENV=production \
    NEXT_TELEMETRY_DISABLED=1 \
    PORT=3000 \
    HOSTNAME=0.0.0.0
WORKDIR /app
# Take the latest Alpine security fixes (e.g. busybox, openssl) published
# after the pinned base image was built; image scans fail on fixed HIGH CVEs.
RUN apk upgrade --no-cache
# The server needs only `node`. Removing npm, npx and corepack shrinks the
# attack surface; their bundled dependencies (for example npm's own undici)
# would otherwise show up in image scans.
RUN rm -rf /usr/local/lib/node_modules/npm /usr/local/lib/node_modules/corepack \
      /usr/local/bin/npm /usr/local/bin/npx /usr/local/bin/corepack /opt/yarn* \
      /usr/local/bin/yarn /usr/local/bin/yarnpkg
# The standalone output carries only the files the server needs.
COPY --from=build --chown=node:node /app/apps/admin/.next/standalone ./
COPY --from=build --chown=node:node /app/apps/admin/.next/static ./apps/admin/.next/static
USER node
EXPOSE 3000
HEALTHCHECK --interval=10s --timeout=4s --start-period=15s --retries=3 \
  CMD ["node", "-e", "fetch('http://127.0.0.1:3000/sign-in').then(r=>process.exit(r.ok?0:1)).catch(()=>process.exit(1))"]
CMD ["node", "apps/admin/server.js"]
