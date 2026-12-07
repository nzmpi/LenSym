import { fromBinary, toJson } from "@bufbuild/protobuf";
import { EventSchema } from "@lensym/proto/event";
import type { FastifyInstance, FastifyReply } from "fastify";
import type { Clients } from "./clients.ts";
import { TERMINAL, type Runs } from "./runs.ts";

export const MAX_EVENTS = 1000;
// The engine stores events, timeseries and liquidations only for paths below this (lensym_runner::DETAIL_PATHS).
export const DETAIL_PATHS = 1000;
const U32_MAX = 4294967295;

// A decimal u32 from a path or query string; undefined if it is anything else.
export function parseU32(s: unknown) {
  return typeof s === "string" && /^\d{1,10}$/.test(s) && Number(s) <= U32_MAX ? Number(s) : undefined;
}

// Event oneof case name (as in the decoded JSON) -> field number. prost writes an Event as one tag byte
// ((field << 3) | 2), so the first byte of the stored event tells its kind without decoding.
const KIND_FIELDS = new Map(EventSchema.oneofs[0].fields.map((f) => [f.localName, f.number]));

// "priceStep,takeSnapshot" -> field numbers; undefined if empty or any name is unknown.
export function parseKinds(s: unknown) {
  if (typeof s !== "string") return undefined;
  const nums = s.split(",").map((k) => KIND_FIELDS.get(k));
  return nums.every((n) => n !== undefined) ? (nums as number[]) : undefined;
}

// The engine sink's tables; the same DELETEs as its partial-row cleanup (ClickHouseSink::discard).
const RESULT_TABLES = ["events", "path_timeseries", "liquidations", "path_summary"];

