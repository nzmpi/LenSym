// Needs a PostgreSQL superuser at DATABASE_URL; runs in a throwaway database. The engine is a scripted fake.
import { randomUUID } from "node:crypto";
import { create } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { MetricQuantilesSchema, type StreamProgressResponse } from "@lensym/proto/engine";
import { afterAll, afterEach, beforeAll, expect, test, vi } from "vitest";
import pg from "pg";
import { buildApp } from "../src/app.ts";
import { migrate } from "../src/db/migrate.ts";
import { seedScenarios } from "../src/scenarios.ts";

const adminUrl = process.env.DATABASE_URL;
if (!adminUrl) throw new Error("DATABASE_URL is required");
const dbName = `lensym_test_${randomUUID().replaceAll("-", "")}`;
const url = new URL(adminUrl);
url.pathname = `/${dbName}`;

type Update = StreamProgressResponse["update"];

// Per run, a queue of stream steps: an update, an error, or the end of the stream.
class FakeEngine {
  startError?: ConnectError;
  // Set to hold startRun until it resolves.
  startGate?: Promise<void>;
  started: { runId: string; masterSeed: bigint; numPaths: number }[] = [];
  cancelled: string[] = [];
  private steps = new Map<string, (Update | Error | null)[]>();
  private wake = new Map<string, () => void>();

  push(runId: string, step: Update | Error | null) {
    const q = this.steps.get(runId) ?? [];
    q.push(step);
    this.steps.set(runId, q);
    this.wake.get(runId)?.();
  }

  startRun = async (req: { runId: string; masterSeed: bigint; numPaths: number }) => {
    await this.startGate;
    if (this.startError) throw this.startError;
    this.started.push(req);
    return { engineVersion: "0.1.0", gitSha: "abc123", scenarioHash: "a".repeat(64) };
  };

  cancelRun = async ({ runId }: { runId: string }) => {
    this.cancelled.push(runId);
    return {};
  };

  streamProgress = ({ runId }: { runId: string }, { signal }: { signal: AbortSignal }) => {
    const self = this;
    return (async function* () {
      for (;;) {
        const q = self.steps.get(runId) ?? [];
        if (!q.length) {
          await new Promise<void>((r) => {
            self.wake.set(runId, r);
            signal.addEventListener("abort", () => r(), { once: true });
          });
          if (signal.aborted) return;
          continue;
        }
        const step = q.shift()!;
        if (step === null) return;
        if (step instanceof Error) throw step;
        yield { runId, update: step } as StreamProgressResponse;
      }
    })();
  };
}

const progress = (n: number, total: number, started = true): Update => ({
  case: "progress",
  value: { pathsCompleted: n, pathsTotal: total, started } as never,
});
const summary = (): Update => ({
  case: "summary",
  value: {
    pathsCompleted: 2,
    resultHash: "b".repeat(64),
    rowsWritten: 2n ** 53n + 1n,
    metrics: [create(MetricQuantilesSchema, { name: "deficit_usd", min: "0", p50: "1", p90: "2", p95: "3", p99: "4", max: "5" })],
  } as never,
});
const cancelled: Update = { case: "cancelled", value: {} as never };

const admin = new pg.Client(adminUrl);
const pool = new pg.Pool({ connectionString: url.toString() });
let engine: FakeEngine;
let app: ReturnType<typeof buildApp>;
let base: string;

async function newApp() {
  engine = new FakeEngine();
  app = buildApp({ pg: pool, engine } as never, { logger: false });
  base = await app.listen({ host: "127.0.0.1", port: 0 });
}

beforeAll(async () => {
  await admin.connect();
  await admin.query(`CREATE DATABASE ${dbName}`);
  await migrate(url.toString());
  await seedScenarios(pool, new URL("../../scenarios/", import.meta.url));
  await newApp();
});

afterEach(async () => {
  await app.close();
  await newApp();
});

