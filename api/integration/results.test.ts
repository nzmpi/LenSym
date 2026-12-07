// Needs a PostgreSQL superuser at DATABASE_URL and ClickHouse (LENSYM_CLICKHOUSE_*) with the lensym schema.
// Postgres runs in a throwaway database; ClickHouse rows use random run ids and are deleted afterwards.
import { randomUUID } from "node:crypto";
import { create, toBinary } from "@bufbuild/protobuf";
import { createClient as createClickHouse } from "@clickhouse/client";
import { EventSchema } from "@lensym/proto/event";
import { afterAll, beforeAll, expect, test } from "vitest";
import pg from "pg";
import { buildApp } from "../src/app.ts";
import { migrate } from "../src/db/migrate.ts";
import { seedScenarios } from "../src/scenarios.ts";

const adminUrl = process.env.DATABASE_URL;
if (!adminUrl) throw new Error("DATABASE_URL is required");
const dbName = `lensym_test_${randomUUID().replaceAll("-", "")}`;
const url = new URL(adminUrl);
url.pathname = `/${dbName}`;

const admin = new pg.Client(adminUrl);
const pool = new pg.Pool({ connectionString: url.toString() });
const ch = createClickHouse({
  url: process.env.LENSYM_CLICKHOUSE_URL,
  username: process.env.LENSYM_CLICKHOUSE_USER,
  password: process.env.LENSYM_CLICKHOUSE_PASSWORD,
  database: "lensym",
  clickhouse_settings: { output_format_json_quote_64bit_integers: 1 },
});
const app = buildApp({ pg: pool, clickhouse: ch, engine: {} } as never, { logger: false });

const done = randomUUID();
const running = randomUUID();
const other = randomUUID();
const BIG = (2n ** 256n - 1n).toString();
const metrics = [{ name: "deficit_usd", min: "0", p50: "1", p90: "2", p95: "3", p99: "4", max: "5" }];

const evt = (kind: object) => Buffer.from(toBinary(EventSchema, create(EventSchema, { kind: kind as never }))).toString("hex");

beforeAll(async () => {
  await admin.connect();
  await admin.query(`CREATE DATABASE ${dbName}`);
  await migrate(url.toString());
  await seedScenarios(pool, new URL("../../scenarios/", import.meta.url));
  for (const [id, status] of [[done, "completed"], [running, "running"], [other, "completed"]]) {
    const c = status === "completed";
    await pool.query(
      `INSERT INTO runs (id, scenario_id, scenario_version, seed, num_paths, status, started_at, engine_version, git_sha, scenario_hash,
         finished_at, result_hash, rows_written, metrics)
       VALUES ($1, 'price-crash', 1, 1, 2, $2, now(), 'v', 'g', $3, $4, $5, $6, $7)`,
      [id, status, "a".repeat(64), c ? new Date() : null, c ? "b".repeat(64) : null, c ? 1 : null, c ? JSON.stringify(metrics) : null],
    );
  }
  // Path 0 of `done`: 5 events (one with bytes that are not valid UTF-8), 2 snapshots. Path 1 and run `other` get one event each.
  const ev = (run: string, path: number, seq: number, kind: object) => ({ run_id: run, path, seq, time_ms: seq * 10, event: evt(kind) });
  // JSON inserts would UTF-8 encode raw bytes, so insert them through unhex().
  const rows = [
    ev(done, 0, 0, { case: "priceStep", value: { asset: 1, seed: 2n ** 64n - 1n } }),
    ev(done, 0, 1, { case: "heartbeat", value: { asset: 0 } }),
    ev(done, 0, 2, { case: "oracleArrival", value: { asset: 0, seq: 1n, publishedAt: 5n, price: new Uint8Array([0xff, 0xfe, 0x80]) } }),
    ev(done, 0, 3, { case: "takeSnapshot", value: {} }),
    ev(done, 0, 4, { case: "withdraw", value: { index: 3 } }),
    ev(done, 1, 0, { case: "heartbeat", value: { asset: 9 } }),
    ev(other, 0, 0, { case: "heartbeat", value: { asset: 7 } }),
  ];
  for (const r of rows) {
    await ch.command({
      query: "INSERT INTO events SELECT {run_id:String}, {path:UInt32}, {seq:UInt32}, {time_ms:UInt64}, unhex({event:String})",
      query_params: r,
    });
  }
  const reserve = { supplied: BIG, debt: "2", cash: "3", utilisation: "4", liquidity_rate: "5", variable_borrow_rate: "6", deficit: "7", treasury_accrued: "8", treasury_fees: "9" };
  const snap = (path: number, time_ms: number, run_id = done) => ({
    run_id, path, time_ms, reserves: [reserve], prices: [{ true_price: "1", on_chain_price: "2", error_bps: -5, staleness_ms: 3 }],
    hf_buckets: [{ accounts: 1, debt_usd: BIG }], liquidatable_debt_usd: "0", min_hf: BIG,
  });
  const liq = (run_id: string, path: number, time_ms: number, liquidator: number) => ({
    run_id, path, time_ms, liquidator, borrower: 1, collateral: 0, debt: 1, debt_repaid: BIG, collateral_seized: "2", protocol_fee: "3",
    bad_debt: true, debt_repaid_usd: "4", collateral_seized_usd: "5",
  });
  await ch.insert({ table: "liquidations", format: "JSONEachRow", values: [liq(done, 0, 30, 1), liq(done, 0, 20, 0), liq(done, 1, 5, 0), liq(other, 0, 1, 0)] });
  await ch.insert({ table: "path_timeseries", format: "JSONEachRow", values: [snap(0, 20), snap(0, 10), snap(1, 10), snap(0, 10, other)] });
});

