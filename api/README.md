# API and result sink

Back to the [main README](../README.md).

## API

### Compose

- The `api` service (image built from `api/Dockerfile`, runs as the non-root `node` user) waits for healthy databases, migrates, seeds the bundled scenarios and listens on 0.0.0.0:3000 inside the container, published on 127.0.0.1 only.
- Its healthcheck is `/health`.

### From source

- Run `docker compose up postgres clickhouse engine`, then `npm start -w api`: it runs the API from source (no build step) on `LENSYM_API_HOST:LENSYM_API_PORT` (default 127.0.0.1:3000).
- It reads `api/.env` if present: `cp api/.env.example api/.env` has the compose dev values.
- It applies PostgreSQL migrations at boot and exits if they fail or a required variable is missing.
- The engine is at `LENSYM_ENGINE_URL` (default `http://127.0.0.1:50051`).
- `GET /health` reports `postgres`, `clickhouse` and `engine` as `ok` or `error`; it returns 503 only when PostgreSQL or ClickHouse is down.

### Runs

- `POST /runs` with `{scenarioId, scenarioVersion?, seed, numPaths}` starts a run on the engine and returns it (201), or marks it failed and returns 400 (rejected) or 503 (engine down).
  - `seed` is a uint64 as a decimal string; `numPaths` is 1 to 1,000,000; the latest scenario version is the default.
- The engine executes runs one at a time, in start order: an accepted run is `queued` (no `startedAt`) until the engine starts it, then `running`.
- `GET /runs/:id` returns its status.
- `POST /runs/:id/cancel` requests a cancel (202); the engine's final message decides the status, so a run that was finishing may still complete.
- `GET /runs/:id/events` is a server-sent event stream: a `status` event, `progress` events (and a `status` event when a queued run starts running), then a final `status` event, and the stream closes.
- A run is `completed` only after the engine reports its rows written.
- Per-path results (`/runs/:id/paths/:path/timeseries`, `events`, `liquidations`) exist only for paths 0 to 999; other paths return 404, since they can be rebuilt from the run's seed.
- After a restart, the API re-attaches to unfinished runs. It assumes a single API instance.

### Failed and cancelled runs

- When a run is `failed` or `cancelled`, the engine deletes its partial ClickHouse rows.
- If that delete fails, or a ClickHouse INSERT timed out (it can still commit after the delete), the run is `failed` and its message says the rows may remain; remove them with `DELETE /runs/:id`, which also deletes the run.
- A run the engine lost (it restarted; message "engine lost the run") keeps its rows; remove those the same way.

### Deleting runs

- `DELETE /runs/:id` deletes a finished run: its rows in the four ClickHouse tables, then the run itself (204).
- It returns 404 for an unknown run and 409 for a `pending`, `queued` or `running` one (cancel it first).
- A 500 (e.g. a ClickHouse DELETE timed out after 300 s) leaves the run in place, so retry it.
- Rows can still arrive after the delete in two rare cases: a timed-out INSERT that commits after the engine's cleanup, or a run the API marked failed on a 503 that still executes because its cancel was lost. The run is gone by then, so remove those by `run_id` with SQL, as described under [Result sink](#result-sink).

## Result sink

The engine writes each run's rows to one sink, chosen by `LENSYM_SINK`:

- `file` (default): JSON Lines files under `LENSYM_RESULTS_DIR/<run_id>/` (default `./results`).
- `clickhouse`: the `lensym` ClickHouse database, through `LENSYM_CLICKHOUSE_URL`, `LENSYM_CLICKHOUSE_USER` and `LENSYM_CLICKHOUSE_PASSWORD` (all required; for the compose ClickHouse: `http://127.0.0.1:8123`, `lensym`, `lensym`). The compose engine uses this sink. A run_id that already has rows is refused; remove them with `DELETE FROM lensym.<table> WHERE run_id = '...'` on each table.

Both sinks write the same rows:

- a `path_summary` row for every path;
- `events`, `path_timeseries` and `liquidations` rows only for paths 0 to 999 (`DETAIL_PATHS`).

Runs are deterministic, so any other path can be rebuilt from the scenario, seed and path index.

### Integration tests

- Database integration tests are `#[ignore]`d.
- With `docker compose up postgres clickhouse` running and the variables above set, run `cargo test --workspace -- --ignored` in `engine/`.
- With `DATABASE_URL=postgres://lensym:lensym@127.0.0.1:5432/lensym` also set, run `npm run test:integration -w api`.
