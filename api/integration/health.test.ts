// Needs the compose postgres and clickhouse (DATABASE_URL, LENSYM_CLICKHOUSE_*); no engine.
import { once } from "node:events";
import { afterAll, expect, test } from "vitest";
import pg from "pg";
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

test("pool survives Postgres dropping an idle connection", async () => {
  const [{ pid }] = (await clients.pg.query("SELECT pg_backend_pid() AS pid")).rows; // leaves the client idle in the pool
  const killer = new pg.Client({ connectionString: loadConfig(process.env).databaseUrl });
  await killer.connect();
  expect(clients.pg.listenerCount("error")).toBe(1); // createClients' own; once() below adds a second
  const dropped = once(clients.pg, "error"); // unhandled, this event would crash the process
  await killer.query("SELECT pg_terminate_backend($1)", [pid]);
  await killer.end();
  await dropped;
  expect((await clients.pg.query("SELECT 1 AS one")).rows).toEqual([{ one: 1 }]);
});

test("a checked-out client survives Postgres dropping its connection", async () => {
  const db = await clients.pg.connect();
  const [{ pid }] = (await db.query("SELECT pg_backend_pid() AS pid")).rows;
  const ended = new Promise((r) => db.once("end", r)); // not events.once(): that would add an 'error' listener
  await clients.pg.query("SELECT pg_terminate_backend($1)", [pid]);
  await ended;
  await expect(db.query("SELECT 1")).rejects.toThrow();
  db.release();
  expect((await clients.pg.query("SELECT 1 AS one")).rows).toEqual([{ one: 1 }]);
});
