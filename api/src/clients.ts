import { createClient as createClickHouse } from "@clickhouse/client";
import { createClient } from "@connectrpc/connect";
import { createGrpcTransport } from "@connectrpc/connect-node";
import { EngineService } from "@lensym/proto/engine";
import { Health } from "@lensym/proto/grpc/health/v1/health";
import pg from "pg";
import type { Config } from "./config.ts";

export type Clients = ReturnType<typeof createClients>;

// Lazy clients: none of them connects until first used, so a dependency that is down at boot is not fatal.
export function createClients(config: Config) {
  const transport = createGrpcTransport({ baseUrl: config.engineUrl });
  const pool = new pg.Pool({ connectionString: config.databaseUrl, connectionTimeoutMillis: 5000 });
  // Without a listener, Postgres dropping an idle connection (restart) is an unhandled 'error' event that kills the process.
  pool.on("error", (err) => console.warn("postgres idle client error:", err.message));
  // That covers idle clients only. On one checked out with pool.connect() the loss also rejects its queries, so the holder sees it there.
  pool.on("connect", (client) => client.on("error", () => {}));
  return {
    pg: pool,
    clickhouse: createClickHouse({
      ...config.clickhouse,
      database: "lensym",
      // The 30 s default would cut off DELETE /runs/:id, which allows each statement 300 s.
      request_timeout: 300_000,
      // UInt64/UInt256 come back as strings, never as lossy JS numbers.
      clickhouse_settings: { output_format_json_quote_64bit_integers: 1 },
    }),
    engine: createClient(EngineService, transport),
    engineHealth: createClient(Health, transport),
  };
}
