// Needs the compose postgres and clickhouse (DATABASE_URL, LENSYM_CLICKHOUSE_*); no engine.
import { afterAll, expect, test } from "vitest";
import { buildApp } from "../src/app.ts";
import { createClients } from "../src/clients.ts";
import { loadConfig } from "../src/config.ts";

// Port 1: nothing listens, so the engine check fails fast.
const clients = createClients(loadConfig({ ...process.env, LENSYM_ENGINE_URL: "http://127.0.0.1:1" }));
afterAll(() => Promise.all([clients.pg.end(), clients.clickhouse.close()]));

test("health: databases up, engine down is not fatal", async () => {
  const res = await buildApp(clients, { logger: false }).inject("/health");
  expect(res.json()).toEqual({ postgres: "ok", clickhouse: "ok", engine: "error" });
  expect(res.statusCode).toBe(200);
});
