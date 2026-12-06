# syntax=docker/dockerfile:1.7
# Dhabok AI browser worker (apps/browser): Node.js + Playwright driving the
# distribution's Chromium, non-root, read-only filesystem.
# Build from the repository root:
#   docker build -f deploy/docker/browser.Dockerfile -t dhabok-browser .

FROM node:24.22.3-alpine AS deps
ENV PNPM_HOME=/pnpm COREPACK_ENABLE_DOWNLOAD_PROMPT=0
RUN corepack enable
WORKDIR /app
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY apps/browser/package.json apps/browser/package.json
RUN --mount=type=cache,id=pnpm-store,target=/pnpm/store \
    pnpm install --frozen-lockfile --prod --filter @dhabok/browser

FROM node:24.22.3-alpine AS runtime
ENV NODE_ENV=production \
    CHROMIUM_PATH=/usr/bin/chromium-browser \
    PORT=8090 \
    HOME=/tmp
# Chromium from Alpine, plus the latest security fixes. No extra fonts: the
# worker reads page text, it doesn't take pictures.
RUN apk upgrade --no-cache \
 && apk add --no-cache chromium
# The worker needs only `node`; npm, npx and corepack are removed.
RUN rm -rf /usr/local/lib/node_modules/npm /usr/local/lib/node_modules/corepack \
      /usr/local/bin/npm /usr/local/bin/npx /usr/local/bin/corepack /opt/yarn* \
      /usr/local/bin/yarn /usr/local/bin/yarnpkg
WORKDIR /app/apps/browser
COPY --from=deps /app/node_modules /app/node_modules
COPY --from=deps /app/apps/browser/node_modules ./node_modules
COPY apps/browser/package.json ./
COPY apps/browser/src ./src
USER node
EXPOSE 8090
CMD ["node", "src/server.ts"]
