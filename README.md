# LenSym

LenSym is a replayable, deterministic simulator of an Aave v3-style lending protocol under stress: price moves, liquidity shortages, delayed oracles, bridge failures and liquidations. A Rust engine serves simulations over gRPC, a TypeScript API sits in front of it, and a React UI drives it. Results go to PostgreSQL and ClickHouse, Foundry parity tests check the model against the real contracts, and Python notebooks analyse the output. It is a single-user local tool run through Docker Compose.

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

- Rust 1.100.1 via rustup (`engine/rust-toolchain.toml` selects it)
- Node 22.23.5
- Foundry 1.5.1
- Docker with Compose
- Python >=3.14 with uv 0.13.x

## Quick start

```sh
docker compose up
```

This starts PostgreSQL 18 and ClickHouse 26.8, and builds (minutes the first time) and starts the gRPC engine on 127.0.0.1:50051. `docker compose up postgres clickhouse` starts only the databases. The engine image reports git SHA `unknown` unless you stamp it: `LENSYM_GIT_SHA=$(git rev-parse HEAD) docker compose build engine`. All ports are bound to 127.0.0.1 only. The database credentials (user, password and database all `lensym`) are dev defaults committed in `infra/docker-compose.yml`; this is a local-only tool, so do not expose these ports or reuse the credentials anywhere else.

The ClickHouse tables are created from `infra/clickhouse/initdb/*.sql`, which the image runs only when its data volume is empty. To apply a schema change to an existing setup, run `docker compose down -v` (this deletes all local PostgreSQL and ClickHouse data). Starting ClickHouse once with `CLICKHOUSE_ALWAYS_RUN_INITDB_SCRIPTS=1` reruns every file: it creates new tables and applies new idempotent files (e.g. `ALTER TABLE ... ADD COLUMN IF NOT EXISTS`), but it does not change tables that already exist through their `CREATE TABLE IF NOT EXISTS`.

## Credits

The protocol model is based on Aave v3. [aave-dao/aave-v3-origin](https://github.com/aave-dao/aave-v3-origin) **v3.7.0** is the parity reference for the Solidity parity tests and the source of the formulas ported to Rust. The Licensed Work (Aave v3.7) is (c) 2026 Aave DAO, represented by its governance smart contracts, and is licensed under the Business Source License 1.1 (Licensor: Aave DAO, represented by its governance smart contracts; see its [LICENSE](https://github.com/aave-dao/aave-v3-origin/blob/v3.7.0/LICENSE)). `engine/crates/lensym-math` and `engine/crates/lensym-aave` port Aave code and `contracts/` (Foundry harness and generated parity vectors) builds on it; all three stay under BUSL-1.1 (see [engine/crates/lensym-math/LICENSE](engine/crates/lensym-math/LICENSE), [engine/crates/lensym-aave/LICENSE](engine/crates/lensym-aave/LICENSE) and [contracts/LICENSE](contracts/LICENSE)); everything else is MIT (see [LICENSE](LICENSE)).