afterAll(async () => {
  for (const t of ["events", "path_timeseries", "liquidations"]) {
    await ch.command({ query: `DELETE FROM ${t} WHERE run_id IN ({a:String}, {b:String}, {c:String})`, query_params: { a: done, b: running, c: other }, clickhouse_settings: { mutations_sync: "2" } });
  }
  await ch.close();
  await app.close();
  await pool.end();
  // pool.end() resolves before the sockets finish closing; dropping WITH (FORCE) then kills them mid-close
  // and the pool, which no longer listens, reports an unhandled 57P01. Wait for them to go first.
  for (let i = 0; i < 100; i++) {
    const { rowCount } = await admin.query("SELECT 1 FROM pg_stat_activity WHERE datname = $1", [dbName]);
    if (!rowCount) break;
    await new Promise((r) => setTimeout(r, 50));
  }
  await admin.query(`DROP DATABASE IF EXISTS ${dbName} WITH (FORCE)`);
  await admin.end();
});

const get = (u: string) => app.inject(u);

test("metrics: Postgres quantiles; 404 unknown run, 409 not completed", async () => {
  expect((await get(`/runs/${done}/metrics`)).json()).toEqual(metrics);
  expect((await get("/runs/nope/metrics")).statusCode).toBe(404);
  const res = await get(`/runs/${running}/metrics`);
  expect(res.statusCode).toBe(409);
  for (const p of ["paths/0/timeseries", "paths/0/events"]) expect((await get(`/runs/${running}/${p}`)).statusCode).toBe(409);
});

test("timeseries: ordered by time, only this run and path, UInt256 as exact strings", async () => {
  const rows = (await get(`/runs/${done}/paths/0/timeseries`)).json();
  expect(rows.map((r: { time_ms: string }) => r.time_ms)).toEqual(["10", "20"]);
  expect(rows[0]).not.toHaveProperty("run_id");
  expect(rows[0].min_hf).toBe(BIG);
  expect(rows[0].reserves[0].supplied).toBe(BIG);
  expect(rows[0].hf_buckets[0].debt_usd).toBe(BIG);
  expect(rows[0].prices[0]).toEqual({ true_price: "1", on_chain_price: "2", error_bps: "-5", staleness_ms: "3" });
  expect((await get(`/runs/${done}/paths/1/timeseries`)).json()).toHaveLength(1);
});

