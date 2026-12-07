-- Up Migration

-- queued: StartRun accepted (engine metadata stored), waiting for the engine's single run slot;
-- running: the engine has started it (started_at set). Runs execute one at a time.
ALTER TABLE runs DROP CONSTRAINT runs_status_check;
ALTER TABLE runs ADD CONSTRAINT runs_status_check
  CHECK (status IN ('pending', 'queued', 'running', 'completed', 'failed', 'cancelled'));
-- Was: started_at and the engine metadata are all set or all null.
ALTER TABLE runs DROP CONSTRAINT runs_check;
ALTER TABLE runs ADD CONSTRAINT runs_engine_check CHECK (num_nulls(engine_version, git_sha, scenario_hash) IN (0, 3));
ALTER TABLE runs ADD CONSTRAINT runs_started_check CHECK (started_at IS NULL OR engine_version IS NOT NULL);
ALTER TABLE runs ADD CONSTRAINT runs_queued_check CHECK (status <> 'queued' OR (engine_version IS NOT NULL AND started_at IS NULL));

DROP INDEX runs_active_idx;
CREATE INDEX runs_active_idx ON runs (status) WHERE status IN ('pending', 'queued', 'running');

-- Down Migration

UPDATE runs SET status = 'running', started_at = now() WHERE status = 'queued';
UPDATE runs SET started_at = now() WHERE started_at IS NULL AND engine_version IS NOT NULL;
DROP INDEX runs_active_idx;
CREATE INDEX runs_active_idx ON runs (status) WHERE status IN ('pending', 'running');
ALTER TABLE runs DROP CONSTRAINT runs_queued_check;
ALTER TABLE runs DROP CONSTRAINT runs_started_check;
ALTER TABLE runs DROP CONSTRAINT runs_engine_check;
ALTER TABLE runs ADD CONSTRAINT runs_check CHECK (num_nulls(started_at, engine_version, git_sha, scenario_hash) IN (0, 4));
ALTER TABLE runs DROP CONSTRAINT runs_status_check;
ALTER TABLE runs ADD CONSTRAINT runs_status_check
  CHECK (status IN ('pending', 'running', 'completed', 'failed', 'cancelled'));
