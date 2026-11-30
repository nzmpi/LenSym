//! Replays `contracts/vectors/pool_scenarios.json` (full aave-v3-origin v3.7.0 Pool runs, see
//! its README) through `AavePool`: after every step the revert and error, the outputs and every
//! recorded reserve and user field must match exactly.

use std::path::PathBuf;

use lensym_aave::rates::InterestRateData;
use lensym_aave::{AavePool, Error, Protocol, ReserveConfig, U256, UserReserve};
use serde_json::Value;

/// `PoolRunner.T0`: the market is deployed and every scenario configured at this time (s).
const T0: u64 = 1_700_000_000;

fn num(v: &Value) -> U256 {
    v.as_str().unwrap().parse().unwrap()
}

fn small<T: TryFrom<U256>>(v: &Value) -> T {
    T::try_from(num(v)).unwrap_or_else(|_| panic!("{v} out of range"))
}

/// Aave's revert name as the model reports it. Solidity panics (overflow 0x11, division by zero
/// 0x12) and a bare revert are all `Error::Math` here; the other names are the variants' own.
fn error_name(e: Error) -> &'static [&'static str] {
    match e {
        Error::Math => &["Panic(0x11)", "Panic(0x12)", "EmptyRevert"],
        Error::InvalidAmount => &["InvalidAmount"],
        Error::InvalidBurnAmount => &["InvalidBurnAmount"],
        Error::NotEnoughAvailableUserBalance => &["NotEnoughAvailableUserBalance"],
        Error::NoDebtOfSelectedType => &["NoDebtOfSelectedType"],
        Error::LtvValidationFailed => &["LtvValidationFailed"],
        Error::HealthFactorLowerThanLiquidationThreshold => {
            &["HealthFactorLowerThanLiquidationThreshold"]
        }
        Error::CollateralCannotCoverNewBorrow => &["CollateralCannotCoverNewBorrow"],
        Error::SelfLiquidation => &["SelfLiquidation"],
        Error::HealthFactorNotBelowThreshold => &["HealthFactorNotBelowThreshold"],
        Error::CollateralCannotBeLiquidated => &["CollateralCannotBeLiquidated"],
        Error::SpecifiedCurrencyNotBorrowedByUser => &["SpecifiedCurrencyNotBorrowedByUser"],
        Error::MustNotLeaveDust => &["MustNotLeaveDust"],
        // Config and reserve-id errors cannot come out of a replayed Pool call.
        other => panic!("unexpected model error {other:?}"),
    }
}

/// Compares every field of a recorded JSON object with `actual(key)`; an unknown key fails, so
/// nothing recorded goes unchecked.
fn check_object(ctx: &str, expected: &Value, actual: impl Fn(&str) -> Option<Value>) {
    for (k, v) in expected.as_object().unwrap() {
        if k == "positions" {
            continue;
        }
        let got = actual(k).unwrap_or_else(|| panic!("{ctx}: unchecked field {k}"));
        assert_eq!(&got, v, "{ctx}.{k}");
    }
}

fn s(x: impl ToString) -> Option<Value> {
    Some(Value::String(x.to_string()))
}

fn config(row: &Value) -> ReserveConfig {
    let c = row["config"].as_array().unwrap();
    ReserveConfig {
        decimals: small(&c[0]),
        ltv: small(&c[2]),
        liquidation_threshold: small(&c[3]),
        liquidation_bonus: small(&c[4]),
        reserve_factor: small(&c[5]),
        liquidation_protocol_fee: small(&c[6]),
        rate_strategy: InterestRateData {
            optimal_usage_ratio: small(&c[7]),
            base_variable_borrow_rate: small(&c[8]),
            variable_rate_slope1: small(&c[9]),
            variable_rate_slope2: small(&c[10]),
        },
    }
}

/// Runs one step; `Ok(outputs)` or the model's error.
fn run(
    p: &mut AavePool,
    now_ms: u64,
    action: &str,
    a: &[Value],
    prices: &mut [U256],
) -> Result<Vec<U256>, Error> {
    let id = |i: usize| -> usize { small(&a[i]) };
    let acct = |i: usize| -> u32 { small(&a[i]) };
    match action {
        "supply" => p
            .supply(now_ms, acct(0), id(1), num(&a[2]))
            .map(|()| vec![]),
        "borrow" => p
            .borrow(now_ms, acct(0), id(1), num(&a[2]), prices)
            .map(|()| vec![]),
        "withdraw" => p
            .withdraw(now_ms, acct(0), id(1), num(&a[2]), prices)
            .map(|x| vec![x]),
        "repay" => p.repay(now_ms, acct(0), id(1), num(&a[2])).map(|x| vec![x]),
        "setPrice" => {
            prices[id(0)] = num(&a[1]);
            Ok(vec![])
        }
        "liquidationCall" => p
            .liquidate(now_ms, acct(0), acct(1), id(2), id(3), num(&a[4]), prices)
            .map(|l| vec![l.debt_repaid, l.collateral_received, l.protocol_fee]),
        _ => panic!("no Protocol counterpart for action {action}"),
    }
}

