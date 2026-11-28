# LenSym plan

## Goal and scope

LenSym is a replayable simulator for a lending protocol under stress: changing prices, thin liquidity, delayed oracles, bridge failures and liquidations. The approach is a physics simulation applied to market infrastructure. A Rust discrete-event and Monte Carlo engine, exposed over gRPC, runs scenarios deterministically: the same scenario, seed and engine version always give bit-identical results, and every run writes an append-only event log. The first protocol model is an Aave v3-style pool. Its money maths uses fixed point and matches the real Aave v3 contracts, which Foundry parity tests check. A thin TypeScript API stores scenarios and run metadata in PostgreSQL and serves bulk results from ClickHouse to a React UI. Python is used only for notebooks and calibration. The target user is a single researcher running everything locally with `docker compose`, with no login.

**MVP (milestones M0-M8) is done when:** on a clean machine, `docker compose up` followed by opening the UI lets you run each of the three bundled scenarios (price crash, delayed oracle, bridge outage) with a chosen seed and number of paths, and see the charts and the event log. Re-running with the same seed gives the same result hash. CI runs the replay test and the Solidity parity tests, and both pass.

**Out of scope for the MVP:** auth and multi-user use, hosting, any mainnet or real-money use, live chain data, historical price replay, order-book or AMM liquidity models, learning or game-theoretic agents, running Solidity inside the simulation (an embedded EVM), protocols other than Aave v3 (post-MVP milestone P1), the full scenario editor (the MVP has a basic parameter form), and stepping forward and backward through a run in the UI.

## Decisions (agreed with the user)

- **Protocol:** an Aave v3-style pool with several assets, LTV and liquidation threshold, health factor, a kinked interest-rate curve, a liquidation bonus and a close factor. The parity reference is `aave-dao/aave-v3-origin` **v3.7.0** (latest release, 2026-08-05). The protocol model sits behind one minimal Rust trait so other protocols can be added later. Aave is the only implementation, and there is no multi-protocol framework.
- **Aave licence:** `aave-v3-origin` v3.7.0 is under Business Source License 1.1 (Licensor: Aave DAO), not MIT. Per its LICENSE, the Change Date to MIT is the earlier of 2027-03-06 and the date in the `change-date` record on `v37.aavelicense.eth`. Its Additional Use Grant counts "omission of proper credit/attribution" as harm to Aave. LenSym uses it only as a Foundry test dependency, never deployed, and as the reference for the Rust port of its formulas. Aave is credited in the README and in the header of each ported Rust file. Whether this use is fine is an open question below.
- **Solidity:** parity tests only. Foundry generates test vectors from the real Aave v3 libraries, and both the Foundry tests and the Rust tests check against those vectors. No EVM runs during simulation.
- **Determinism:** the master seed derives one ChaCha RNG stream per path, keyed by path index. Paths run in parallel but results do not depend on thread scheduling. Money amounts are U256 fixed point with Aave's wad (1e18) and ray (1e27) units and its rounding. Time is event-driven (a priority queue ordered by time, then insertion sequence), with optional fixed ticks for price paths. Transcendental float maths (exp, ln, sqrt in price paths) uses a pure-Rust libm, so results do not depend on the platform's math library. Run metadata stores the scenario hash, seed, engine version and git SHA.
- **Storage:** PostgreSQL holds scenarios and their versions, runs, seeds and status, and is owned by the API. ClickHouse holds event logs, per-path time series and aggregate metrics.
- **Engine writes results to ClickHouse directly** (approved by the user, a deviation from routing all writes through the API), so bulk data does not pass through Node. Conditions: (1) the engine writes through a small result-sink interface with two implementations, ClickHouse (batched) and file; tests and the CLI use the file sink and need no database. (2) The API owns run status in PostgreSQL; a run is complete only after the engine reports that its write finished, and every row carries run_id so a crashed or cancelled run's partial rows can be found and cleaned up. (3) Small summaries still return over gRPC; the API only reads from ClickHouse. (4) The ClickHouse table layout has one owner: migrations in `infra/`.
- **API:** TypeScript. It stores scenarios, starts runs on the engine over gRPC, streams progress to the browser and reads results. It contains no simulation logic.
- **Market and agents:** synthetic price paths (geometric Brownian motion with optional jumps, plus scripted shocks). A simple price-impact function, with a depth parameter per asset, applies when liquidators sell seized collateral. The oracle updates on a heartbeat or a deviation threshold, after a latency. A bridge is a message channel that can delay, drop, or halt for a time window; it carries cross-chain oracle updates and liquidator capital. Liquidators follow rules: they act when the trade is profitable, after a delay, with limited capital and gas costs. Borrowers are passive except for scripted withdrawal runs.
- **Repo:** a monorepo with `engine/` (Rust workspace), `proto/` (gRPC definitions shared by all parts), `contracts/` (Foundry), `api/` (TypeScript), `web/` (React and Vite), `notebooks/` (Python with uv), `infra/` (docker compose, DB schemas) and `scenarios/` (bundled scenarios). JS packages use npm workspaces, because npm is already installed and pnpm is not.
- **Scenario format:** a `Scenario` protobuf message in `proto/` is the single schema. On disk and in PostgreSQL it is stored as protobuf canonical JSON, so there is no second schema to keep in sync.

