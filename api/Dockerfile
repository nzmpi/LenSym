# Build context is the repo root (see infra/docker-compose.yml): the workspace lockfile and proto/ live there.
FROM node:22.23.5-trixie-slim AS build
WORKDIR /app
COPY package.json package-lock.json ./
COPY web/package.json web/
COPY proto proto
COPY api/package.json api/
# Dev deps are needed to build: the proto package's prepare script runs buf generate && tsc.
# (npm runs that script even with --ignore-scripts, so prune afterwards instead of a second install.)
RUN npm ci -w api -w proto && npm prune --omit=dev

FROM node:22.23.5-trixie-slim
ENV NODE_ENV=production
WORKDIR /app
COPY --from=build /app/node_modules node_modules
COPY --from=build /app/proto/dist proto/dist
COPY proto/package.json proto/
COPY package.json ./
# Paths the code expects: api/migrations and scenarios/ relative to api/src.
COPY api api
COPY scenarios scenarios
USER node
ENV LENSYM_API_HOST=0.0.0.0
EXPOSE 3000
WORKDIR /app/api
CMD ["node", "src/main.ts"]
