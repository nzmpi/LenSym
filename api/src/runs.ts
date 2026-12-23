import { randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import { fromJson, toJson } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { MetricQuantilesSchema, type StreamProgressResponse } from "@lensym/proto/engine";
import { ScenarioSchema } from "@lensym/proto/scenario";
import type { FastifyBaseLogger, FastifyInstance } from "fastify";
import type pg from "pg";
import type { Clients } from "./clients.ts";

// Same as the engine's lensym_runner::MAX_PATHS.
export const MAX_PATHS = 1_000_000;
const U64_MAX = 2n ** 64n - 1n;
const ENGINE_TIMEOUT_MS = 10_000;
const RETRY_MIN_MS = 500;
const RETRY_MAX_MS = 30_000;
const HEARTBEAT_MS = 15_000;
export const TERMINAL = new Set(["completed", "failed", "cancelled"]);
// pending: StartRun not yet accepted; queued: accepted, waiting for the engine (it runs one at a time); running: started.
const STATUSES = new Set(["pending", "queued", "running", ...TERMINAL]);

const COLS = `id, scenario_id AS "scenarioId", scenario_version AS "scenarioVersion", seed::text AS seed,
  num_paths AS "numPaths", status, engine_version AS "engineVersion", git_sha AS "gitSha",
  scenario_hash AS "scenarioHash", result_hash AS "resultHash", rows_written::text AS "rowsWritten", metrics, error,
  created_at AS "createdAt", started_at AS "startedAt", cancel_requested_at AS "cancelRequestedAt",
  finished_at AS "finishedAt"`;

export type Run = { id: string; status: string } & Record<string, unknown>;
export type RunEvent = { type: "progress"; data: { pathsCompleted: number; pathsTotal: number } } | { type: "status"; data: Run };
type Subscriber = { send: (e: RunEvent) => void; end: () => void };
type Follower = { progress?: RunEvent; subs: Set<Subscriber> };
type Terminal = Exclude<StreamProgressResponse["update"], { case: "progress" } | { case: undefined }>;

export class BadRequest extends Error {}

// Validates a POST /runs body. The seed is a decimal string (uint64 does not fit a JS number).
export function parseStart(body: unknown) {
  const b = (body ?? {}) as Record<string, unknown>;
  if (typeof b !== "object" || Array.isArray(b)) throw new BadRequest("body must be an object");
  const { scenarioId, scenarioVersion, seed, numPaths } = b;
  if (typeof scenarioId !== "string") throw new BadRequest("scenarioId must be a string");
  if (scenarioVersion !== undefined && !(Number.isInteger(scenarioVersion) && (scenarioVersion as number) >= 1 && (scenarioVersion as number) <= 2147483647)) {
    throw new BadRequest("scenarioVersion must be an integer from 1 to 2147483647");
  }
  if (typeof seed !== "string" || !/^\d{1,20}$/.test(seed) || BigInt(seed) > U64_MAX) {
    throw new BadRequest("seed must be a decimal string from 0 to 18446744073709551615");
  }
  if (!Number.isInteger(numPaths) || (numPaths as number) < 1 || (numPaths as number) > MAX_PATHS) {
    throw new BadRequest(`numPaths must be an integer from 1 to ${MAX_PATHS}`);
  }
  return { scenarioId, scenarioVersion: scenarioVersion as number | undefined, seed: BigInt(seed).toString(), numPaths: numPaths as number };
}

const code = (err: unknown) => (err instanceof ConnectError ? err.code : undefined);
const message = (err: unknown) => (err instanceof ConnectError ? err.rawMessage : String(err));

// Run lifecycle. The engine's terminal stream message is the only thing that ends a run.
// shortcut: followers live in this process, so it assumes a single API instance; add a lease (e.g. a
// Postgres advisory lock per run) before running several.
export class Runs {
  private followers = new Map<string, Follower>();
  private abort = new AbortController();

  private pool: pg.Pool;
  private engine: Clients["engine"];
  private log: FastifyBaseLogger;

  constructor(pool: pg.Pool, engine: Clients["engine"], log: FastifyBaseLogger) {
    this.pool = pool;
    this.engine = engine;
    this.log = log;
  }

  async get(id: string) {
    const { rows } = await this.pool.query<Run>(`SELECT ${COLS} FROM runs WHERE id = $1`, [id]);
    return rows[0];
  }

  // Newest first, keyset-paged: `before` is the id of the last run seen. Fetches one extra row to know if more follow.
  async list(o: { limit: number; before?: string; status?: string; scenarioId?: string }) {
    const { rows } = await this.pool.query<Run>(
      `SELECT ${COLS} FROM runs
       WHERE ($1::text IS NULL OR status = $1) AND ($2::text IS NULL OR scenario_id = $2)
         AND ($3::text IS NULL OR (created_at, id) < (SELECT created_at, id FROM runs WHERE id = $3))
       ORDER BY created_at DESC, id DESC LIMIT $4`,
      [o.status ?? null, o.scenarioId ?? null, o.before ?? null, o.limit + 1],
    );
    const runs = rows.slice(0, o.limit);
    return { runs, nextBefore: rows.length > o.limit ? runs[runs.length - 1].id : null };
  }

  // Marks a queued run running once the engine has started it; the updated run, or undefined if it was not queued.
  private async markStarted(id: string) {
    const { rows } = await this.pool.query<Run>(
      `UPDATE runs SET status = 'running', started_at = now() WHERE id = $1 AND status = 'queued' RETURNING ${COLS}`,
      [id],
    );
    return rows[0];
  }

  // Deletes a finished run's row (its ClickHouse rows are deleted first, by DELETE /runs/:id).
  async remove(id: string) {
    await this.pool.query("DELETE FROM runs WHERE id = $1 AND status IN ('completed', 'failed', 'cancelled')", [id]);
  }

  // Inserts a pending run and starts it on the engine. Fails fast: an engine error marks the run failed.
  async start(input: ReturnType<typeof parseStart>) {
    const { rows } = await this.pool.query(
      `SELECT version FROM scenario_versions WHERE scenario_id = $1 AND ($2::int IS NULL OR version = $2)
       ORDER BY version DESC LIMIT 1`,
      [input.scenarioId, input.scenarioVersion ?? null],
    );
    if (!rows[0]) return { status: 404 as const };
    const id = randomUUID();
    await this.pool.query("INSERT INTO runs (id, scenario_id, scenario_version, seed, num_paths) VALUES ($1, $2, $3, $4, $5)", [
      id,
      input.scenarioId,
      rows[0].version,
      input.seed,
      input.numPaths,
    ]);
    try {
      await this.startOnEngine(id);
    } catch (err) {
      const invalid = code(err) === Code.InvalidArgument;
      if (!invalid) {
        // The engine may have accepted the run and only the reply was lost.
        this.engine.cancelRun({ runId: id }, { timeoutMs: ENGINE_TIMEOUT_MS }).catch(() => {});
      }
      const error = invalid ? message(err) : `${err instanceof ConnectError ? "engine unavailable" : "could not start the run"}: ${message(err)}`;
      const run = await this.fail(id, error).catch((e) => {
        // Postgres is down: the follower records the failure once it is back, or the run would stay pending.
        this.follow(id, error);
        throw e;
      });
      return { status: invalid ? (400 as const) : (503 as const), run };
    }
    this.follow(id);
    return { status: 201 as const, run: await this.get(id) };
  }

  // Records the request and asks the engine; the run ends when the engine's stream says so.
  // "engine" is false if the engine could not be told yet; the follower retries when it reconnects.
  async cancel(id: string) {
    const { rows } = await this.pool.query(
      `UPDATE runs SET cancel_requested_at = coalesce(cancel_requested_at, now())
       WHERE id = $1 AND status IN ('pending', 'queued', 'running') RETURNING status`,
      [id],
    );
    if (!rows[0]) return (await this.get(id)) ? "terminal" : "not found";
    // A pending run is cancelled by its follower once StartRun is accepted.
    if (rows[0].status === "pending") return "ok";
    try {
      await this.engine.cancelRun({ runId: id }, { timeoutMs: ENGINE_TIMEOUT_MS });
      return "ok";
    } catch (err) {
      this.log.warn({ err, runId: id }, "cancel: engine unreachable");
      return "engine";
    }
  }

  // After an API restart: follow every non-terminal run (pending ones are started again; StartRun is idempotent).
  async resume() {
    const { rows } = await this.pool.query<{ id: string }>("SELECT id FROM runs WHERE status IN ('pending', 'queued', 'running') ORDER BY created_at");
    for (const { id } of rows) this.follow(id);
    return rows.length;
  }

  // Adds an SSE subscriber; returns undefined if the run has no follower (terminal, or not followed yet).
  subscribe(id: string, sub: Subscriber) {
    const f = this.followers.get(id);
    if (!f) return undefined;
    f.subs.add(sub);
    return { unsubscribe: () => f.subs.delete(sub), progress: () => f.progress };
  }

  close() {
    this.abort.abort();
    for (const f of this.followers.values()) for (const s of f.subs) s.end();
  }

  private async startOnEngine(id: string) {
    const { rows } = await this.pool.query(
      `SELECT r.seed::text AS seed, r.num_paths, v.spec FROM runs r
       JOIN scenario_versions v ON v.scenario_id = r.scenario_id AND v.version = r.scenario_version WHERE r.id = $1`,
      [id],
    );
    const { seed, num_paths, spec } = rows[0];
    const res = await this.engine.startRun(
      { runId: id, scenario: fromJson(ScenarioSchema, spec), masterSeed: BigInt(seed), numPaths: num_paths },
      { timeoutMs: ENGINE_TIMEOUT_MS, signal: this.abort.signal },
    );
    await this.pool.query(
      `UPDATE runs SET status = 'queued', engine_version = $2, git_sha = $3, scenario_hash = $4
       WHERE id = $1 AND status = 'pending'`,
      [id, res.engineVersion, res.gitSha, res.scenarioHash],
    );
  }

  private async fail(id: string, error: string) {
    const { rows } = await this.pool.query<Run>(
      `UPDATE runs SET status = 'failed', error = $2, finished_at = now()
       WHERE id = $1 AND status IN ('pending', 'queued', 'running') RETURNING ${COLS}`,
      [id, error],
    );
    return rows[0] ?? (await this.get(id));
  }

  // Writes the engine's terminal message. The status guard makes a replayed message a no-op.
  private async finish(id: string, update: Terminal) {
    let rows: Run[];
    if (update.case === "summary") {
      const s = update.value;
      // A replayed stream can bring the summary without the started progress; started_at is then approximate.
      ({ rows } = await this.pool.query<Run>(
        `UPDATE runs SET status = 'completed', started_at = coalesce(started_at, now()), finished_at = now(),
           result_hash = $2, rows_written = $3, metrics = $4
         WHERE id = $1 AND status IN ('queued', 'running') RETURNING ${COLS}`,
        [id, s.resultHash, s.rowsWritten.toString(), JSON.stringify(s.metrics.map((m) => toJson(MetricQuantilesSchema, m, { alwaysEmitImplicit: true })))],
      ));
    } else if (update.case === "failure") {
      return this.fail(id, update.value.message || "run failed");
    } else {
      // The engine also cancels runs on shutdown; only a user's cancel counts as cancelled.
      ({ rows } = await this.pool.query<Run>(
        `UPDATE runs SET finished_at = now(),
           status = CASE WHEN cancel_requested_at IS NULL THEN 'failed' ELSE 'cancelled' END,
           error = CASE WHEN cancel_requested_at IS NULL THEN 'cancelled by engine shutdown' END
         WHERE id = $1 AND status IN ('queued', 'running') RETURNING ${COLS}`,
        [id],
      ));
    }
    return rows[0] ?? (await this.get(id));
  }

  // One background follower per run: starts it if pending, relays the engine's progress stream to SSE
  // subscribers, and writes the terminal status. Reconnects with backoff until the run ends.
  // With `error`, the run already failed to start: only records that, and never starts it again.
  private follow(id: string, error?: string) {
    if (this.followers.has(id)) return;
    const f: Follower = { subs: new Set() };
    this.followers.set(id, f);
    const publish = (e: RunEvent) => {
      for (const s of f.subs) s.send(e);
    };
    const { signal } = this.abort;
    void (async () => {
      let delay = RETRY_MIN_MS;
      let final: Run | undefined;
      while (!signal.aborted && !final) {
        try {
          if (error !== undefined) {
            final = await this.fail(id, error);
            break;
          }
          let run = await this.get(id);
          if (!run || TERMINAL.has(run.status)) {
            final = run;
            break;
          }
          if (run.status === "pending") {
            await this.startOnEngine(id);
            // Re-read: a cancel recorded while StartRun was in flight saw "pending" and left it to us.
            run = (await this.get(id)) ?? run;
            publish({ type: "status", data: run });
          }
          if (run.cancelRequestedAt) {
            await this.engine.cancelRun({ runId: id }, { timeoutMs: ENGINE_TIMEOUT_MS, signal }).catch((err) => {
              if (code(err) !== Code.NotFound) throw err;
            });
          }
          for await (const msg of this.engine.streamProgress({ runId: id }, { signal })) {
            delay = RETRY_MIN_MS;
            const u = msg.update;
            if (u.case === "progress") {
              if (u.value.started && run.status === "queued") {
                run = { ...run, status: "running" };
                const started = await this.markStarted(id);
                if (started) publish({ type: "status", data: started });
              }
              f.progress = { type: "progress", data: { pathsCompleted: u.value.pathsCompleted, pathsTotal: u.value.pathsTotal } };
              publish(f.progress);
            } else if (u.case) {
              final = await this.finish(id, u);
              break;
            }
          }
        } catch (err) {
          if (signal.aborted) break;
          const c = code(err);
          if (c === Code.InvalidArgument || c === Code.AlreadyExists) {
            final = await this.fail(id, message(err)).catch(() => undefined);
          } else if (c === Code.NotFound) {
            // The engine restarted and forgot the run, so no terminal message will ever come.
            final = await this.fail(id, "engine lost the run (it restarted)").catch(() => undefined);
          } else {
            this.log.warn({ err, runId: id }, "run follower: retrying");
          }
        }
        if (!final) {
          await sleep(delay, undefined, { signal }).catch(() => {}); // rejects only on abort, which ends the loop
          delay = Math.min(delay * 2, RETRY_MAX_MS);
        }
      }
      this.followers.delete(id);
      if (final) publish({ type: "status", data: final });
      for (const s of f.subs) s.end();
    })();
  }
}

export function runRoutes(app: FastifyInstance, runs: Runs) {
  const notFound = { error: "run not found" };

  // Body: { scenarioId, scenarioVersion? (default latest), seed: "<uint64 as decimal string>", numPaths }.
  // 201 with the queued run (running once the engine starts it); 400 bad input or scenario (run marked failed); 404 unknown scenario; 503 engine down.
  app.post<{ Body: unknown }>("/runs", async (req, reply) => {
    let input;
    try {
      input = parseStart(req.body);
    } catch (err) {
      if (err instanceof BadRequest) return reply.code(400).send({ error: err.message });
      throw err;
    }
    const res = await runs.start(input);
    if (res.status === 404) return reply.code(404).send({ error: "scenario version not found" });
    if (res.status === 201) return reply.code(201).send(res.run);
    return reply.code(res.status).send({ error: res.run?.error, run: res.run });
  });

  // ?limit=1..200 (default 50), ?before=<run id> (an unknown id gives an empty page), ?status=, ?scenario_id=.
  // shortcut: no index on created_at, so this sorts the table; add one when runs reach the tens of thousands.
  app.get<{ Querystring: { limit?: string; before?: string; status?: string; scenario_id?: string } }>("/runs", async (req, reply) => {
    const { limit: l, before, status, scenario_id: scenarioId } = req.query;
    const limit = l === undefined ? 50 : typeof l === "string" && /^\d{1,3}$/.test(l) ? Number(l) : 0;
    const bad = [before, status, scenarioId].some((v) => v !== undefined && typeof v !== "string");
    if (limit < 1 || limit > 200 || bad || (status !== undefined && !STATUSES.has(status))) {
      return reply.code(400).send({ error: `limit must be an integer from 1 to 200 and status one of ${[...STATUSES].join(", ")}` });
    }
    return runs.list({ limit, before, status, scenarioId });
  });

  app.get<{ Params: { id: string } }>("/runs/:id", async (req, reply) => {
    return (await runs.get(req.params.id)) ?? reply.code(404).send(notFound);
  });

  // 202: requested (the final status comes from the engine; a run that was finishing may still complete).
  // 409 if already terminal; 503 if recorded but the engine is unreachable (retried when it reconnects).
  app.post<{ Params: { id: string } }>("/runs/:id/cancel", async (req, reply) => {
    const res = await runs.cancel(req.params.id);
    if (res === "not found") return reply.code(404).send(notFound);
    if (res === "terminal") return reply.code(409).send({ error: "run already finished" });
    if (res === "engine") return reply.code(503).send({ error: "cancel recorded; engine unreachable, will retry" });
    return reply.code(202).send(await runs.get(req.params.id));
  });

  // SSE. First a `status` event with the run, then `progress` events (a `status` event when a queued run starts
  // running), then a final `status` event with the terminal run, and the stream closes. A client should stop reconnecting after a terminal status.
  app.get<{ Params: { id: string } }>("/runs/:id/events", async (req, reply) => {
    const run = await runs.get(req.params.id);
    if (!run) return reply.code(404).send(notFound);
    reply.hijack();
    const res = reply.raw;
    res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache", connection: "keep-alive" });
    let open = true;
    let sub: ReturnType<Runs["subscribe"]>;
    const heartbeat = setInterval(() => res.write(": ping\n\n"), HEARTBEAT_MS);
    const end = () => {
      if (!open) return;
      open = false;
      clearInterval(heartbeat);
      sub?.unsubscribe();
      res.end();
    };
    const send = (e: RunEvent) => {
      if (open) res.write(`event: ${e.type}\ndata: ${JSON.stringify(e.data)}\n\n`);
    };
    res.on("close", end);
    // Subscribe before re-reading the run, so a terminal status landing in between is not missed.
    sub = runs.subscribe(req.params.id, { send, end });
    const now = (await runs.get(req.params.id)) ?? run;
    send({ type: "status", data: now });
    const progress = sub?.progress();
    if (progress) send(progress);
    // No follower: terminal (or not followed yet); the client gets the current status and may reconnect.
    if (!sub || TERMINAL.has(now.status)) end();
  });
}
