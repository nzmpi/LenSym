# LenSym

LenSym is a replayable, deterministic simulator of Aave v3-style and Morpho Blue lending protocols under stress.
A Rust engine serves simulations over gRPC, a TypeScript API sits in front of it, and a React UI drives it.
It is a single-user local tool run through Docker Compose.

[![CI](https://github.com/nzmpi/LenSym/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/nzmpi/LenSym/actions/workflows/ci.yml?query=branch%3Amain)

![LenSym results page with charts for a simulated run](docs/images/results.png)

## What it does

- Models Aave v3-style and Morpho Blue lending markets.
- Applies stresses: price moves, liquidity shortages, delayed oracles, bridge failures and liquidations.
- Is deterministic: the same seed gives the same result hash.
- Checks the model against the real Solidity contracts with Foundry parity tests.
- Stores results in PostgreSQL and ClickHouse; Python notebooks analyse the output.

## Architecture

```mermaid
flowchart LR
    UI["Web UI<br/>(React)"] -->|"HTTP /api, SSE"| API["API<br/>(TypeScript)"]
    API -->|gRPC| Engine["Engine<br/>(Rust)"]
    API --> PG[("PostgreSQL")]
    API -->|"reads, deletes"| CH[("ClickHouse")]
    Engine -->|"writes results"| CH
    Foundry["Foundry parity tests<br/>(contracts/)"] -->|"vectors"| Engine
    CH --> NB["Notebooks<br/>(Python)"]
    Engine -.->|"file sink (CLI)"| NB
```

## Quick start

You need only git and Docker with the Compose plugin (tested with Docker 29.9.1 and Compose v5.6.0), and free host ports 5432, 8123, 50051, 3000 and 8080.

```sh
git clone https://github.com/nzmpi/LenSym
cd LenSym
docker compose up            # or: docker compose up --wait
```

This starts:

- PostgreSQL 18 and ClickHouse 26.8;
- the gRPC engine on 127.0.0.1:50051 (built on first start, which takes minutes);
- the API on 127.0.0.1:3000 (see [`api/README.md`](api/README.md));
- the web UI.

When the `web` container is up, open http://127.0.0.1:8080:

1. Pick a bundled scenario (`price-crash`, `delayed-oracle`, `bridge-outage` or `morpho-price-crash`).
2. Set a seed and a number of paths, and click **Start run**.
3. The run page shows the result hash.
4. **View results** opens the charts, with an **Event log** tab per path.
5. **Run again with seed N** repeats the run and gives the same hash.

![LenSym run page showing the result hash](docs/images/run.png)

`docker compose up postgres clickhouse` starts only the databases.

### Stop and clean up

- Stop with Ctrl+C (or `docker compose down` after `--wait`).
- `docker compose down -v` also deletes all local PostgreSQL and ClickHouse data (runs and saved scenario versions); add `--rmi local` to remove the built images.
- The engine image reports git SHA `unknown` unless you stamp it: `LENSYM_GIT_SHA=$(git rev-parse HEAD) docker compose build engine`.

### Local-only defaults

- All ports are bound to 127.0.0.1 only.
- The database credentials (user, password and database all `lensym`) are dev defaults committed in `infra/docker-compose.yml`.
- This is a local-only tool: do not expose these ports or reuse the credentials anywhere else.

### Changing the ClickHouse schema

- The tables are created from `infra/clickhouse/initdb/*.sql`, which the image runs only when its data volume is empty.
- To apply a schema change to an existing setup, run `docker compose down -v` (this deletes all local PostgreSQL and ClickHouse data).
- Starting ClickHouse once with `CLICKHOUSE_ALWAYS_RUN_INITDB_SCRIPTS=1` reruns every file: it creates new tables and applies new idempotent files (e.g. `ALTER TABLE ... ADD COLUMN IF NOT EXISTS`), but it does not change tables that already exist through their `CREATE TABLE IF NOT EXISTS`.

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

## Development

Reference docs:

- [API and result sink](api/README.md): endpoints, run lifecycle, ClickHouse and file sinks, integration tests.
- [Notebooks](notebooks/README.md): the CLI notebook and price calibration.
- [Scenarios](scenarios/README.md).
- [Aave parity vectors](contracts/vectors/README.md) and [Morpho parity vectors](contracts/morpho/vectors/README.md).

To develop or run parts from source you need:

- Rust 1.100.1 via rustup (`engine/rust-toolchain.toml` selects it)
- Node 22.23.5
- Foundry 1.5.1 (`contracts/` needs its submodules: `git submodule update --init --recursive`)
- Python >=3.14 with uv 0.13.x

### Web UI

- In compose, the `web` service (`web/Dockerfile`: static build served by nginx, non-root, port 8080) proxies `/api/*` to the `api` service, with buffering off for the SSE stream.
- `npm run dev -w web` serves the UI on http://localhost:5173 and proxies `/api/*` to the API at `LENSYM_API_URL` (default `http://127.0.0.1:3000`).
- `npm run build -w web` writes `web/dist/`.
- Charts use Recharts.

## Credits and licence

The protocol models are based on Aave v3 and Morpho Blue.

Upstream sources:

- [aave-dao/aave-v3-origin](https://github.com/aave-dao/aave-v3-origin) **v3.7.0** is the parity reference for the Solidity parity tests and the source of the formulas ported to Rust.
  The Licensed Work (Aave v3.7) is (c) 2026 Aave DAO, represented by its governance smart contracts, and is licensed under the Business Source License 1.1 (Licensor: Aave DAO, represented by its governance smart contracts; see its [LICENSE](https://github.com/aave-dao/aave-v3-origin/blob/v3.7.0/LICENSE)).
- [morpho-org/morpho-blue](https://github.com/morpho-org/morpho-blue) at `main` commit `e9df9fba6288dec1323ad10d57e915f9089098ec` (pinned as the `contracts/morpho/lib/morpho-blue` submodule) is the parity reference for the Morpho Solidity parity tests and the source of the formulas ported to Rust.
  Per its README, `src/Morpho.sol` is GPL-2.0-or-later and its other files are MIT apart from two files LenSym does not use (the MIT files: Morpho Association).

Licences in this repository:

| Path | Licence | Upstream and notes |
|---|---|---|
| `engine/crates/lensym-math` | BUSL-1.1 ([LICENSE](engine/crates/lensym-math/LICENSE)) | Ports Aave code. |
| `engine/crates/lensym-aave` | BUSL-1.1 ([LICENSE](engine/crates/lensym-aave/LICENSE)) | Ports Aave code. |
| `contracts/` (Foundry harness and generated parity vectors) | BUSL-1.1 ([LICENSE](contracts/LICENSE)) | Builds on the Aave code ported in `lensym-math` and `lensym-aave`. |
| `contracts/morpho/` (Foundry harness and parity vectors) | GPL-2.0-or-later ([LICENSE](contracts/morpho/LICENSE), [vectors README](contracts/morpho/vectors/README.md)) | For [morpho-org/morpho-blue](https://github.com/morpho-org/morpho-blue), built on its MIT libraries (Morpho Association); GPL-2.0-or-later, as later Morpho Blue work there builds on its GPL-2.0-or-later `Morpho.sol`. |
| `engine/crates/lensym-morpho` | GPL-2.0-or-later ([LICENSE](engine/crates/lensym-morpho/LICENSE)) | Rust port of Morpho Blue: its GPL-2.0-or-later `Morpho.sol` (Morpho Labs) and MIT maths files (Morpho Association), with that notice in each header. |
| built engine (`lensym-sim` and the crates above it) | MIT, BUSL-1.1 and GPL-2.0-or-later code combined | LenSym does not publish engine binaries. |
| `proto/grpc/health/v1/health.proto` | Apache-2.0 (see its header) | The gRPC health protocol, vendored unchanged. |
| everything else | MIT ([LICENSE](LICENSE)) | |
