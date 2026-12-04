import json

import lensym_nb as nb

BIG = 2**256 - 1  # U256::MAX, the "no debt" min_hf


def test_load_run_keeps_u256_exact(tmp_path):
    for t in nb.TABLES:
        rows = [{"run_id": "r", "path": 0, "min_hf": str(BIG), "deficit_usd": "5"}] if t == "path_summary" else []
        (tmp_path / f"{t}.jsonl").write_text("".join(json.dumps(r) + "\n" for r in rows))
    ps = nb.load_run(tmp_path)["path_summary"]
    assert ps.min_hf[0] == BIG and ps.deficit_usd[0] == 5
