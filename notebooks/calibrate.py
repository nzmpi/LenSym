"""Calibrate an asset's price process (GBM + compound-Poisson jumps) from a price CSV.

Model and units are the engine's (engine/crates/lensym-market/src/price.rs): log price
X gets (drift - volatility^2/2) dt + volatility sqrt(dt) Z per step, plus jumps
N(mean, stddev^2) arriving `intensity` times per year; dt in years of 365 days; drift
is not compensated for jumps. Scenario fields are wad strings (1e18 = 1.0).
"""

import copy
import re
from decimal import Decimal

import numpy as np
import pandas as pd

WAD = 10**18
MS_PER_YEAR = 365 * 86_400_000
COLUMNS = ("timestamp", "price")


def load_prices(path):
    """Reads a CSV with a header and columns `timestamp` (ISO 8601, e.g. 2024-01-31 or
    2024-01-31T12:00:00Z) and `price` (> 0, any currency). Extra columns are ignored.
    Returns it sorted by time; raises ValueError on bad input."""
    df = pd.read_csv(path)
    missing = [c for c in COLUMNS if c not in df.columns]
    if missing:
        raise ValueError(f"{path}: missing column(s) {missing}; expected {list(COLUMNS)}, got {list(df.columns)}")
    ts = pd.to_datetime(df["timestamp"], utc=True, errors="coerce", format="ISO8601")
    price = pd.to_numeric(df["price"], errors="coerce")
    for name, col in (("timestamp", ts), ("price", price)):
        if col.isna().any():
            raise ValueError(f"{path}: unparseable {name} in data row(s) {list(df.index[col.isna()][:5] + 1)}")
    if not (np.isfinite(price) & (price > 0)).all():
        raise ValueError(f"{path}: price must be finite and > 0")
    df = pd.DataFrame({"timestamp": ts, "price": price}).sort_values("timestamp", ignore_index=True)
    if df["timestamp"].duplicated().any():
        raise ValueError(f"{path}: duplicate timestamp(s), e.g. {df['timestamp'][df['timestamp'].duplicated()].iloc[0]}")
    if len(df) < 3:
        raise ValueError(f"{path}: need at least 3 prices, got {len(df)}")
    return df


def estimate(prices, threshold=4.0):
    """Estimates {drift, volatility, intensity, mean, stddev}, all annualised, from
    `load_prices` output. A log return is a jump when its standardised value
    r / sqrt(dt) is more than `threshold` robust standard deviations (MAD) from the
    median; smaller jumps go into drift and volatility. Also returns `min_jump`, the
    smallest detectable |log jump| at the median step, and the per-return frame (`r`,
    `dt`, `jump`) for plotting."""
    t = prices["timestamp"]
    r = np.diff(np.log(prices["price"].to_numpy(float)))
    dt = (t.diff().dt.total_seconds().to_numpy()[1:]) / (MS_PER_YEAR / 1000)
    z = r / np.sqrt(dt)
    scale = 1.4826 * np.median(np.abs(z - np.median(z)))  # MAD -> sd for a normal
    jump = np.abs(z - np.median(z)) > threshold * scale if scale > 0 else np.zeros(len(r), bool)
    rc, dtc = r[~jump], dt[~jump]
    # Diffusion MLE for uneven steps: r ~ N(a dt, sigma^2 dt), a = drift - sigma^2/2.
    a = rc.sum() / dtc.sum()
    var = np.mean((rc - a * dtc) ** 2 / dtc)
    years = dt.sum()
    rj, dtj = r[jump] - a * dt[jump], dt[jump]  # remove the diffusion mean from jump returns
    params = {
        "drift": a + var / 2,
        "volatility": np.sqrt(var),
        "intensity": jump.sum() / years,
        "mean": rj.mean() if len(rj) else 0.0,
        # The jump return also holds that step's diffusion noise (variance sigma^2 dt): take it out.
        "stddev": np.sqrt(max(rj.var(ddof=1) - var * dtj.mean(), 0.0)) if len(rj) > 1 else 0.0,
        "min_jump": threshold * scale * np.sqrt(np.median(dt)),
    }
    return {k: float(v) for k, v in params.items()}, pd.DataFrame({"r": r, "dt": dt, "jump": jump})


def wad(x):
    """A float as a wad string, rounded toward zero."""
    return str(int(Decimal(repr(float(x))) * WAD))


def apply_params(scenario, symbol, params, name):
    """A copy of `scenario` (ProtoJSON dict) whose asset `symbol` uses `params`; shocks,
    tick interval and everything else stay. No jumps detected -> no `jumps` field."""
    out = copy.deepcopy(scenario)
    assets = [a for a in out["assets"] if a["symbol"] == symbol]
    if not assets:
        raise ValueError(f"no asset {symbol!r} in scenario; has {[a['symbol'] for a in out['assets']]}")
    pp = assets[0]["priceProcess"]
    pp["gbm"] = {"drift": wad(params["drift"]), "volatility": wad(params["volatility"])}
    pp.pop("jumps", None)
    if params["intensity"] > 0:
        pp["jumps"] = {k: wad(params[k]) for k in ("intensity", "mean", "stddev")}
    if not re.fullmatch(r"[a-z0-9-]{1,64}", name):
        raise ValueError(f"scenario name {name!r} must match ^[a-z0-9-]{{1,64}}$ (the API rule)")
    out["name"] = name
    out["description"] = (f"{scenario.get('name', '')} with {symbol}'s GBM and jump parameters "
                          f"calibrated from a user-supplied price CSV. {scenario.get('description', '')}")
    return out
