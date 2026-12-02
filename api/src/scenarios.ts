import { readdir, readFile } from "node:fs/promises";
import { fromJson, toJson } from "@bufbuild/protobuf";
import { ScenarioSchema } from "@lensym/proto/scenario";
import type { FastifyInstance } from "fastify";
import type pg from "pg";

const NAME_RE = /^[a-z0-9-]{1,64}$/;
const UNIQUE_VIOLATION = "23505";

export class InvalidScenario extends Error {}

// Checks `json` against the proto schema (unknown fields rejected) and the name rule;
// returns the canonical ProtoJSON. `name` is the scenario the spec must belong to, if known.
export function canonicalScenario(json: unknown, name?: string) {
  let spec;
  try {
    spec = toJson(ScenarioSchema, fromJson(ScenarioSchema, json as never));
  } catch (err) {
    throw new InvalidScenario(err instanceof Error ? err.message : String(err));
  }
  const specName = (spec as { name?: string }).name ?? "";
  if (!NAME_RE.test(specName)) throw new InvalidScenario("name must match ^[a-z0-9-]{1,64}$");
  if (name !== undefined && specName !== name) throw new InvalidScenario("name must equal the scenario name in the path");
  return spec as Record<string, unknown>;
}

// Inserts `spec` as the next version in one transaction. With skipIfUnchanged, does nothing
// (returns null) when any existing version equals it. A concurrent insert of the same version
// fails on the primary key (23505).
export async function addVersion(pool: pg.Pool, spec: Record<string, unknown>, skipIfUnchanged = false) {
  const name = spec.name as string;
  const db = await pool.connect();
  try {
    await db.query("BEGIN");
    await db.query("INSERT INTO scenarios (id) VALUES ($1) ON CONFLICT DO NOTHING", [name]);
    const { rows } = await db.query<{ version: number | null; seen: boolean }>(
      `SELECT max(version) AS version, coalesce(bool_or(spec = $2::jsonb), false) AS seen
       FROM scenario_versions WHERE scenario_id = $1`,
      [name, JSON.stringify(spec)],
    );
    if (skipIfUnchanged && rows[0].seen) {
      await db.query("ROLLBACK");
      return null;
    }
    const version = (rows[0].version ?? 0) + 1;
    await db.query("INSERT INTO scenario_versions (scenario_id, version, spec) VALUES ($1, $2, $3)", [name, version, spec]);
    await db.query("COMMIT");
    return version;
  } catch (err) {
    await db.query("ROLLBACK").catch(() => {});
    throw err;
  } finally {
    db.release();
  }
}

// Adds each `*.json` in `dir` as a new version unless some version already equals it, so restarts change nothing
// and never replace a user's edit as latest.
// Throws on an invalid file. Returns the "name@version" it added.
export async function seedScenarios(pool: pg.Pool, dir: URL) {
  const added: string[] = [];
  for (const file of (await readdir(dir)).filter((f) => f.endsWith(".json")).sort()) {
    let spec;
    try {
      spec = canonicalScenario(JSON.parse(await readFile(new URL(file, dir), "utf8")));
    } catch (err) {
      throw new Error(`bundled scenario ${file}: ${err instanceof Error ? err.message : err}`);
    }
    try {
      const version = await addVersion(pool, spec, true);
      if (version) added.push(`${spec.name}@${version}`);
    } catch (err) {
      // Another instance seeding at the same time won the version; its copy is the same file.
      if ((err as { code?: string }).code !== UNIQUE_VIOLATION) throw err;
    }
  }
  return added;
}

const row = (r: { scenario_id: string; version: number; spec: unknown; created_at: Date }) => ({
  name: r.scenario_id,
  version: r.version,
  spec: r.spec,
  createdAt: r.created_at,
});

export function scenarioRoutes(app: FastifyInstance, pool: pg.Pool) {
  app.get("/scenarios", async () => {
    const { rows } = await pool.query(
      `SELECT scenario_id AS name, max(version) AS "latestVersion", min(created_at) AS "createdAt"
       FROM scenario_versions GROUP BY scenario_id ORDER BY scenario_id`,
    );
    return rows;
  });

  const find = async (name: string, version?: string) => {
    if (version !== undefined && !/^[1-9]\d{0,8}$/.test(version)) return undefined;
    const { rows } = await pool.query(
      `SELECT * FROM scenario_versions WHERE scenario_id = $1 AND ($2::int IS NULL OR version = $2)
       ORDER BY version DESC LIMIT 1`,
      [name, version ?? null],
    );
    return rows[0] && row(rows[0]);
  };

  app.get<{ Params: { name: string } }>("/scenarios/:name", async (req, reply) => {
    return (await find(req.params.name)) ?? reply.code(404).send({ error: "scenario not found" });
  });

  app.get<{ Params: { name: string; version: string } }>("/scenarios/:name/versions/:version", async (req, reply) => {
    return (await find(req.params.name, req.params.version)) ?? reply.code(404).send({ error: "version not found" });
  });

  // Body: the scenario as ProtoJSON. 201 with the new version; 400 if invalid; 409 on a concurrent insert (retry).
  app.post<{ Params: { name: string }; Body: unknown }>("/scenarios/:name/versions", async (req, reply) => {
    let spec;
    try {
      spec = canonicalScenario(req.body, req.params.name);
    } catch (err) {
      if (err instanceof InvalidScenario) return reply.code(400).send({ error: err.message });
      throw err;
    }
    try {
      const version = await addVersion(pool, spec);
      return reply.code(201).send({ name: req.params.name, version });
    } catch (err) {
      if ((err as { code?: string }).code === UNIQUE_VIOLATION) {
        return reply.code(409).send({ error: "another version was added at the same time; retry" });
      }
      throw err;
    }
  });
}