test("events: decoded to JSON and paged by seq", async () => {
  const p1 = (await get(`/runs/${done}/paths/0/events?limit=2`)).json();
  expect(p1.events).toEqual([
    { seq: 0, time_ms: "0", event: { priceStep: { asset: 1, seed: String(2n ** 64n - 1n) } } },
    { seq: 1, time_ms: "10", event: { heartbeat: { asset: 0 } } },
  ]);
  expect(p1.nextAfterSeq).toBe(1);
  const p2 = (await get(`/runs/${done}/paths/0/events?limit=2&afterSeq=1`)).json();
  expect(p2.events[0]).toEqual({ seq: 2, time_ms: "20", event: { oracleArrival: { asset: 0, seq: "1", publishedAt: "5", price: "//6A" } } });
  expect(p2.events[1].event).toEqual({ takeSnapshot: {} });
  const p3 = (await get(`/runs/${done}/paths/0/events?limit=2&afterSeq=3`)).json();
  expect(p3.events.map((e: { seq: number }) => e.seq)).toEqual([4]);
  expect(p3.nextAfterSeq).toBeNull();
  expect((await get(`/runs/${done}/paths/1/events`)).json().events).toEqual([{ seq: 0, time_ms: "0", event: { heartbeat: { asset: 9 } } }]);
});

test("events: kinds filter is server-side, so pages stay full", async () => {
  const p1 = (await get(`/runs/${done}/paths/0/events?kinds=heartbeat,withdraw&limit=1`)).json();
  expect(p1.events.map((e: { seq: number }) => e.seq)).toEqual([1]);
  expect(p1.nextAfterSeq).toBe(1);
  const p2 = (await get(`/runs/${done}/paths/0/events?kinds=heartbeat,withdraw&limit=1&afterSeq=1`)).json();
  expect(p2.events).toEqual([{ seq: 4, time_ms: "40", event: { withdraw: { index: 3 } } }]);
  expect((await get(`/runs/${done}/paths/0/events?kinds=sendCapital`)).json()).toEqual({ events: [], nextAfterSeq: null });
  // Everything but price steps and snapshots, the UI default.
  const ui = (await get(`/runs/${done}/paths/0/events?kinds=heartbeat,oracleArrival,withdraw,liquidationAttempt,sendCapital,capitalArrival`)).json();
  expect(ui.events.map((e: { seq: number }) => e.seq)).toEqual([1, 2, 4]);
  for (const k of ["", "nope", "heartbeat,", "price_step"]) expect((await get(`/runs/${done}/paths/0/events?kinds=${k}`)).statusCode, k).toBe(400);
});

test("liquidations: ordered by time, this run and path, exact values; same 404/409/400 rules", async () => {
  const rows = (await get(`/runs/${done}/paths/0/liquidations`)).json();
  expect(rows.map((r: { time_ms: string }) => r.time_ms)).toEqual(["20", "30"]);
  expect(rows[0]).not.toHaveProperty("run_id");
  expect(rows[0]).toMatchObject({ liquidator: 0, bad_debt: true, debt_repaid: BIG, debt_repaid_usd: "4" });
  expect((await get(`/runs/${done}/paths/1/liquidations`)).json()).toHaveLength(1);
  expect((await get(`/runs/${done}/paths/2/liquidations`)).statusCode).toBe(404);
  expect((await get(`/runs/nope/paths/0/liquidations`)).statusCode).toBe(404);
  expect((await get(`/runs/${running}/paths/0/liquidations`)).statusCode).toBe(409);
  expect((await get(`/runs/${done}/paths/x/liquidations`)).statusCode).toBe(400);
});

test("GET /runs: newest first, keyset-paged, filtered", async () => {
  const ids = (r: { runs: { id: string }[] }) => r.runs.map((x) => x.id);
  const all = (await get("/runs")).json();
  expect(ids(all)).toEqual([other, running, done]);
  expect(all.nextBefore).toBeNull();
  expect(all.runs[2]).toEqual((await get(`/runs/${done}`)).json());
  const p1 = (await get("/runs?limit=2")).json();
  expect(ids(p1)).toEqual([other, running]);
  const p2 = (await get(`/runs?limit=2&before=${p1.nextBefore}`)).json();
  expect(ids(p2)).toEqual([done]);
  expect(p2.nextBefore).toBeNull();
  expect(ids((await get("/runs?status=running")).json())).toEqual([running]);
  expect(ids((await get("/runs?scenario_id=nope")).json())).toEqual([]);
  expect(ids((await get("/runs?status=completed&scenario_id=price-crash")).json())).toEqual([other, done]);
  for (const q of ["limit=0", "limit=201", "limit=x", "status=bogus"]) expect((await get(`/runs?${q}`)).statusCode, q).toBe(400);
});

