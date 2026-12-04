"""Helpers shared by the notebooks: run the CLI, load a run from files or ClickHouse.

U256 values (wad/ray) arrive as base-10 strings. Top-level U256 columns become Python
ints (exact); nested ones (inside reserves/prices/liquidators) stay as loaded (strings from files, ints from ClickHouse), convert
with int() when you need them. Divide by WAD only when you plot.
"""

import json
import os
import subprocess
import urllib.parse
import urllib.request
from pathlib import Path

import pandas as pd

WAD = 10**18
REPO = Path(__file__).resolve().parent.parent
TABLES = ("events", "path_timeseries", "liquidations", "path_summary")
# Top-level UInt256 columns, per table (see infra/clickhouse/initdb/001_tables.sql).
U256 = {
    "path_timeseries": ["liquidatable_debt_usd", "min_hf"],
    "liquidations": ["debt_repaid", "collateral_seized", "protocol_fee",
                     "debt_repaid_usd", "collateral_seized_usd"],
    "path_summary": ["deficit_usd", "insolvent_debt_usd", "debt_repaid_usd",
                     "collateral_seized_usd", "min_hf", "withdrawals_unserved_usd"],
}


def run_cli(scenario, out, run_id, paths=50, seed=0):
    """Build and run `lensym run`; returns its RunSummary (parsed stdout JSON).

    `out/run_id` must not exist yet (the CLI refuses an existing run directory).
    """
    cmd = ["cargo", "run", "--release", "-q", "-p", "lensym-cli", "--", "run", str(scenario),
           "--paths", str(paths), "--seed", str(seed), "--out", str(out), "--run-id", run_id]
    done = subprocess.run(cmd, cwd=REPO / "engine", capture_output=True, text=True)
    if done.returncode:
        raise RuntimeError(done.stderr)
    return json.loads(done.stdout)


def _frame(table, rows):
    df = pd.DataFrame(rows)
    for c in U256.get(table, []):
        if c in df:
            df[c] = df[c].map(int).astype(object)  # keep Python ints: int64 would wrap on sum()
    return df


def load_run(run_dir):
    """Loads a file-sink run directory into {table: DataFrame}."""
    run_dir = Path(run_dir)
    out = {}
    for t in TABLES:
        with open(run_dir / f"{t}.jsonl") as f:
            out[t] = _frame(t, [json.loads(line) for line in f])
        if "path" in out[t]:  # workers finish out of order; sort by path like ClickHouse does
            out[t] = out[t].sort_values("path", kind="stable", ignore_index=True)
    return out


def load_clickhouse(run_id, tables=("path_summary", "liquidations", "path_timeseries")):
    """Loads a completed run from ClickHouse over HTTP. Needs LENSYM_CLICKHOUSE_URL,
    LENSYM_CLICKHOUSE_USER and LENSYM_CLICKHOUSE_PASSWORD (dev values: api/.env.example).
    Skips `events` (raw prost bytes) and `log_hash`."""
    url, user, pw = (os.environ[k] for k in (
        "LENSYM_CLICKHOUSE_URL", "LENSYM_CLICKHOUSE_USER", "LENSYM_CLICKHOUSE_PASSWORD"))
    out = {}
    for t in tables:
        cols = "* EXCEPT log_hash" if t == "path_summary" else "*"
        q = f"SELECT {cols} FROM lensym.{t} WHERE run_id = {{r:String}} ORDER BY path{'' if t == 'path_summary' else ', time_ms'} FORMAT JSONEachRow"
        req = urllib.request.Request(
            f"{url}/?{urllib.parse.urlencode({'param_r': run_id})}", data=q.encode(),
            headers={"X-ClickHouse-User": user, "X-ClickHouse-Key": pw})
        with urllib.request.urlopen(req) as r:
            out[t] = _frame(t, [json.loads(line) for line in r.read().decode().splitlines()])
    return out
