//! Parity with Aave v3.7.0: every case of the Solidity-generated vectors in `contracts/vectors/`
//! (see its README), read from the repo at test time. Outputs must match exactly, and the Rust
//! function must return `None` exactly where Aave reverts.

use std::path::PathBuf;

use lensym_aave::U256;
use lensym_aave::liquidation::calculate_available_collateral_to_liquidate;
use lensym_aave::rates::{
    CalculateInterestRatesParams, InterestRateData, calculate_interest_rates,
};
use serde_json::Value;

/// Runs every case of `contracts/vectors/<file>` through `run(fn, inputs)` (`None` = reverted)
/// and fails listing the mismatches. `count` must equal the number of cases read.
// Same loader as lensym-math/tests/vectors.rs; test crates cannot share code without a helper crate.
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

fn bps(x: U256) -> u32 {
    x.try_into()
        .expect("rate param fits u32 (uint16/uint32 in Aave)")
}

#[test]
fn interest_rate_strategy() {
    check("interest_rate_strategy.json", |f, a| {
        assert_eq!(f, "calculateInterestRates", "no Rust counterpart for {f}");
        let data = InterestRateData {
            optimal_usage_ratio: bps(a[0]),
            base_variable_borrow_rate: bps(a[1]),
            variable_rate_slope1: bps(a[2]),
            variable_rate_slope2: bps(a[3]),
        };
        // The generator sets these through setInterestRateParams, so they must pass its checks.
        data.validate().unwrap();
        let params = CalculateInterestRatesParams {
            unbacked: a[4],
            liquidity_added: a[5],
            liquidity_taken: a[6],
            total_debt: a[7],
            reserve_factor: a[8],
            virtual_underlying_balance: a[9],
        };
        calculate_interest_rates(&params, &data)
            .map(|(liquidity, variable)| vec![liquidity, variable])
    });
}

#[test]
fn liquidation() {
    check("liquidation.json", |f, a| {
        assert_eq!(
            f, "calculateAvailableCollateralToLiquidate",
            "no Rust counterpart for {f}"
        );
        calculate_available_collateral_to_liquidate(a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[0])
            .map(|c| vec![c.collateral, c.debt, c.protocol_fee])
    });
}
