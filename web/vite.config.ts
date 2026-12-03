import { defineConfig } from "vite";

// The UI calls the API under /api; in dev Vite proxies it (SSE included) to the API.
const api = process.env.LENSYM_API_URL || "http://127.0.0.1:3000";

export default defineConfig({
  server: { proxy: { "/api": { target: api, rewrite: (p) => p.replace(/^\/api/, "") } } },
  preview: { proxy: { "/api": { target: api, rewrite: (p) => p.replace(/^\/api/, "") } } },
});