## Tool versions

"Latest" means latest stable as of 2026-11-28, from GitHub releases, the npm registry, crates.io and nodejs.org. "Local" means installed on this machine. Pin the exact versions in each manifest when its task starts.

| Tool | Latest (verified) | Local | Plan |
|---|---|---|---|
| Rust | 1.100.1 | 1.88.0 | pin 1.100.1 via `rust-toolchain.toml`, edition 2024 |
| tonic / tonic-prost-build / prost | 0.14.9 / 0.14.9 / 0.14.6 | - | gRPC server and codegen |
| protox (pure-Rust protoc) | 0.10.0 | protoc not installed | candidate so the Rust build does not need `protoc`; senior-dev confirms it works with tonic-prost-build 0.14 |
| tokio | 1.54.1 | - | |
| rand_chacha | 0.10.0 | - | per-path RNG |
| ruint / alloy-primitives | 1.21.1 / 1.7.3 | - | U256 for fixed point; senior-dev picks one |
| pbjson / pbjson-build / pbjson-types | 0.9.0 / 0.9.0 / 0.9.0 | - | ProtoJSON (serde) for the prost types, so Rust reads `scenarios/*.json`; depends on prost ^0.14 |
| clickhouse (Rust crate) | 0.15.3 | - | engine writes bulk output |
| Foundry (forge) | v1.10.1 | 1.5.1-stable | upgrade local; pin in CI |
| Node.js | 26.13.1 LTS ("Lithium") | 22.23.5 | use Node 26 LTS; local needs upgrade |
| TypeScript | 7.0.2 | - | 7.x is the new native compiler; if a tool does not support it yet, fall back to the latest 5.x/6.x and note it in the PR |
| Fastify | 5.12.8 | - | API server |
| @connectrpc/connect, connect-node | 2.3.0 | - | gRPC client in the API, gRPC protocol to tonic |
| @bufbuild/protobuf, protoc-gen-es | 2.17.0 | - | TS codegen |
| buf CLI | v1.75.0 | not installed | lint and TS codegen for `proto/` |
| pg | 8.23.1 | - | |
| node-pg-migrate | 9.0.0 | - | PostgreSQL migrations, run by the API at boot; peer dependency pg >=4.3.0 <9.0.0 |
| @clickhouse/client | 1.25.0 | - | |
| vitest | 5.1.2 | - | TS tests |
| React | 19.3.1 | - | |
| Vite | 8.4.0 | - | |
| ClickHouse server | 26.8 LTS (v26.8.50.9-lts) | not installed | docker image |
| PostgreSQL server | 19.0 tagged | psql 18.6 | docker image `postgres:18` to match the local client; 19 can be adopted later |
| Python | 3.15.2 | 3.14.4 | `>=3.14` |
| uv | 0.13.10 | 0.13.7 | |
| Charting library, rayon, libm, GitHub Actions versions | **not verified** | - | pick and verify in the task that introduces them |

## Checklist

