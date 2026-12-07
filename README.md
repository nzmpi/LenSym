# LenSym (WiP)

LenSym is a replayable, deterministic simulator of Aave v3-style and Morpho Blue lending protocols under stress: price moves, liquidity shortages, delayed oracles, bridge failures and liquidations. A Rust engine serves simulations over gRPC, a TypeScript API sits in front of it, and a React UI drives it. Results go to PostgreSQL and ClickHouse, Foundry parity tests check the model against the real contracts, and Python notebooks analyse the output. It is a single-user local tool run through Docker Compose.

## Layout

| Path | Contents |
|---|---|
| `engine/` | Rust workspace (simulation engine, gRPC server) |
| `proto/` | Protobuf definitions shared by engine and API |
| `contracts/` | Foundry project for parity tests |
| `api/` | TypeScript API |
| `web/` | React + Vite UI |
| `notebooks/` | Python notebooks (uv) |
| `infra/` | Docker Compose services |
| `scenarios/` | Stress scenario definitions |

Not every directory exists yet; they are added as the project is built.

## Prerequisites

The quick start needs only git and Docker with the Compose plugin (tested with Docker 29.9.1 and Compose v5.6.0) and free host ports 5432, 8123, 50051, 3000 and 8080.

To develop or run parts from source:

- Rust 1.100.1 via rustup (`engine/rust-toolchain.toml` selects it)
- Node 22.23.5
- Foundry 1.5.1 (`contracts/` needs its submodules: `git submodule update --init --recursive`)
- Python >=3.14 with uv 0.13.x

## Quick start

```sh
git clone https://github.com/nzmpi/LenSym
cd LenSym
docker compose up            # or: docker compose up --wait
```

This starts PostgreSQL 18 and ClickHouse 26.8, and builds (minutes the first time) and starts the gRPC engine on 127.0.0.1:50051, the API on 127.0.0.1:3000 (see API below), and the web UI. When the `web` container is up, open http://127.0.0.1:8080, pick a bundled scenario (`price-crash`, `delayed-oracle`, `bridge-outage` or `morpho-price-crash`), set a seed and a number of paths, and click **Start run**. The run page shows the result hash; **View results** opens the charts, with an **Event log** tab per path. **Run again with seed N** repeats the run and gives the same hash. `docker compose up postgres clickhouse` starts only the databases.

To stop: Ctrl+C (or `docker compose down` after `--wait`). `docker compose down -v` also deletes all local PostgreSQL and ClickHouse data (runs and saved scenario versions); add `--rmi local` to remove the built images. The engine image reports git SHA `unknown` unless you stamp it: `LENSYM_GIT_SHA=$(git rev-parse HEAD) docker compose build engine`. All ports are bound to 127.0.0.1 only. The database credentials (user, password and database all `lensym`) are dev defaults committed in `infra/docker-compose.yml`; this is a local-only tool, so do not expose these ports or reuse the credentials anywhere else.

The ClickHouse tables are created from `infra/clickhouse/initdb/*.sql`, which the image runs only when its data volume is empty. To apply a schema change to an existing setup, run `docker compose down -v` (this deletes all local PostgreSQL and ClickHouse data). Starting ClickHouse once with `CLICKHOUSE_ALWAYS_RUN_INITDB_SCRIPTS=1` reruns every file: it creates new tables and applies new idempotent files (e.g. `ALTER TABLE ... ADD COLUMN IF NOT EXISTS`), but it does not change tables that already exist through their `CREATE TABLE IF NOT EXISTS`.

### API

In compose the `api` service (image built from `api/Dockerfile`, runs as the non-root `node` user) waits for healthy databases, migrates, seeds the bundled scenarios and listens on 0.0.0.0:3000 inside the container, published on 127.0.0.1 only; its healthcheck is `/health`. To run it from source instead: `docker compose up postgres clickhouse engine`, then:

`npm start -w api` runs the API from source (no build step) on `LENSYM_API_HOST:LENSYM_API_PORT` (default 127.0.0.1:3000). It reads `api/.env` if present: `cp api/.env.example api/.env` has the compose dev values. It applies PostgreSQL migrations at boot and exits if they fail or a required variable is missing. The engine is at `LENSYM_ENGINE_URL` (default `http://127.0.0.1:50051`). `GET /health` reports `postgres`, `clickhouse` and `engine` as `ok` or `error`; it returns 503 only when PostgreSQL or ClickHouse is down.