#[test]
fn pool_scenarios() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../contracts/vectors/pool_scenarios.json");
    let json: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let scenarios = json["scenarios"].as_array().unwrap();
    let mut steps_run = 0;

    for sc in scenarios {
        let name = sc["name"].as_str().unwrap();
        let rows = sc["reserves"].as_array().unwrap();
        let mut p = AavePool::new(rows.iter().map(config).collect()).unwrap();
        let mut prices: Vec<U256> = rows.iter().map(|r| num(&r["config"][1])).collect();
        // The PoolConfigurator setup at T0 (setReserveFactor, setReserveInterestRateData) runs
        // syncIndexesState + syncRatesState on every reserve, which is exactly `accrue`: it sets
        // lastUpdateTimestamp to T0 and the variable rate to the base rate.
        p.accrue(T0 * 1000).unwrap();

        for (i, st) in sc["steps"].as_array().unwrap().iter().enumerate() {
            steps_run += 1;
            let action = st["action"].as_str().unwrap();
            let ctx = format!("{name} step {i} ({action} {})", st["args"]);
            let now: u64 = small(&st["timestamp"]);
            let now_ms = now * 1000;

            match run(
                &mut p,
                now_ms,
                action,
                st["args"].as_array().unwrap(),
                &mut prices,
            ) {
                Ok(out) => {
                    assert!(
                        !st["reverts"].as_bool().unwrap(),
                        "{ctx}: Aave reverted with {}, model did not",
                        st["error"]
                    );
                    let expected: Vec<U256> =
                        st["outputs"].as_array().unwrap().iter().map(num).collect();
                    assert_eq!(out, expected, "{ctx}: outputs");
                }
                Err(e) => {
                    assert!(
                        st["reverts"].as_bool().unwrap(),
                        "{ctx}: model failed with {e:?}, Aave did not"
                    );
                    let aave = st["error"].as_str().unwrap();
                    assert!(
                        error_name(e).contains(&aave),
                        "{ctx}: Aave {aave}, model {e:?}"
                    );
                }
            }

            for (r, exp) in st["reserves"].as_array().unwrap().iter().enumerate() {
                let res = &p.reserves()[r];
                let d = &res.data;
                check_object(&format!("{ctx} reserve {r}"), exp, |k| match k {
                    "liquidityIndex" => s(d.liquidity_index),
                    "variableBorrowIndex" => s(d.variable_borrow_index),
                    "currentLiquidityRate" => s(d.current_liquidity_rate),
                    "currentVariableBorrowRate" => s(d.current_variable_borrow_rate),
                    "lastUpdateTimestamp" => s(d.last_update_timestamp),
                    "accruedToTreasury" => s(d.accrued_to_treasury),
                    "virtualUnderlyingBalance" => s(d.virtual_underlying_balance),
                    "deficit" => s(d.deficit),
                    "scaledATokenSupply" => s(d.scaled_a_token_supply),
                    "scaledDebtSupply" => s(d.scaled_variable_debt),
                    "treasuryScaledAToken" => s(res.treasury_scaled),
                    _ => None,
                });
            }

            for (u, exp) in st["users"].as_array().unwrap().iter().enumerate() {
                let ctx = format!("{ctx} user {u}");
                let a = p.account_data(now_ms, u as u32, &prices).unwrap();
                check_object(&ctx, exp, |k| match k {
                    "totalCollateralBase" => s(a.total_collateral_base),
                    "totalDebtBase" => s(a.total_debt_base),
                    "availableBorrowsBase" => s(a.available_borrows_base),
                    "currentLiquidationThreshold" => s(a.current_liquidation_threshold),
                    "ltv" => s(a.ltv),
                    "healthFactor" => s(a.health_factor),
                    _ => None,
                });
                let positions = exp["positions"].as_array().unwrap();
                assert_eq!(positions.len(), p.reserves().len(), "{ctx}: positions");
                for (r, pos) in positions.iter().enumerate() {
                    let ur = p
                        .user(u as u32)
                        .map_or_else(UserReserve::default, |x| x[r].clone());
                    check_object(&format!("{ctx} position {r}"), pos, |k| match k {
                        "scaledAToken" => s(ur.scaled_a_token),
                        "scaledDebt" => s(ur.scaled_debt),
                        "collateral" => Some(Value::Bool(ur.collateral)),
                        _ => None,
                    });
                }
            }
        }
    }
    // The generator's 20 scenarios and 170 steps: a truncated or partly read file fails here.
    assert_eq!((scenarios.len(), steps_run), (20, 170));
}
