import { buildApp } from "./app.ts";
import { createClients } from "./clients.ts";
import { loadConfig } from "./config.ts";
import { migrate } from "./db/migrate.ts";

const config = loadConfig(process.env);
await migrate(config.databaseUrl);

const clients = createClients(config);
const app = buildApp(clients);
app.addHook("onClose", async () => {
  await Promise.all([clients.pg.end(), clients.clickhouse.close()]);
});
await app.listen({ host: config.host, port: config.port });

for (const signal of ["SIGINT", "SIGTERM"] as const) process.once(signal, () => app.close());
