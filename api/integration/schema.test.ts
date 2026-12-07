// Needs a PostgreSQL superuser at DATABASE_URL (e.g. the compose service); runs in a throwaway database.
import { randomUUID } from "node:crypto";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, expect, test } from "vitest";
import pg from "pg";
import { runner } from "node-pg-migrate";
import { migrate } from "../src/db/migrate.ts";

const adminUrl = process.env.DATABASE_URL;
if (!adminUrl) throw new Error("DATABASE_URL is required");
const dbName = `lensym_test_${randomUUID().replaceAll("-", "")}`;
const url = new URL(adminUrl);
url.pathname = `/${dbName}`;
const dbUrl = url.toString();

const admin = new pg.Client(adminUrl);
let db: pg.Client;

beforeAll(async () => {
  await admin.connect();
  await admin.query(`CREATE DATABASE ${dbName}`);
});

afterAll(async () => {
  await db?.end();
  await admin.query(`DROP DATABASE IF EXISTS ${dbName} WITH (FORCE)`);
  await admin.end();
});

const hash = "a".repeat(64);
const spec = { name: "price-crash", horizonMs: "1000" };

test("concurrent boots both apply migrations, a later boot is a no-op", async () => {
  await Promise.all([migrate(dbUrl), migrate(dbUrl)]);
  expect(await migrate(dbUrl)).toEqual([]);
  db = new pg.Client(dbUrl);
  await db.connect();
  await db.query("INSERT INTO scenarios (id) VALUES ('price-crash')");
  await db.query("INSERT INTO scenario_versions (scenario_id, version, spec) VALUES ('price-crash', 1, $1)", [spec]);
});

test("scenario versions", async () => {
  const insert = (version: number, s: object) =>
    db.query("INSERT INTO scenario_versions (scenario_id, version, spec) VALUES ('price-crash', $1, $2)", [version, s]);
  await expect(insert(1, spec)).rejects.toMatchObject({ code: "23505" }); // duplicate version
  await expect(insert(0, spec)).rejects.toMatchObject({ code: "23514" });
  await expect(insert(2, { ...spec, name: "other" })).rejects.toMatchObject({ code: "23514" });
  await expect(insert(2, {})).rejects.toMatchObject({ code: "23514" });
  await expect(insert(2, { ...spec, name: null })).rejects.toMatchObject({ code: "23514" });
  await expect(db.query("INSERT INTO scenarios (id) VALUES ('Bad Name')")).rejects.toMatchObject({ code: "23514" });
});

test("run lifecycle and constraints", async () => {
  const insert = (id: string, seed = "1", version = 1) =>
    db.query(
      "INSERT INTO runs (id, scenario_id, scenario_version, seed, num_paths) VALUES ($1, 'price-crash', $2, $3, 10)",
      [id, version, seed],
    );
  const id = randomUUID();
  await insert(id, "18446744073709551615");
  expect((await db.query("SELECT seed::text FROM runs WHERE id = $1", [id])).rows[0].seed).toBe("18446744073709551615");
  await expect(insert(randomUUID(), "18446744073709551616")).rejects.toMatchObject({ code: "23514" });
  await expect(insert(randomUUID(), "-1")).rejects.toMatchObject({ code: "23514" });
  await expect(insert("bad id")).rejects.toMatchObject({ code: "23514" });
  await expect(insert(randomUUID(), "1", 2)).rejects.toMatchObject({ code: "23503" }); // unknown scenario version

  const set = (sql: string, ...args: unknown[]) => db.query(`UPDATE runs SET ${sql} WHERE id = $1`, [id, ...args]);
  await expect(set("status = 'queued'")).rejects.toMatchObject({ code: "23514" }); // no engine metadata
  await expect(set("status = 'queued', started_at = now(), engine_version = '0.1.0', git_sha = 'abc', scenario_hash = $2", hash)).rejects.toMatchObject({
    code: "23514", // queued has not started
  });
  await set("status = 'queued', engine_version = '0.1.0', git_sha = 'abc', scenario_hash = $2", hash);
  await expect(set("status = 'running'")).rejects.toMatchObject({ code: "23514" }); // no started_at
  await set("status = 'running', started_at = now()");
  await expect(set("status = 'completed', finished_at = now()")).rejects.toMatchObject({ code: "23514" }); // no summary
  await expect(set("status = 'failed', finished_at = now()")).rejects.toMatchObject({ code: "23514" }); // no error
  await set(
    "status = 'completed', finished_at = now(), result_hash = $2, rows_written = 5, metrics = '[]'",
    hash,
  );

  // A run the engine rejected never started.
  const rejected = randomUUID();
  await insert(rejected);
  await db.query("UPDATE runs SET status = 'failed', finished_at = now(), error = 'bad scenario' WHERE id = $1", [
    rejected,
  ]);
});

test("down migration drops the tables", async () => {
  await runner({ databaseUrl: dbUrl, dir: fileURLToPath(new URL("../migrations", import.meta.url)), direction: "down", count: Infinity, migrationsTable: "pgmigrations" });
  const { rows } = await db.query("SELECT to_regclass('runs') AS t");
  expect(rows[0].t).toBeNull();
});
