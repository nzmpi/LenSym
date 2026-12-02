import { fileURLToPath } from "node:url";
import { runner } from "node-pg-migrate";

// Applies every pending migration. The API calls this at boot, before it serves requests.
export function migrate(databaseUrl: string) {
  return runner({
    databaseUrl,
    dir: fileURLToPath(new URL("../../migrations", import.meta.url)),
    direction: "up",
    migrationsTable: "pgmigrations",
    // Instances booting together queue on the advisory lock instead of failing.
    advisoryLockMode: "wait",
  });
}
