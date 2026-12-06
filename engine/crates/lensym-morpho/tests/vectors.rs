//! Parity with morpho-blue e9df9fba: every case of the Solidity-generated vectors in
//! `contracts/morpho/vectors/` (see its README), read from the repo at test time. Outputs must
//! match exactly, and the Rust function must return `None` exactly where Morpho reverts.

use std::path::PathBuf;

use lensym_morpho::adaptive_curve_irm::{borrow_rate, curve, new_rate_at_target};
use lensym_morpho::exp_lib::w_exp;
use lensym_morpho::math_lib::*;
use lensym_morpho::shares_math_lib::*;
use lensym_morpho::{I256, U256};
use serde_json::Value;

const DIR: &str = "../../../contracts/morpho/vectors";

/// Vector files replayed by a test in this file, or (`market_scenarios.json`) in
/// `market_scenarios.rs`.
const REPLAYED: &[&str] = &[
    "math_lib.json",
    "shares_math_lib.json",
    "adaptive_curve_irm_lib.json",
    "exp_lib.json",
    "market_scenarios.json",
];
/// Committed vector files with no Rust replay yet. A file moves to `REPLAYED` with its test.
const NOT_YET_REPLAYED: &[&str] = &[];

/// Every `contracts/morpho/vectors/*.json` must be listed, so a new file can't go unchecked
/// silently.
#[test]
fn every_vector_file_is_accounted_for() {
    let mut found: Vec<String> =
        std::fs::read_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(DIR))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".json"))
            .collect();
    let mut known: Vec<String> = REPLAYED
        .iter()
        .chain(NOT_YET_REPLAYED)
        .map(|s| s.to_string())
        .collect();
    found.sort();
    known.sort();
    assert_eq!(
        found, known,
        "contracts/morpho/vectors/*.json changed: add the new file's Rust replay to REPLAYED, or list it in NOT_YET_REPLAYED"
    );
}

/// A base-10 string as raw 256 bits: `int256` values (leading `-`) in two's complement, as the
/// harness's `uint256(int256)` cast records them.
fn raw(s: &str) -> U256 {
    match s.strip_prefix('-') {
        Some(m) => m.parse::<U256>().unwrap().wrapping_neg(),
        None => s.parse().unwrap(),
    }
}

/// Runs every case of `contracts/morpho/vectors/<file>` through `run(fn, inputs)` (`None` =
/// reverted) and fails listing the mismatches. `count` must equal the number of cases read.
// Same loader as lensym-math/tests/vectors.rs, plus signed parsing; that crate is BUSL, so no
// code is shared with it.
fn check(file: &str, run: impl Fn(&str, &[U256]) -> Option<Vec<U256>>) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(DIR)
        .join(file);
    let json: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let cases = json["cases"].as_array().unwrap();
    assert_eq!(
        json["count"].as_u64(),
        Some(cases.len() as u64),
        "{file}: count"
    );
    assert!(!cases.is_empty(), "{file}: no cases");
    let nums = |v: &Value| -> Vec<U256> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|s| raw(s.as_str().unwrap()))
            .collect()
    };
    let mut failures = Vec::new();
    for (i, case) in cases.iter().enumerate() {
        let f = case["fn"].as_str().unwrap();
        let expected = (!case["reverts"].as_bool().unwrap()).then(|| nums(&case["outputs"]));
        let got = run(f, &nums(&case["inputs"]));
        if got != expected {
            failures.push(format!(
                "#{i} {f}{:?}: expected {expected:?}, got {got:?}",
                case["inputs"]
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{file}: {} mismatches:\n{}",
        failures.len(),
        failures.join("\n")
    );
    eprintln!("{file}: {} cases match", cases.len());
}

fn u128_of(x: U256) -> u128 {
    x.try_into().expect("Market field fits uint128")
}

#[test]
fn math_lib() {
    check("math_lib.json", |f, a| {
        let r = match f {
            "mulDivDown" => mul_div_down(a[0], a[1], a[2]),
            "mulDivUp" => mul_div_up(a[0], a[1], a[2]),
            "wMulDown" => w_mul_down(a[0], a[1]),
            "wDivDown" => w_div_down(a[0], a[1]),
            "wDivUp" => w_div_up(a[0], a[1]),
            "wTaylorCompounded" => w_taylor_compounded(a[0], a[1]),
            _ => panic!("no Rust counterpart for {f}"),
        };
        r.map(|v| vec![v])
    });
}

#[test]
fn shares_math_lib() {
    check("shares_math_lib.json", |f, a| {
        let r = match f {
            "toSharesDown" => to_shares_down(a[0], a[1], a[2]),
            "toSharesUp" => to_shares_up(a[0], a[1], a[2]),
            "toAssetsDown" => to_assets_down(a[0], a[1], a[2]),
            "toAssetsUp" => to_assets_up(a[0], a[1], a[2]),
            _ => panic!("no Rust counterpart for {f}"),
        };
        r.map(|v| vec![v])
    });
}

#[test]
fn adaptive_curve_irm_lib() {
    check("adaptive_curve_irm_lib.json", |f, a| {
        let s = |i: usize| I256::from_raw(a[i]);
        match f {
            "_curve" => curve(s(0), s(1)).map(|v| vec![v.into_raw()]),
            "_newRateAtTarget" => new_rate_at_target(s(0), s(1)).map(|v| vec![v.into_raw()]),
            "_borrowRate" => borrow_rate(s(0), u128_of(a[1]), u128_of(a[2]), u128_of(a[3]), a[4])
                .map(|(avg, end)| vec![avg, end.into_raw()]),
            _ => panic!("no Rust counterpart for {f}"),
        }
    });
}

#[test]
fn exp_lib() {
    check("exp_lib.json", |f, a| match f {
        "wExp" => Some(vec![w_exp(I256::from_raw(a[0])).into_raw()]),
        _ => panic!("no Rust counterpart for {f}"),
    });
}