### M0: Repo skeleton and tooling
- [ ] Monorepo layout from Decisions, root README with prerequisites and versions, `.gitignore`, `rust-toolchain.toml`, Cargo workspace in `engine/`, npm workspaces for `api/` and `web/` `[middle-dev]`
- [ ] `proto/`: `Scenario`, `RunRequest`, `RunProgress`, `RunSummary` messages and the `Engine` service (`StartRun`, `StreamProgress`, `CancelRun`); `RunRequest` carries the API-assigned `run_id`; buf lint config; codegen for Rust (build.rs, with ProtoJSON via pbjson-build) and TS (buf), both building `[senior-dev]`
- [ ] Root `compose.yaml` containing only `include: [infra/docker-compose.yml]`, so `docker compose up` works from the repo root; `infra/docker-compose.yml` with postgres and clickhouse (healthchecks, named volumes); engine, api and web services added as they land `[middle-dev]`
- [ ] CI (GitHub Actions): cargo fmt, clippy, test; forge test; npm lint, typecheck, test; buf lint `[middle-dev]`

### M1: Deterministic engine core (`engine/`)
- [ ] Event queue ordered by (time, sequence number), simulation clock, event handler dispatch `[senior-dev]`
- [ ] Seeding: master seed to a per-path ChaCha stream; test that path N's output is the same whether run alone, in a batch, or with a different thread count `[senior-dev]`
- [ ] Append-only event log type: every event, serialisable, with a running hash per path `[senior-dev]`
- [ ] Replay: rebuild a run from its log and get the same final state hash; rerun from scenario plus seed and get an identical log. Both are tests in CI `[senior-dev]`
- [ ] Fixed-point module (wad/ray mul and div with Aave rounding, percentage maths) on U256, with unit tests `[senior-dev]`

### M2: Aave v3 protocol model and Solidity parity
- [ ] Minimal `Protocol` trait, only the operations the engine calls: supply, borrow, repay, withdraw, accrue, liquidate, health factor and account data. Doc comment states that Aave is the only implementation for now `[senior-dev]`
- [ ] Aave v3 model: reserves with liquidity and borrow indexes, kinked rate strategy, LTV, liquidation threshold, health factor, liquidation with bonus and close factor, reserve factor, bad debt accounting. Checked against `aave-v3-origin` v3.7.0, citing the source file for each formula and crediting Aave in each ported file's header `[senior-dev]`
- [ ] `contracts/`: Foundry project with `aave-v3-origin` v3.7.0 as a dependency. A script calls the real libraries (WadRayMath, PercentageMath, MathUtils, rate strategy, the liquidation calculations) on a grid of inputs and writes `contracts/vectors/*.json`. The vectors are committed; CI regenerates them and fails on a diff `[senior-dev]`
- [ ] Parity tests: Foundry asserts the vectors against the libraries, and Rust tests run the model against the same vectors (exact integer equality). Both run in CI `[senior-dev]`
- [ ] README: credit Aave (`aave-v3-origin` v3.7.0, BUSL-1.1) as the parity reference and the source of the ported formulas, with a link to its LICENSE `[middle-dev]`

### M3: Market, oracle, bridge and agents
- [ ] Price process: GBM with optional jumps, tick schedule, scripted shocks; floats via pure-Rust libm, quantised to fixed point at the boundary `[senior-dev]`
- [ ] Liquidity: price-impact function with a depth parameter per asset, used for liquidator sales `[senior-dev]`
- [ ] Oracle: heartbeat and deviation-threshold updates, latency, staleness; the protocol reads only the oracle price, never the true price `[senior-dev]`
- [ ] Bridge: message channel with delay, drop probability and halt windows, carrying cross-chain oracle updates and liquidator capital `[senior-dev]`
- [ ] Agents: rule-based liquidators (profit check, reaction delay, capital limit, gas cost); passive borrowers built from the scenario's initial positions; scripted withdrawal runs `[senior-dev]`
- [ ] Metrics per path: bad debt, liquidation count and volume, health factor distribution, utilisation, rates, reserves, oracle-versus-true price error `[senior-dev]`
- [ ] Three bundled scenarios in `scenarios/`: price crash, delayed oracle, bridge outage `[senior-dev]`

### M4: Engine service and Monte Carlo runner
- [ ] Monte Carlo runner: N paths in parallel with deterministic aggregation of quantiles across paths; cancellation; run result hash = hash of the per-path log hashes in path-index order, returned in `RunSummary` `[senior-dev]`
- [ ] Result-sink interface (write batch, finish) with a file implementation; the runner writes only through it `[senior-dev]`
- [ ] tonic gRPC server for the `Engine` service; progress streaming; run metadata (scenario hash, seed, engine version, git SHA); the final message reports that the sink write finished, plus the small `RunSummary` `[senior-dev]`
- [ ] Small CLI (`lensym run scenario.json --seed --paths`) on the same code path with the file sink, for tests and notebooks; a test per bundled scenario that runs it and checks its known run result hash `[middle-dev]`
- [ ] Engine Dockerfile and compose service `[middle-dev]`

