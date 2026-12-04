import json

import lensym_nb as nb

BIG = 2**256 - 1  # U256::MAX, the "no debt" min_hf


def _write(tmp_path, summary_rows):
    for t in nb.TABLES:
        rows = summary_rows if t == "path_summary" else []
        (tmp_path / f"{t}.jsonl").write_text("".join(json.dumps(r) + "\n" for r in rows))
    return nb.load_run(tmp_path)["path_summary"]


def test_load_run_keeps_u256_exact(tmp_path):
    ps = _write(tmp_path, [{"run_id": "r", "path": 0, "min_hf": str(BIG), "deficit_usd": "5"}])
    assert ps.min_hf[0] == BIG and ps.deficit_usd[0] == 5


def test_small_u256_sum_does_not_wrap(tmp_path):
    # int64 would wrap: 2 * 6e18 > 2**63
    ps = _write(tmp_path, [{"run_id": "r", "path": i, "deficit_usd": "6000000000000000000"} for i in (0, 1)])
    assert ps.deficit_usd.sum() == 12 * 10**18
