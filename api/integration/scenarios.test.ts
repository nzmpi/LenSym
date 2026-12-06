// Needs a PostgreSQL superuser at DATABASE_URL (e.g. the compose service); runs in a throwaway database.
import { randomUUID } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { afterAll, beforeAll, expect, test } from "vitest";
import pg from "pg";
import { buildApp } from "../src/app.ts";
import { migrate } from "../src/db/migrate.ts";
import { seedScenarios } from "../src/scenarios.ts";

const adminUrl = process.env.DATABASE_URL;
if (!adminUrl) throw new Error("DATABASE_URL is required");
const dbName = `lensym_test_${randomUUID().replaceAll("-", "")}`;
const url = new URL(adminUrl);
url.pathname = `/${dbName}`;

const admin = new pg.Client(adminUrl);
const pool = new pg.Pool({ connectionString: url.toString() });
const app = buildApp({ pg: pool } as never, { logger: false });
const dir = new URL("../../scenarios/", import.meta.url);
const bundled = JSON.parse(readFileSync(new URL("price-crash.json", dir), "utf8"));

beforeAll(async () => {
  await admin.connect();
  await admin.query(`CREATE DATABASE ${dbName}`);
  await migrate(url.toString());
});

afterAll(async () => {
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

const post = (name: string, payload: unknown) =>
  app.inject({ method: "POST", url: `/scenarios/${name}/versions`, payload: payload as object });

test("seeding adds every bundled file once; a restart changes nothing", async () => {
  expect(await seedScenarios(pool, dir)).toHaveLength(4);
  expect(await seedScenarios(pool, dir)).toEqual([]);
  const list = (await app.inject("/scenarios")).json();
  expect(list.map((s: { name: string }) => s.name)).toEqual(["bridge-outage", "delayed-oracle", "morpho-price-crash", "price-crash"]);
  expect(list.every((s: { latestVersion: number }) => s.latestVersion === 1)).toBe(true);
});

test("versioning: create, get latest, get by version", async () => {
  const changed = { ...bundled, horizonMs: "3600000" };
  const created = await post("price-crash", changed);
  expect(created.statusCode).toBe(201);
  expect(created.json()).toEqual({ name: "price-crash", version: 2 });

  const latest = (await app.inject("/scenarios/price-crash")).json();
  expect(latest).toMatchObject({ name: "price-crash", version: 2, spec: changed });
  const v1 = (await app.inject("/scenarios/price-crash/versions/1")).json();
  expect(v1).toMatchObject({ version: 1, spec: bundled });

  // The file equals v1, so seeding does not replace the edit as latest.
  expect(await seedScenarios(pool, dir)).toEqual([]);
  expect((await app.inject("/scenarios/price-crash")).json().version).toBe(2);
});

test("a file that differs from every version is seeded as max+1, once", async () => {
  const tmp = mkdtempSync(join(tmpdir(), "lensym-seed-"));
  try {
    writeFileSync(join(tmp, "price-crash.json"), JSON.stringify({ ...bundled, horizonMs: "7200000" }));
    const seedDir = pathToFileURL(tmp + "/");
    expect(await seedScenarios(pool, seedDir)).toEqual(["price-crash@3"]);
    expect(await seedScenarios(pool, seedDir)).toEqual([]);
    expect((await app.inject("/scenarios/price-crash")).json()).toMatchObject({ version: 3, spec: { horizonMs: "7200000" } });
  } finally {
    rmSync(tmp, { recursive: true });
  }
});

test("a new scenario starts at version 1", async () => {
  const res = await post("brand-new", { name: "brand-new", horizonMs: "1000" });
  expect(res.json()).toEqual({ name: "brand-new", version: 1 });
});

test("400, 404", async () => {
  expect((await post("price-crash", { ...bundled, bogus: 1 })).statusCode).toBe(400);
  expect((await post("price-crash", { ...bundled, name: "other" })).statusCode).toBe(400);
  expect((await post("Bad_Name", { name: "Bad_Name" })).statusCode).toBe(400);
  for (const u of ["/scenarios/nope", "/scenarios/price-crash/versions/99", "/scenarios/price-crash/versions/0", "/scenarios/price-crash/versions/x"]) {
    expect((await app.inject(u)).statusCode).toBe(404);
  }
});

test("a concurrent insert of the same version: the loser gets 409, versions stay contiguous", async () => {
  await post("race", { name: "race", horizonMs: "1" });
  // Another writer holds version 2, uncommitted; the API computes version 2 too and waits on the primary key.
  const other = await pool.connect();
  await other.query("BEGIN");
  await other.query("INSERT INTO scenario_versions (scenario_id, version, spec) VALUES ('race', 2, $1)", [{ name: "race", horizonMs: "2" }]);
  const loser = post("race", { name: "race", horizonMs: "3" });
  await new Promise((r) => setTimeout(r, 200));
  await other.query("COMMIT");
  other.release();
  expect((await loser).statusCode).toBe(409);
  expect((await app.inject("/scenarios/race")).json()).toMatchObject({ version: 2, spec: { horizonMs: "2" } });
  expect((await post("race", { name: "race", horizonMs: "3" })).json().version).toBe(3);
});

test("racing POSTs never skip or duplicate a version", async () => {
  const codes = (await Promise.all(Array.from({ length: 5 }, (_, i) => post("race", { name: "race", horizonMs: String(100 + i) })))).map((r) => r.statusCode);
  const won = codes.filter((c) => c === 201).length;
  expect(won).toBeGreaterThanOrEqual(1);
  expect(codes.filter((c) => c === 409)).toHaveLength(5 - won);
  expect((await app.inject("/scenarios/race")).json().version).toBe(3 + won);
});
