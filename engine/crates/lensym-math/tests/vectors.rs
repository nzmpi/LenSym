//! Parity with Aave v3.7.0: every case of the Solidity-generated vectors in `contracts/vectors/`
//! (see its README), read from the repo at test time. Outputs must match exactly, and the Rust
//! function must return `None` exactly where Aave reverts.

use std::path::PathBuf;

use lensym_math::U256;
use lensym_math::math_utils::{
    calculate_compounded_interest, calculate_linear_interest, mul_div_ceil,
};
use lensym_math::percentage::*;
use lensym_math::wad_ray::*;
use serde_json::Value;

/// Vector files replayed by a Rust test: the first three here, the next two in
/// `lensym-aave/tests/vectors.rs`, `pool_scenarios.json` in `lensym-aave/tests/pool_scenarios.rs`.
const REPLAYED: &[&str] = &[
    "wad_ray_math.json",
    "percentage_math.json",
    "math_utils.json",
    "interest_rate_strategy.json",
    "liquidation.json",
    "pool_scenarios.json",
];
/// Committed vector files with no Rust replay yet. A file moves to `REPLAYED` with its test.
const NOT_YET_REPLAYED: &[&str] = &[];

/// Every `contracts/vectors/*.json` must be listed, so a new file can't go unchecked silently.
#[test]
fn every_vector_file_is_accounted_for() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../contracts/vectors");
    let mut found: Vec<String> = std::fs::read_dir(dir)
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
        "contracts/vectors/*.json changed: add the new file's Rust replay to REPLAYED, or list it in NOT_YET_REPLAYED"
    );
}

/// Runs every case of `contracts/vectors/<file>` through `run(fn, inputs)` (`None` = reverted)
/// and fails listing the mismatches. `count` must equal the number of cases read.
fn check(file: &str, run: impl Fn(&str, &[U256]) -> Option<Vec<U256>>) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../contracts/vectors")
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
            .map(|s| s.as_str().unwrap().parse().unwrap())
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

fn u64_of(x: U256) -> u64 {
    x.try_into().expect("timestamp fits u64 (uint40 in Aave)")
}

#[test]
fn wad_ray_math() {
    check("wad_ray_math.json", |f, a| {
        let r = match f {
            "wadMul" => wad_mul(a[0], a[1]),
            "wadDiv" => wad_div(a[0], a[1]),
            "rayMul" => ray_mul(a[0], a[1]),
            "rayMulFloor" => ray_mul_floor(a[0], a[1]),
            "rayMulCeil" => ray_mul_ceil(a[0], a[1]),
            "rayDiv" => ray_div(a[0], a[1]),
            "rayDivFloor" => ray_div_floor(a[0], a[1]),
            "rayDivCeil" => ray_div_ceil(a[0], a[1]),
            "rayToWad" => Some(ray_to_wad(a[0])),
            "wadToRay" => wad_to_ray(a[0]),
            _ => panic!("no Rust counterpart for {f}"),
        };
        r.map(|v| vec![v])
    });
}

#[test]
fn percentage_math() {
    check("percentage_math.json", |f, a| {
        let r = match f {
            "percentMul" => percent_mul(a[0], a[1]),
            "percentMulFloor" => percent_mul_floor(a[0], a[1]),
            "percentMulCeil" => percent_mul_ceil(a[0], a[1]),
            "percentDiv" => percent_div(a[0], a[1]),
            "percentDivFloor" => percent_div_floor(a[0], a[1]),
            "percentDivCeil" => percent_div_ceil(a[0], a[1]),
            _ => panic!("no Rust counterpart for {f}"),
        };
        r.map(|v| vec![v])
    });
}

#[test]
fn math_utils() {
    check("math_utils.json", |f, a| {
        let r = match f {
            "calculateLinearInterest" => {
                calculate_linear_interest(a[0], u64_of(a[1]), u64_of(a[2]))
            }
            "calculateCompoundedInterest" => {
                calculate_compounded_interest(a[0], u64_of(a[1]), u64_of(a[2]))
            }
            "mulDivCeil" => mul_div_ceil(a[0], a[1], a[2]),
            _ => panic!("no Rust counterpart for {f}"),
        };
        r.map(|v| vec![v])
    });
}
