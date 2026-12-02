-- Up Migration

-- A scenario is keyed by its name; its content lives in immutable, numbered versions.
CREATE TABLE scenarios (
  id text PRIMARY KEY CHECK (id ~ '^[a-z0-9-]{1,64}$'),
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE scenario_versions (
  scenario_id text NOT NULL REFERENCES scenarios (id),
  version integer NOT NULL CHECK (version >= 1),
  -- Canonical ProtoJSON of lensym.v1.Scenario.
  spec jsonb NOT NULL CHECK (jsonb_typeof(spec) = 'object' AND (spec ->> 'name') IS NOT DISTINCT FROM scenario_id),
  created_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (scenario_id, version)
);

CREATE TABLE runs (
  -- Same rule as the engine's StartRunRequest.run_id.
  id text PRIMARY KEY CHECK (id ~ '^[A-Za-z0-9_-]{1,128}$'),
  scenario_id text NOT NULL,
  scenario_version integer NOT NULL,
  -- uint64 master_seed: bigint cannot hold it all.
  seed numeric(20, 0) NOT NULL CHECK (seed BETWEEN 0 AND 18446744073709551615),
  num_paths integer NOT NULL CHECK (num_paths > 0),
  -- pending: row inserted, StartRun not yet accepted; running: StartRun accepted;
  -- completed / failed / cancelled: the engine's terminal stream message.
  status text NOT NULL DEFAULT 'pending'
    CHECK (status IN ('pending', 'running', 'completed', 'failed', 'cancelled')),
  -- From StartRunResponse.
  engine_version text,
  git_sha text,
  scenario_hash text CHECK (scenario_hash ~ '^[0-9a-f]{64}$'),
  -- From RunSummary.
  result_hash text CHECK (result_hash ~ '^[0-9a-f]{64}$'),
  rows_written bigint CHECK (rows_written >= 0),
  metrics jsonb CHECK (jsonb_typeof(metrics) = 'array'),
  -- From RunFailure.
  error text,
  created_at timestamptz NOT NULL DEFAULT now(),
  started_at timestamptz,
  cancel_requested_at timestamptz,
  finished_at timestamptz,
  FOREIGN KEY (scenario_id, scenario_version) REFERENCES scenario_versions (scenario_id, version),
  -- Engine metadata arrives together with StartRun's acceptance.
  CHECK (num_nulls(started_at, engine_version, git_sha, scenario_hash) IN (0, 4)),
  CHECK (status NOT IN ('running', 'completed') OR started_at IS NOT NULL),
  CHECK ((status IN ('completed', 'failed', 'cancelled')) = (finished_at IS NOT NULL)),
  CHECK (num_nulls(result_hash, rows_written, metrics) = CASE WHEN status = 'completed' THEN 0 ELSE 3 END),
  CHECK ((status = 'failed') = (error IS NOT NULL))
);

-- Non-terminal runs, to re-attach after an API restart.
CREATE INDEX runs_active_idx ON runs (status) WHERE status IN ('pending', 'running');
CREATE INDEX runs_scenario_idx ON runs (scenario_id, scenario_version);

-- Down Migration

DROP TABLE runs;
DROP TABLE scenario_versions;
DROP TABLE scenarios;
