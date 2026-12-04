import json

import numpy as np
import pandas as pd
import pytest

import calibrate as cal
from lensym_nb import REPO

TRUE = {"drift": 0.10, "volatility": 0.60, "intensity": 20.0, "mean": -0.08, "stddev": 0.02}
YEARS, STEPS_PER_YEAR = 5, 365 * 24  # hourly


def synthetic_csv(path, p=TRUE, seed=1):
    """Hourly GBM-with-jumps prices, simulated exactly like the engine's model."""
    rng = np.random.default_rng(seed)
    n, dt = YEARS * STEPS_PER_YEAR, 1 / STEPS_PER_YEAR
    z = rng.standard_normal(n // 2)
    z = rng.permutation(np.concatenate([z, -z]))  # antithetic: the noise sums to 0, so drift is testable
    x = (p["drift"] - p["volatility"] ** 2 / 2) * dt + p["volatility"] * np.sqrt(dt) * z
    k = rng.poisson(p["intensity"] * dt, n)
    x += k * p["mean"] + np.sqrt(k) * p["stddev"] * rng.standard_normal(n)
    ts = pd.date_range("2020-01-01", periods=n + 1, freq="h", tz="UTC")
    price = 3000 * np.exp(np.concatenate([[0], np.cumsum(x)]))
    pd.DataFrame({"timestamp": ts.strftime("%Y-%m-%dT%H:%M:%SZ"), "price": price}).to_csv(path, index=False)
    return path


def test_recovers_known_parameters(tmp_path):
    est, rets = cal.estimate(cal.load_prices(synthetic_csv(tmp_path / "p.csv")))
    assert est["volatility"] == pytest.approx(TRUE["volatility"], rel=0.02)
    assert est["intensity"] == pytest.approx(TRUE["intensity"], rel=0.25)  # Poisson: ~100 jumps
    assert est["mean"] == pytest.approx(TRUE["mean"], abs=0.01)
    assert est["stddev"] == pytest.approx(TRUE["stddev"], abs=0.003)  # ~2 standard errors at ~100 jumps
    assert est["drift"] == pytest.approx(TRUE["drift"], abs=0.02)
    # 4 MAD-sd of one hour's diffusion: 4 * 0.6 / sqrt(8760) ~ 0.026
    assert est["min_jump"] == pytest.approx(4 * TRUE["volatility"] / np.sqrt(STEPS_PER_YEAR), rel=0.05)
    assert len(rets) == YEARS * STEPS_PER_YEAR


def test_stddev_removes_diffusion_noise(tmp_path):
    # Fixed-size jumps: each jump return's spread is only diffusion (sd 0.6 / sqrt(8760) ~ 0.0064).
    est, _ = cal.estimate(cal.load_prices(synthetic_csv(tmp_path / "p.csv", {**TRUE, "stddev": 0.0})))
    assert est["stddev"] < 0.003


def test_no_jumps_when_pure_gbm(tmp_path):
    est, _ = cal.estimate(cal.load_prices(synthetic_csv(tmp_path / "p.csv", {**TRUE, "intensity": 0.0})))
    assert est["intensity"] < 1.0  # a 4-MAD threshold flags very few normal returns
    assert est["volatility"] == pytest.approx(TRUE["volatility"], rel=0.02)


def test_mixed_iso8601_forms(tmp_path):
    (tmp_path / "p.csv").write_text(
        "timestamp,price\n2024-01-01,1\n2024-01-02T12:00:00Z,2\n2024-01-03T00:00:00+02:00,3\n")
    ts = cal.load_prices(tmp_path / "p.csv").timestamp
    assert ts.iloc[2] == pd.Timestamp("2024-01-02T22:00:00Z")


@pytest.mark.parametrize("csv, msg", [
    ("time,price\n2024-01-01,1\n", "missing column"),
    ("timestamp,price\n2024-01-01,1\nnope,2\n2024-01-03,3\n", "unparseable timestamp"),
    ("timestamp,price\n2024-01-01,1\n2024-01-02,x\n2024-01-03,3\n", "unparseable price"),
    ("timestamp,price\n2024-01-01,1\n2024-01-02,0\n2024-01-03,3\n", "> 0"),
    ("timestamp,price\n2024-01-01,1\n2024-01-01,2\n2024-01-03,3\n", "duplicate"),
    ("timestamp,price\n2024-01-01,1\n2024-01-02,2\n", "at least 3"),
])
def test_bad_csv(tmp_path, csv, msg):
    (tmp_path / "p.csv").write_text(csv)
    with pytest.raises(ValueError, match=msg):
        cal.load_prices(tmp_path / "p.csv")


def test_apply_params_writes_wad_strings():
    base = json.loads((REPO / "scenarios" / "price-crash.json").read_text())
    out = cal.apply_params(base, "WETH", TRUE, "x")
    pp = out["assets"][0]["priceProcess"]
    assert pp["gbm"] == {"drift": "100000000000000000", "volatility": "600000000000000000"}
    assert pp["jumps"] == {"intensity": "20000000000000000000", "mean": "-80000000000000000",
                           "stddev": "20000000000000000"}
    assert pp["shocks"] == base["assets"][0]["priceProcess"]["shocks"]
    assert "jumps" not in base["assets"][0]["priceProcess"]  # base untouched
    with pytest.raises(ValueError, match="no asset"):
        cal.apply_params(base, "BTC", TRUE, "x")
    with pytest.raises(ValueError, match="API rule"):
        cal.apply_params(base, "WETH", TRUE, "weth_2024")