Runs: `POST /runs` with `{scenarioId, scenarioVersion?, seed, numPaths}` (`seed` is a uint64 as a decimal string; `numPaths` 1 to 1,000,000; the latest version by default) starts a run on the engine and returns it (201), or marks it failed and returns 400 (rejected) or 503 (engine down). The engine executes runs one at a time, in start order: an accepted run is `queued` (no `startedAt`) until the engine starts it, then `running`. `GET /runs/:id` returns its status. `POST /runs/:id/cancel` requests a cancel (202); the engine's final message decides the status, so a run that was finishing may still complete. `GET /runs/:id/events` is a server-sent event stream: a `status` event, `progress` events (and a `status` event when a queued run starts running), then a final `status` event, and the stream closes. A run is `completed` only after the engine reports its rows written. When a run is `failed` or `cancelled`, the engine deletes its partial ClickHouse rows; if that delete fails, or a ClickHouse INSERT timed out (it can still commit after the delete), the run is `failed` and its message says the rows may remain (remove them by `run_id` as described under the result sink). A run the engine lost (it restarted; message "engine lost the run") keeps its rows; remove those by `run_id` too. `DELETE /runs/:id` deletes a finished run: its rows in the four ClickHouse tables, then the run itself (204); 404 for an unknown run, 409 for a `pending`, `queued` or `running` one (cancel it first); a 500 (e.g. a ClickHouse DELETE timed out after 300 s) leaves the run in place, so retry it. Rows can still arrive after the delete in two rare cases, a timed-out INSERT that commits after the engine's cleanup, or a run the API marked failed on a 503 that still executes because its cancel was lost; remove those by `run_id` as described under the result sink. Per-path results (`/runs/:id/paths/:path/timeseries`, `events`, `liquidations`) exist only for paths 0 to 999; other paths return 404, since they can be rebuilt from the run's seed. After a restart, the API re-attaches to unfinished runs. It assumes a single API instance.

### Web UI

In compose, the `web` service (`web/Dockerfile`: static build served by nginx, non-root, port 8080) proxies `/api/*` to the `api` service, with buffering off for the SSE stream. `npm run dev -w web` serves the UI on http://localhost:5173 and proxies `/api/*` to the API at `LENSYM_API_URL` (default `http://127.0.0.1:3000`). `npm run build -w web` writes `web/dist/`. Charts use Recharts.

### Result sink

The engine writes each run's rows to one sink, chosen by `LENSYM_SINK`:

- `file` (default): JSON Lines files under `LENSYM_RESULTS_DIR/<run_id>/` (default `./results`).
- `clickhouse`: the `lensym` ClickHouse database, through `LENSYM_CLICKHOUSE_URL`, `LENSYM_CLICKHOUSE_USER` and `LENSYM_CLICKHOUSE_PASSWORD` (all required; for the compose ClickHouse: `http://127.0.0.1:8123`, `lensym`, `lensym`). The compose engine uses this sink. A run_id that already has rows is refused; remove them with `DELETE FROM lensym.<table> WHERE run_id = '...'` on each table.

Both sinks write the same rows: a `path_summary` row for every path, and `events`, `path_timeseries` and `liquidations` rows only for paths 0 to 999 (`DETAIL_PATHS`); runs are deterministic, so any other path can be rebuilt from the scenario, seed and path index. Database integration tests are `#[ignore]`d; with `docker compose up postgres clickhouse` running and the variables above set, run `cargo test --workspace -- --ignored` in `engine/`, and, with `DATABASE_URL=postgres://lensym:lensym@127.0.0.1:5432/lensym` also set, `npm run test:integration -w api`.

## Notebooks

`notebooks/` is a uv project (Python 3.14). `notebooks/run_cli.ipynb` builds and runs the `lensym` CLI on a bundled scenario (50 paths), loads the file-sink output and plots it; it needs the Rust toolchain. Shared helpers are in `notebooks/lensym_nb.py` (new notebooks can import it). The last cell loads a completed run from ClickHouse when `CH_RUN_ID` and `LENSYM_CLICKHOUSE_URL`, `LENSYM_CLICKHOUSE_USER`, `LENSYM_CLICKHOUSE_PASSWORD` are set (dev values: `api/.env.example`).