// Results of completed runs (metrics from Postgres, the rest from ClickHouse), and deleting a finished run.
export function resultRoutes(app: FastifyInstance, runs: Runs, ch: Clients["clickhouse"]) {
  // 404 unknown run (or path outside the run, or without stored detail), 409 run not completed, 400 bad input; undefined when the reply was sent.
  const gate = async (reply: FastifyReply, id: string, rawPath?: string) => {
    const run = await runs.get(id);
    if (!run) return void reply.code(404).send({ error: "run not found" });
    if (run.status !== "completed") return void reply.code(409).send({ error: `run is ${run.status}, results are served only when completed` });
    if (rawPath === undefined) return { run };
    const path = parseU32(rawPath);
    if (path === undefined) return void reply.code(400).send({ error: "path must be an integer from 0 to 4294967295" });
    if (path >= (run.numPaths as number)) return void reply.code(404).send({ error: "path not found" });
    if (path >= DETAIL_PATHS) {
      return void reply.code(404).send({ error: `detail stored only for paths 0..${DETAIL_PATHS - 1}; rebuild this path from the run's seed` });
    }
    return { run, path };
  };

  // The engine's metric quantiles, as stored on the run.
  app.get<{ Params: { id: string } }>("/runs/:id/metrics", async (req, reply) => {
    const g = await gate(reply, req.params.id);
    return g && g.run.metrics;
  });

  // One snapshot per row, ordered by time. UInt256 values are strings.
  // shortcut: not paginated (one row per snapshot); paginate by time_ms when snapshot counts grow.
  app.get<{ Params: { id: string; path: string } }>("/runs/:id/paths/:path/timeseries", async (req, reply) => {
    const g = await gate(reply, req.params.id, req.params.path);
    if (!g) return;
    const rs = await ch.query({
      query: "SELECT * EXCEPT (run_id, path) FROM path_timeseries WHERE run_id = {run:String} AND path = {path:UInt32} ORDER BY time_ms",
      query_params: { run: req.params.id, path: g.path },
      format: "JSONEachRow",
    });
    return rs.json();
  });

  // One row per liquidation, ordered by time. UInt256 values are strings.
  // shortcut: not paginated (bounded by liquidators x borrowers); paginate by time_ms if a path can hold many thousands.
  app.get<{ Params: { id: string; path: string } }>("/runs/:id/paths/:path/liquidations", async (req, reply) => {
    const g = await gate(reply, req.params.id, req.params.path);
    if (!g) return;
    const rs = await ch.query({
      query: `SELECT * EXCEPT (run_id, path) FROM liquidations WHERE run_id = {run:String} AND path = {path:UInt32}
              ORDER BY time_ms, liquidator, borrower`,
      query_params: { run: req.params.id, path: g.path },
      format: "JSONEachRow",
    });
    return rs.json();
  });

  // Event log, decoded to JSON, keyset-paginated: ?afterSeq=<last seq seen>&limit=<1..MAX_EVENTS>.
  // ?kinds=a,b keeps only those event kinds (an include list; default all). It filters in ClickHouse, so a page
  // still holds up to `limit` matching events. nextAfterSeq is set when more may follow.
  app.get<{ Params: { id: string; path: string }; Querystring: { afterSeq?: string; limit?: string; kinds?: string } }>(
    "/runs/:id/paths/:path/events",
    async (req, reply) => {
      const after = req.query.afterSeq === undefined ? -1 : parseU32(req.query.afterSeq);
      const limit = req.query.limit === undefined ? 100 : parseU32(req.query.limit);
      if (after === undefined || limit === undefined || limit < 1 || limit > MAX_EVENTS) {
        return reply.code(400).send({ error: `afterSeq must be a u32 and limit an integer from 1 to ${MAX_EVENTS}` });
      }
      const kinds = req.query.kinds === undefined ? undefined : parseKinds(req.query.kinds);
      if (req.query.kinds !== undefined && !kinds) {
        return reply.code(400).send({ error: `kinds must be a comma-separated list of: ${[...KIND_FIELDS.keys()].join(", ")}` });
      }
      const g = await gate(reply, req.params.id, req.params.path);
      if (!g) return;
      // hex(): the column holds raw bytes, which JSON output would mangle. Not aliased `event`: that would shadow the column in WHERE.
      const rs = await ch.query({
        query: `SELECT seq, time_ms, hex(event) AS event_hex FROM events
                WHERE run_id = {run:String} AND path = {path:UInt32} AND seq > {after:Int64}
                  AND ({filter:UInt8} = 0 OR intDiv(reinterpretAsUInt8(event), 8) IN {kinds:Array(UInt8)}) ORDER BY seq LIMIT {limit:UInt32}`,
        query_params: { run: req.params.id, path: g.path, after, limit, filter: kinds ? 1 : 0, kinds: kinds ?? [] },
        format: "JSONEachRow",
      });
      const rows = await rs.json<{ seq: number; time_ms: string; event_hex: string }>();
      const events = rows.map((r) => ({
        seq: r.seq,
        time_ms: r.time_ms,
        event: toJson(EventSchema, fromBinary(EventSchema, Buffer.from(r.event_hex, "hex")), { alwaysEmitImplicit: true }),
      }));
      return { events, nextAfterSeq: events.length === limit ? events[events.length - 1].seq : null };
    },
  );

  // Deletes a finished run: its ClickHouse rows, then its Postgres row. 204; 404 unknown run; 409 run not finished.
  app.delete<{ Params: { id: string } }>("/runs/:id", async (req, reply) => {
    const run = await runs.get(req.params.id);
    if (!run) return reply.code(404).send({ error: "run not found" });
    if (!TERMINAL.has(run.status)) return reply.code(409).send({ error: `run is ${run.status}; cancel it first` });
    // ClickHouse first: if a DELETE fails, the run row stays and the request can be retried.
    for (const t of RESULT_TABLES) {
      // The engine's limit for the same DELETE (clickhouse_sink END_TIMEOUT).
      await ch.command({ query: `DELETE FROM ${t} WHERE run_id = {run:String}`, query_params: { run: run.id }, abort_signal: AbortSignal.timeout(300_000) });
    }
    await runs.remove(run.id);
    return reply.code(204).send();
  });
}