### M5: Storage
- [ ] PostgreSQL schema and migrations: scenarios (with versions), runs (status, seed, scenario version, engine version, result hash, timestamps), as node-pg-migrate migrations in `api/` that the API applies at boot before it serves requests `[senior-dev]`
- [ ] ClickHouse schema as migrations in `infra/` (the only owner of the table layout): `events`, `path_timeseries`, `run_metrics`, keyed by run_id and path; `.sql` files mounted into the ClickHouse image's `/docker-entrypoint-initdb.d` so a clean `docker compose up` creates them; the SQL is idempotent (`CREATE ... IF NOT EXISTS`). The image runs these files only when the data volume is empty, so applying a schema change to an existing local setup needs `docker compose down -v` (or setting `CLICKHOUSE_ALWAYS_RUN_INITDB_SCRIPTS=1`) `[senior-dev]`
- [ ] ClickHouse result sink in the engine (batched inserts) behind the M4 sink interface; integration test against the compose ClickHouse that a run's rows read back match its log hash. Database tests stay out of the default run (`#[ignore]`d); add a CI job that starts the compose databases and runs `cargo test -- --ignored` `[senior-dev]`

### M6: TypeScript API (`api/`)
- [ ] Fastify app with config, health endpoint, pg and ClickHouse clients, and Connect gRPC client to the engine `[senior-dev]`
- [ ] Scenario endpoints: list, get, create a new version, validated against the proto schema; bundled scenarios seeded at startup `[middle-dev]`
- [ ] Run endpoints: start (seed, number of paths), status, cancel, and progress streamed to the browser (SSE) relayed from the engine stream; run status persisted in PostgreSQL, marked complete only after the engine reports its write finished; failed or cancelled runs marked so their partial ClickHouse rows (by run_id) can be found and cleaned up `[senior-dev]`
- [ ] Result endpoints (read-only): aggregate metrics, one path's time series, one path's event log (paginated) from ClickHouse, served only for completed runs `[middle-dev]`
- [ ] API tests (vitest): unit tests in `npm test`, database tests in `npm run test:integration`, run in the M5 compose CI job; Dockerfile and compose service `[middle-dev]`

### M7: React UI (`web/`)
- [ ] Design proposal for the MVP screens: scenario list and parameter form, run launcher with progress, results view (true versus oracle price, health factor distribution, bad debt quantiles, liquidations), event log table. Needs user approval before building `[senior-designer]`
- [ ] Vite and React app shell, API client, routing, chosen charting library (version verified) `[senior-designer]`
- [ ] Scenario list and basic parameter form (edits a new scenario version) `[senior-designer]`
- [ ] Run launcher (seed, number of paths) with live progress and cancel; shows the run result hash when complete `[senior-designer]`
- [ ] Results view: charts and event log table for one selected path `[senior-designer]`
- [ ] Web Dockerfile and compose service `[middle-dev]`

### M8: Calibration notebooks and MVP acceptance
- [ ] `notebooks/` uv project; notebook that runs the CLI and loads its file-sink output (and, optionally, a completed run's results from ClickHouse) `[middle-dev]`
- [ ] Calibration notebook: estimate GBM drift, volatility and jump parameters from a user-supplied CSV of prices and write them into a scenario. The data source is supplied by the user; none is bundled `[senior-dev]`
- [ ] End-to-end acceptance per the MVP definition above, on a clean clone, with README quick-start updated `[senior-dev]`

### P1 (post-MVP): Additional protocols
- [ ] Choose the next protocol with the user (for example Compound v3) and add a second `Protocol` implementation with its own parity vectors; widen the trait only where that implementation needs it `[senior-dev]`

## Open questions
- The user still has to choose the second protocol for P1. It does not block the MVP.
- Aave licence (BUSL-1.1, see Decisions): the user is reading the licence to confirm that LenSym's use (Foundry test dependency, never deployed, plus the Rust port of the formulas) is fine. Not yet confirmed; should be settled before M2.
- Price data for calibration (M8): the user supplies a CSV; which assets and source to use is up to the user and does not block anything.
