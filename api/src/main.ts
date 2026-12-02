import { buildApp } from "./app.ts";
import { createClients } from "./clients.ts";
import { loadConfig } from "./config.ts";
import { migrate } from "./db/migrate.ts";
import { seedScenarios } from "./scenarios.ts";

const config = loadConfig(process.env);
await migrate(config.databaseUrl);

const clients = createClients(config);
// shortcut: reads scenarios/ from the repo checkout; make the dir configurable when the API is packaged.
const seeded = await seedScenarios(clients.pg, new URL("../../scenarios/", import.meta.url));
const app = buildApp(clients);
app.log.info({ seeded }, "bundled scenarios seeded");
app.log.info({ runs: await app.runs.resume() }, "following unfinished runs");
app.addHook("onClose", async () => {
  await Promise.all([clients.pg.end(), clients.clickhouse.close()]);
});
await app.listen({ host: config.host, port: config.port });

for (const signal of ["SIGINT", "SIGTERM"] as const) process.once(signal, () => app.close());