afterAll(async () => {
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

const start = (body: object = {}) =>
  app.inject({ method: "POST", url: "/runs", payload: { scenarioId: "price-crash", seed: "42", numPaths: 2, ...body } });
const get = async (id: string) => (await app.inject(`/runs/${id}`)).json();
const cancel = (id: string) => app.inject({ method: "POST", url: `/runs/${id}/cancel` });
const until = (id: string, status: string) => vi.waitFor(async () => expect((await get(id)).status).toBe(status), { timeout: 5000 });

// Reads SSE events until the server closes the stream.
async function events(id: string, onFirst?: () => void) {
  const res = await fetch(`${base}/runs/${id}/events`);
  expect(res.headers.get("content-type")).toBe("text/event-stream");
  const out: { event: string; data: { status?: string } }[] = [];
  let buf = "";
  for await (const chunk of res.body!.pipeThrough(new TextDecoderStream())) {
    buf += chunk;
    let i;
    while ((i = buf.indexOf("\n\n")) >= 0) {
      const block = buf.slice(0, i);
      buf = buf.slice(i + 2);
      const event = /^event: (.*)$/m.exec(block)?.[1];
      const data = /^data: (.*)$/m.exec(block)?.[1];
      if (event && data) out.push({ event, data: JSON.parse(data) });
      if (out.length === 1) onFirst?.();
    }
  }
  return out;
}

test("start, stream progress over SSE, complete on the summary", async () => {
  const res = await start({ seed: "18446744073709551615" });
  expect(res.statusCode).toBe(201);
  const run = res.json();
  expect(run).toMatchObject({ status: "queued", scenarioVersion: 1, seed: "18446744073709551615", engineVersion: "0.1.0", gitSha: "abc123", startedAt: null });
  expect(engine.started).toMatchObject([{ runId: run.id, masterSeed: 2n ** 64n - 1n, numPaths: 2 }]);

  const seen = await events(run.id, () => {
    engine.push(run.id, progress(1, 2));
    engine.push(run.id, progress(2, 2));
    engine.push(run.id, summary());
  });
  expect(seen.map((e) => e.event)).toEqual(["status", "status", "progress", "progress", "status"]);
  expect(seen.slice(0, 2).map((e) => e.data.status)).toEqual(["queued", "running"]);
  expect(seen[2].data).toEqual({ pathsCompleted: 1, pathsTotal: 2 });
  expect(seen.at(-1)!.data).toMatchObject({ status: "completed", resultHash: "b".repeat(64), rowsWritten: String(2n ** 53n + 1n) });
  expect((await get(run.id)).metrics).toEqual([{ name: "deficit_usd", min: "0", p50: "1", p90: "2", p95: "3", p99: "4", max: "5" }]);

  // A terminal run: one status event, then the stream closes.
  expect((await events(run.id)).map((e) => e.data.status)).toEqual(["completed"]);
});

test("a run stays queued, with no start time, until the engine starts it", async () => {
  const { id } = (await start()).json();
  engine.push(id, progress(0, 2, false));
  await new Promise((r) => setTimeout(r, 100));
  expect(await get(id)).toMatchObject({ status: "queued", startedAt: null });
  engine.push(id, progress(0, 2));
  await until(id, "running");
  expect((await get(id)).startedAt).not.toBeNull();
  // A queued run is cancelled on the engine, which ends it before it starts.
  const { id: queued } = (await start()).json();
  expect((await cancel(queued)).statusCode).toBe(202);
  expect(engine.cancelled).toEqual([queued]);
  engine.push(queued, cancelled);
  await until(queued, "cancelled");
  expect((await get(queued)).startedAt).toBeNull();
  engine.push(id, summary());
  await until(id, "completed");
});

test("a late SSE client gets the latest progress after the status", async () => {
  const { id } = (await start()).json();
  engine.push(id, progress(1, 2));
  await new Promise((r) => setTimeout(r, 100));
  const seen = await events(id, () => setTimeout(() => engine.push(id, summary()), 50));
  expect(seen.map((e) => e.event)).toEqual(["status", "progress", "status"]);
});

test("engine rejects the scenario: 400, run failed", async () => {
  engine.startError = new ConnectError("invalid scenario: x", Code.InvalidArgument);
  const res = await start();
  expect(res.statusCode).toBe(400);
  expect(res.json().run).toMatchObject({ status: "failed", error: "invalid scenario: x", startedAt: null });
});

test("engine down at start: 503, run failed, best-effort cancel", async () => {
  engine.startError = new ConnectError("connect ECONNREFUSED", Code.Unavailable);
  const res = await start();
  expect(res.statusCode).toBe(503);
  const run = res.json().run;
  expect(run).toMatchObject({ status: "failed", error: "engine unavailable: connect ECONNREFUSED" });
  expect(engine.cancelled).toEqual([run.id]);
});

test.each([
  ["after the engine accepts the run", undefined, /^could not start the run: Error: postgres down$/],
  ["while the engine is down", new ConnectError("connect ECONNREFUSED", Code.Unavailable), /^engine unavailable: connect ECONNREFUSED$/],
])("Postgres lost %s: 500, then failed once Postgres is back, never started again", async (_, startError, error) => {
  const query = vi.spyOn(pool, "query");
  const startRun = vi.spyOn(engine, "startRun").mockImplementation(async () => {
    query.mockRejectedValue(new Error("postgres down") as never);
    if (startError) throw startError;
    return { engineVersion: "0.1.0", gitSha: "abc123", scenarioHash: "a".repeat(64) };
  });
  try {
    expect((await start()).statusCode).toBe(500);
  } finally {
    query.mockRestore();
  }
  const id = startRun.mock.calls[0][0].runId;
  expect((await get(id)).status).toBe("pending");
  await until(id, "failed");
  expect((await get(id)).error).toMatch(error);
  expect(startRun).toHaveBeenCalledTimes(1);
  expect(engine.cancelled).toEqual([id]);
});

test("cancel: 202, then cancelled from the stream; 409 after; 404 unknown", async () => {
  const { id } = (await start()).json();
  const res = await cancel(id);
  expect(res.statusCode).toBe(202);
  expect(res.json().cancelRequestedAt).not.toBeNull();
  expect(engine.cancelled).toContain(id);
  engine.push(id, cancelled);
  await until(id, "cancelled");
  expect((await get(id)).error).toBeNull();
  expect((await cancel(id)).statusCode).toBe(409);
  expect((await cancel("nope")).statusCode).toBe(404);
  expect((await app.inject("/runs/nope")).statusCode).toBe(404);
});

test("a cancel that loses to completion leaves the run completed", async () => {
  const { id } = (await start()).json();
  expect((await cancel(id)).statusCode).toBe(202);
  engine.push(id, summary());
  await until(id, "completed");
});

test("an engine-shutdown cancel, with no cancel requested, is a failure", async () => {
  const { id } = (await start()).json();
  engine.push(id, cancelled);
  await until(id, "failed");
  expect((await get(id)).error).toBe("cancelled by engine shutdown");
});

test("a dropped stream is re-attached; the engine's replay finishes the run", async () => {
  const { id } = (await start()).json();
  engine.push(id, new ConnectError("reset", Code.Unavailable));
  engine.push(id, null);
  engine.push(id, { case: "failure", value: { message: "sink write failed" } as never });
  await until(id, "failed");
  expect((await get(id)).error).toBe("sink write failed");
});

test("the engine forgot the run: failed", async () => {
  const { id } = (await start()).json();
  engine.push(id, new ConnectError("unknown run", Code.NotFound));
  await until(id, "failed");
  expect((await get(id)).error).toMatch(/engine lost the run/);
});

test("after an API restart: queued and running runs are followed, pending ones started again, then cancelled if asked", async () => {
  const { id: queued } = (await start()).json();
  const { id: running } = (await start()).json();
  engine.push(running, progress(0, 2));
  await until(running, "running");
  await app.close(); // the "crash": no terminal write happens
  const pending = randomUUID();
  await pool.query(
    "INSERT INTO runs (id, scenario_id, scenario_version, seed, num_paths, cancel_requested_at) VALUES ($1, 'price-crash', 1, 7, 3, now())",
    [pending],
  );
  // Runs that earlier tests left active belong to no test; end them so they are not resumed.
  await pool.query(
    "UPDATE runs SET status = 'failed', error = 'test', finished_at = now() WHERE status IN ('queued', 'running') AND id NOT IN ($1, $2)",
    [queued, running],
  );
  await newApp();
  expect(await app.runs.resume()).toBe(3);
  engine.push(running, summary());
  await until(running, "completed");
  engine.push(queued, progress(0, 2));
  await until(queued, "running");
  engine.push(queued, summary());
  await until(queued, "completed");
  await until(pending, "queued");
  expect(engine.started).toMatchObject([{ runId: pending, masterSeed: 7n, numPaths: 3 }]);
  await vi.waitFor(() => expect(engine.cancelled).toEqual([pending]));
  engine.push(pending, cancelled);
  await until(pending, "cancelled");
});

test("after an API restart: a cancel while the pending run's StartRun is in flight reaches the engine", async () => {
  await pool.query("UPDATE runs SET status = 'failed', error = 'test', finished_at = now() WHERE status IN ('pending', 'queued', 'running')");
  const id = randomUUID();
  await pool.query("INSERT INTO runs (id, scenario_id, scenario_version, seed, num_paths) VALUES ($1, 'price-crash', 1, 7, 3)", [id]);
  let release!: () => void;
  engine.startGate = new Promise((r) => (release = r));
  expect(await app.runs.resume()).toBe(1);
  await new Promise((r) => setTimeout(r, 100)); // the follower is now inside startRun
  expect((await cancel(id)).statusCode).toBe(202);
  release();
  await vi.waitFor(() => expect(engine.cancelled).toEqual([id]));
  engine.push(id, cancelled);
  await until(id, "cancelled");
});

test("after an API restart: SSE clients see a resumed pending run become queued", async () => {
  await pool.query("UPDATE runs SET status = 'failed', error = 'test', finished_at = now() WHERE status IN ('pending', 'queued', 'running')");
  const id = randomUUID();
  await pool.query("INSERT INTO runs (id, scenario_id, scenario_version, seed, num_paths) VALUES ($1, 'price-crash', 1, 7, 3)", [id]);
  let release!: () => void;
  engine.startGate = new Promise((r) => (release = r));
  expect(await app.runs.resume()).toBe(1);
  const seen = await events(id, () => {
    release();
    engine.push(id, cancelled);
  });
  expect(seen.map((e) => e.data.status)).toEqual(["pending", "queued", "failed"]);
});

test("400, 404 on start", async () => {
  expect((await start({ seed: 42 })).statusCode).toBe(400);
  expect((await start({ numPaths: 1_000_001 })).statusCode).toBe(400);
  expect((await start({ scenarioId: "nope" })).statusCode).toBe(404);
  expect((await start({ scenarioVersion: 99 })).statusCode).toBe(404);
  expect((await start({ scenarioVersion: 2 ** 31 })).statusCode).toBe(400);
});