test("bad input: 400 for bad path / paging, 404 for a path outside the run", async () => {
  for (const u of ["paths/x/events", "paths/0/events?limit=0", "paths/0/events?limit=1001", "paths/0/events?afterSeq=-2", "paths/4294967296/timeseries"]) {
    expect((await get(`/runs/${done}/${u}`)).statusCode, u).toBe(400);
  }
  expect((await get(`/runs/${done}/paths/2/events`)).statusCode).toBe(404);
});

test("paths from DETAIL_PATHS on: 404 that says detail is not stored", async () => {
  const big = randomUUID();
  await pool.query(
    `INSERT INTO runs (id, scenario_id, scenario_version, seed, num_paths, status, started_at, engine_version, git_sha, scenario_hash,
       finished_at, result_hash, rows_written, metrics)
     VALUES ($1, 'price-crash', 1, 1, 2000, 'completed', now(), 'v', 'g', $2, now(), $3, 1, $4)`,
    [big, "a".repeat(64), "b".repeat(64), JSON.stringify(metrics)],
  );
  for (const p of ["timeseries", "events", "liquidations"]) {
    expect((await get(`/runs/${big}/paths/999/${p}`)).statusCode, p).toBe(200);
    const r = await get(`/runs/${big}/paths/1000/${p}`);
    expect(r.statusCode, p).toBe(404);
    expect(r.json().error, p).toMatch(/^detail stored only for paths 0\.\.999/);
  }
  await pool.query("DELETE FROM runs WHERE id = $1", [big]);
});

test("run_id is a bound parameter", async () => {
  // Not a run: rejected by Postgres lookup before ClickHouse, and a quote in the id never reaches SQL text.
  expect((await get(`/runs/${encodeURIComponent("x' OR 1=1 --")}/paths/0/events`)).statusCode).toBe(404);
});

test("DELETE /runs/:id: 204 removes the run and its ClickHouse rows; 404 unknown; 409 not finished", async () => {
  const gone = randomUUID();
  await pool.query(
    `INSERT INTO runs (id, scenario_id, scenario_version, seed, num_paths, status, started_at, engine_version, git_sha, scenario_hash,
       finished_at, error)
     VALUES ($1, 'price-crash', 1, 1, 2, 'failed', now(), 'v', 'g', $2, now(), 'x')`,
    [gone, "a".repeat(64)],
  );
  // Copies of `done`'s rows under the new run id, plus a path_summary row.
  for (const t of ["events", "path_timeseries", "liquidations"]) {
    await ch.command({ query: `INSERT INTO ${t} SELECT * REPLACE ({gone:String} AS run_id) FROM (SELECT * FROM ${t} WHERE run_id = {done:String})`, query_params: { gone, done } });
  }
  await ch.command({ query: "INSERT INTO path_summary (run_id, path) VALUES ({gone:String}, 0)", query_params: { gone } });
  const count = async (run: string) => {
    let n = 0;
    for (const t of ["events", "path_timeseries", "liquidations", "path_summary"]) {
      const rs = await ch.query({ query: `SELECT count() AS n FROM ${t} WHERE run_id = {run:String}`, query_params: { run }, format: "JSONEachRow" });
      n += Number((await rs.json<{ n: string }>())[0].n);
    }
    return n;
  };
  const before = await count(done);
  expect(await count(gone)).toBe(before + 1);

  const del = (id: string) => app.inject({ method: "DELETE", url: `/runs/${encodeURIComponent(id)}` });
  expect((await del(running)).statusCode).toBe(409);
  expect((await get(`/runs/${running}`)).statusCode).toBe(200);
  expect((await del(gone)).statusCode).toBe(204);
  expect(await count(gone)).toBe(0);
  expect(await count(done)).toBe(before); // other runs' rows stay
  expect((await get(`/runs/${gone}`)).statusCode).toBe(404);
  expect((await del(gone)).statusCode).toBe(404);
  expect((await del("x' OR 1=1 --")).statusCode).toBe(404);
});
