# Build context is the repo root (see infra/docker-compose.yml): the workspace lockfile lives there.
FROM node:22.23.5-trixie-slim AS build
WORKDIR /app
COPY package.json package-lock.json ./
COPY web web
RUN npm ci -w web && npm run build -w web

FROM nginxinc/nginx-unprivileged:1.30.1-alpine
COPY web/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=build /app/web/dist /usr/share/nginx/html
EXPOSE 8080