```sh
cd notebooks
uv sync
uv run jupyter lab              # then open run_cli.ipynb
uv run jupyter nbconvert --execute --to notebook --output-dir /tmp run_cli.ipynb   # headless check
uv run pytest                   # loader and calibration tests
```

`notebooks/calibrate.ipynb` estimates one asset's GBM drift, volatility and jump parameters (annualised, as the engine uses them) from a price CSV you supply, writes them into a copy of a scenario (default `price-crash.json`, asset `WETH`) and checks it with a 20-path CLI run. No price data is bundled. The CSV needs a header with `timestamp` (ISO 8601) and `price` (> 0). Set `LENSYM_PRICES_CSV` to its path; optional `LENSYM_ASSET` and `LENSYM_SCENARIO_OUT` (default `lensym-out/scenarios/calibrated-<asset>.json`, never overwritten). The method and its assumptions are in the notebook's first cell; the code is `notebooks/calibrate.py`.

```sh
LENSYM_PRICES_CSV=/path/to/prices.csv uv run jupyter nbconvert --execute --to notebook --output-dir /tmp calibrate.ipynb
```

Commit notebooks with outputs cleared (`uv run jupyter nbconvert --clear-output --inplace <nb>`). Money values load as exact Python ints (wad, 1e18); divide only for plots. The notebook is not run in CI (it needs a Rust build and Python 3.14).

## Credits

The protocol models are based on Aave v3 and Morpho Blue. [aave-dao/aave-v3-origin](https://github.com/aave-dao/aave-v3-origin) **v3.7.0** is the parity reference for the Solidity parity tests and the source of the formulas ported to Rust. The Licensed Work (Aave v3.7) is (c) 2026 Aave DAO, represented by its governance smart contracts, and is licensed under the Business Source License 1.1 (Licensor: Aave DAO, represented by its governance smart contracts; see its [LICENSE](https://github.com/aave-dao/aave-v3-origin/blob/v3.7.0/LICENSE)). [morpho-org/morpho-blue](https://github.com/morpho-org/morpho-blue) at `main` commit `e9df9fba6288dec1323ad10d57e915f9089098ec` (pinned as the `contracts/morpho/lib/morpho-blue` submodule) is the parity reference for the Morpho Solidity parity tests and the source of the formulas ported to Rust. Per its README, `src/Morpho.sol` is GPL-2.0-or-later and its other files are MIT apart from two files LenSym does not use (the MIT files: Morpho Association). `engine/crates/lensym-math` and `engine/crates/lensym-aave` port Aave code and `contracts/` (Foundry harness and generated parity vectors) builds on it; all three stay under BUSL-1.1 (see [engine/crates/lensym-math/LICENSE](engine/crates/lensym-math/LICENSE), [engine/crates/lensym-aave/LICENSE](engine/crates/lensym-aave/LICENSE) and [contracts/LICENSE](contracts/LICENSE)); `contracts/morpho/` (Foundry harness and parity vectors for [morpho-org/morpho-blue](https://github.com/morpho-org/morpho-blue), built on its MIT libraries, Morpho Association) is GPL-2.0-or-later, as later Morpho Blue work there builds on its GPL-2.0-or-later `Morpho.sol` (see [contracts/morpho/LICENSE](contracts/morpho/LICENSE) and [contracts/morpho/vectors/README.md](contracts/morpho/vectors/README.md)); `engine/crates/lensym-morpho` (Rust port of Morpho Blue: its GPL-2.0-or-later `Morpho.sol`, Morpho Labs, and MIT maths files, Morpho Association, with that notice in each header) is GPL-2.0-or-later (see [engine/crates/lensym-morpho/LICENSE](engine/crates/lensym-morpho/LICENSE)); the built engine (`lensym-sim` and the crates above it) combines MIT, BUSL-1.1 and GPL-2.0-or-later code, and LenSym does not publish engine binaries; `proto/grpc/health/v1/health.proto` is the gRPC health protocol, vendored unchanged under Apache-2.0 (see its header); everything else is MIT (see [LICENSE](LICENSE)).
