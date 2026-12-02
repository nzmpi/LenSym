// Needs a PostgreSQL superuser at DATABASE_URL (e.g. the compose service); runs in a throwaway database.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { fileURLToPath } from "node:url";
import { after, before, test } from "node:test";
import pg from "pg";
import { runner } from "node-pg-migrate";
import { migrate } from "../src/db/migrate.js";

const adminUrl = process.env.DATABASE_URL;
assert.ok(adminUrl, "DATABASE_URL is required");
const dbName = `lensym_test_${randomUUID().replaceAll("-", "")}`;
const url = new URL(adminUrl);
url.pathname = `/${dbName}`;
const dbUrl = url.toString();

const admin = new pg.Client(adminUrl);
let db;

before(async () => {
  await admin.connect();
  await admin.query(`CREATE DATABASE ${dbName}`);
});

after(async () => {
  await db?.end();
  await admin.query(`DROP DATABASE IF EXISTS ${dbName} WITH (FORCE)`);
  await admin.end();
});

const hash = "a".repeat(64);
const spec = { name: "price-crash", horizonMs: "1000" };

test("concurrent boots both apply migrations, a later boot is a no-op", async () => {
  await Promise.all([migrate(dbUrl), migrate(dbUrl)]);
  assert.deepEqual(await migrate(dbUrl), []);
  db = new pg.Client(dbUrl);
  await db.connect();
  await db.query("INSERT INTO scenarios (id) VALUES ('price-crash')");
  await db.query("INSERT INTO scenario_versions (scenario_id, version, spec) VALUES ('price-crash', 1, $1)", [spec]);
});

test("scenario versions", async () => {
  const insert = (version, s) =>
    db.query("INSERT INTO scenario_versions (scenario_id, version, spec) VALUES ('price-crash', $1, $2)", [version, s]);
  await assert.rejects(insert(1, spec), { code: "23505" }); // duplicate version
  await assert.rejects(insert(0, spec), { code: "23514" });
  await assert.rejects(insert(2, { ...spec, name: "other" }), { code: "23514" });
  await assert.rejects(db.query("INSERT INTO scenarios (id) VALUES ('Bad Name')"), { code: "23514" });
});

test("run lifecycle and constraints", async () => {
  const insert = (id, seed = "1", version = 1) =>
    db.query(
      "INSERT INTO runs (id, scenario_id, scenario_version, seed, num_paths) VALUES ($1, 'price-crash', $2, $3, 10)",
      [id, version, seed],
    );
  const id = randomUUID();
  await insert(id, "18446744073709551615");
  assert.equal((await db.query("SELECT seed::text FROM runs WHERE id = $1", [id])).rows[0].seed, "18446744073709551615");
  await assert.rejects(insert(randomUUID(), "18446744073709551616"), { code: "23514" });
  await assert.rejects(insert(randomUUID(), "-1"), { code: "23514" });
  await assert.rejects(insert("bad id"), { code: "23514" });
  await assert.rejects(insert(randomUUID(), "1", 2), { code: "23503" }); // unknown scenario version

  const set = (sql, ...args) => db.query(`UPDATE runs SET ${sql} WHERE id = $1`, [id, ...args]);
  await assert.rejects(set("status = 'running'"), { code: "23514" }); // no engine metadata
  await set(
    "status = 'running', started_at = now(), engine_version = '0.1.0', git_sha = 'abc', scenario_hash = $2",
    hash,
  );
  await assert.rejects(set("status = 'completed', finished_at = now()"), { code: "23514" }); // no summary
  await assert.rejects(set("status = 'failed', finished_at = now()"), { code: "23514" }); // no error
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
  await runner({ databaseUrl: dbUrl, dir: fileURLToPath(new URL("../migrations", import.meta.url)), direction: "down", migrationsTable: "pgmigrations" });
  const { rows } = await db.query("SELECT to_regclass('runs') AS t");
  assert.equal(rows[0].t, null);
});
