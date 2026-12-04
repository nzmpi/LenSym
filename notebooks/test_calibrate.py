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
    x = (p["drift"] - p["volatility"] ** 2 / 2) * dt + p["volatility"] * np.sqrt(dt) * rng.standard_normal(n)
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
    assert est["stddev"] == pytest.approx(TRUE["stddev"], abs=0.01)
    # Drift's standard error is volatility / sqrt(years) ~ 0.27: only a loose check is possible.
    assert abs(est["drift"] - TRUE["drift"]) < 3 * TRUE["volatility"] / np.sqrt(YEARS)
    assert len(rets) == YEARS * STEPS_PER_YEAR


def test_no_jumps_when_pure_gbm(tmp_path):
    est, _ = cal.estimate(cal.load_prices(synthetic_csv(tmp_path / "p.csv", {**TRUE, "intensity": 0.0})))
    assert est["intensity"] < 1.0  # a 4-MAD threshold flags very few normal returns
    assert est["volatility"] == pytest.approx(TRUE["volatility"], rel=0.02)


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

