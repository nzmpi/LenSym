# Notebooks

Back to the [main README](../README.md).

`notebooks/` is a uv project (Python 3.14).

## run_cli.ipynb

- Builds and runs the `lensym` CLI on a bundled scenario (50 paths), loads the file-sink output and plots it; it needs the Rust toolchain.
- Shared helpers are in `notebooks/lensym_nb.py` (new notebooks can import it).
- The last cell loads a completed run from ClickHouse when `CH_RUN_ID` and `LENSYM_CLICKHOUSE_URL`, `LENSYM_CLICKHOUSE_USER`, `LENSYM_CLICKHOUSE_PASSWORD` are set (dev values: `api/.env.example`).

```sh
cd notebooks
uv sync
uv run jupyter lab              # then open run_cli.ipynb
uv run jupyter nbconvert --execute --to notebook --output-dir /tmp run_cli.ipynb   # headless check
uv run pytest                   # loader and calibration tests
```

## calibrate.ipynb

- Estimates one asset's GBM drift, volatility and jump parameters (annualised, as the engine uses them) from a price CSV you supply.
- Writes them into a copy of a scenario (default `price-crash.json`, asset `WETH`) and checks it with a 20-path CLI run.
- No price data is bundled. The CSV needs a header with `timestamp` (ISO 8601) and `price` (> 0).
- Set `LENSYM_PRICES_CSV` to its path; optional `LENSYM_ASSET` and `LENSYM_SCENARIO_OUT` (default `lensym-out/scenarios/calibrated-<asset>.json`, never overwritten).
- The method and its assumptions are in the notebook's first cell; the code is `notebooks/calibrate.py`.

```sh
LENSYM_PRICES_CSV=/path/to/prices.csv uv run jupyter nbconvert --execute --to notebook --output-dir /tmp calibrate.ipynb
```

## Conventions

- Commit notebooks with outputs cleared (`uv run jupyter nbconvert --clear-output --inplace <nb>`).
- Money values load as exact Python ints (wad, 1e18); divide only for plots.
- The notebooks are not run in CI (they need a Rust build and Python 3.14).
