import Fastify from "fastify";
import { HealthCheckResponse_ServingStatus } from "@lensym/proto/grpc/health/v1/health";
import type { Clients } from "./clients.ts";
import { resultRoutes } from "./results.ts";
import { Runs, runRoutes } from "./runs.ts";
import { scenarioRoutes } from "./scenarios.ts";

declare module "fastify" {
  interface FastifyInstance {
    runs: Runs;
  }
}

const CHECK_TIMEOUT_MS = 3000;
// Host allowlist against DNS rebinding; "api" is the compose service name nginx proxies to.
const ALLOWED_HOSTS = /^(localhost|127\.0\.0\.1|\[::1\]|api)(:\d+)?$/;

export function buildApp(clients: Pick<Clients, "pg" | "clickhouse" | "engine" | "engineHealth">, opts = { logger: true }) {
  const app = Fastify(opts);
  app.addHook("onRequest", async (req, reply) => {
    if (!ALLOWED_HOSTS.test(req.headers.host ?? "")) return reply.code(421).send({ error: "misdirected request" });
  });

  // A dependency check: "ok", or "error" (logged) if it throws or takes longer than CHECK_TIMEOUT_MS.
  const check = async (name: string, fn: () => Promise<unknown>) => {
    let timer: NodeJS.Timeout | undefined;
    const timeout = new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error("timed out")), CHECK_TIMEOUT_MS);
    });
    try {
      await Promise.race([fn(), timeout]);
      return "ok";
    } catch (err) {
      app.log.warn({ err }, `health: ${name} check failed`);
      return "error";
    } finally {
      clearTimeout(timer);
    }
  };

  // Postgres and ClickHouse are required (503 if down); the engine is reported but not fatal.
  app.get("/health", async (_req, reply) => {
    const [postgres, clickhouse, engine] = await Promise.all([
      check("postgres", () => clients.pg.query("SELECT 1")),
      check("clickhouse", async () => {
        // A SELECT, unlike /ping, also checks the credentials. Aborted: a hung ClickHouse would otherwise hold each
        // check's connection for the client's 300 s request_timeout and use up its pool of 10.
        const res = await clients.clickhouse.ping({ select: true, abort_signal: AbortSignal.timeout(CHECK_TIMEOUT_MS) });
        if (!res.success) throw res.error;
      }),
      check("engine", async () => {
        const res = await clients.engineHealth.check({}, { timeoutMs: CHECK_TIMEOUT_MS });
        if (res.status !== HealthCheckResponse_ServingStatus.SERVING) throw new Error(`status ${res.status}`);
      }),
    ]);
    reply.code(postgres === "ok" && clickhouse === "ok" ? 200 : 503);
    return { postgres, clickhouse, engine };
  });

  scenarioRoutes(app, clients.pg);

  const runs = new Runs(clients.pg, clients.engine, app.log);
  app.decorate("runs", runs);
  // Before the server closes: open SSE streams would otherwise keep it waiting.
  app.addHook("preClose", async () => runs.close());
  runRoutes(app, runs);
  resultRoutes(app, runs, clients.clickhouse);

  return app;
}
