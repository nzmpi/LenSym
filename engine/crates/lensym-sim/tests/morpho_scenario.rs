//! Morpho scenarios: validation, and runs through the sim.

use std::sync::atomic::AtomicBool;

use lensym_engine::{EventLog, Model, replay, run_path};
use lensym_morpho::Morpho;
use lensym_proto::v1::{
    Event, Liquidator, MarketAmount, MorphoIrm, PriceShock, Scenario, TokenAmount, Withdrawal,
};
use lensym_protocol::U256;
use lensym_sim::{AnyWorld, World};

const FIXTURE: &str = include_str!("../../lensym-proto/tests/fixtures/scenario.json");
const MORPHO: &str = include_str!("../../lensym-proto/tests/fixtures/morpho_scenario.json");
const HOUR: u64 = 3_600_000;
const USDC: usize = 1;
/// The fixture's markets: AdaptiveCurve, 86% LLTV, 10% fee; no IRM, 94.5% LLTV, no fee.
const M86: usize = 0;
const M945: usize = 1;

fn amount(market: &str, amount: &str) -> MarketAmount {
    MarketAmount {
        market: market.into(),
        amount: amount.into(),
    }
}

/// Two WETH/USDC markets that differ in LLTV, fee and IRM.
fn morpho() -> Scenario {
    serde_json::from_str(MORPHO).unwrap()
}

fn error(s: &Scenario) -> String {
    AnyWorld::new(s).err().expect("rejected").to_string()
}

fn run_any(s: &Scenario, seed: u64, path: u32) -> (AnyWorld, EventLog<Event>) {
    let (w, initial) = AnyWorld::new(s).unwrap();
    let never = AtomicBool::new(false);
    run_path(w, initial, s.horizon_ms, seed, path, &never).unwrap()
}

fn run_morpho(s: &Scenario) -> World<Morpho> {
    let (w, initial) = World::new_morpho(s).unwrap();
    let never = AtomicBool::new(false);
    run_path(w, initial, s.horizon_ms, 1, 0, &never).unwrap().0
}

fn usdc(x: u64) -> U256 {
    U256::from(x) * U256::from(1_000_000)
}

fn weth(x: u64) -> U256 {
    U256::from(x) * U256::from(10u64.pow(18))
}

/// Flat prices, WETH x0.6 at 1 h (3000 -> 1800 USD); one liquidator with `capital` USDC.
fn crash(capital: u64) -> Scenario {
    let mut s = morpho();
    for a in &mut s.assets {
        let p = a.price_process.as_mut().unwrap();
        let gbm = p.gbm.as_mut().unwrap();
        gbm.volatility = "0".into();
        gbm.drift = "0".into();
        p.shocks.clear();
    }
    s.assets[0].price_process.as_mut().unwrap().shocks = vec![PriceShock {
        at_ms: HOUR,
        multiplier: "600000000000000000".into(),
    }];
    s.liquidators = vec![Liquidator {
        name: "bot".into(),
        reaction_delay_ms: 12_000,
        capital: vec![TokenAmount {
            asset: "USDC".into(),
            amount: usdc(capital).to_string(),
        }],
        gas_cost_usd: "5000000000000000000".into(),
        bridged_capital: vec![],
    }];
    s
}

/// Adds borrower-1 collateral and debt in the 86% market.
fn borrow_in_86(s: &mut Scenario, debt: u64) {
    let p = &mut s.positions[1];
    p.morpho_collateral
        .push(amount("weth-usdc-86", &weth(100).to_string()));
    p.morpho_borrows
        .push(amount("weth-usdc-86", &usdc(debt).to_string()));
}

#[test]
fn morpho_scenario_is_deterministic() {
    let s = morpho();
    let (a, log_a) = run_any(&s, 7, 0);
    let (b, log_b) = run_any(&s, 7, 0);
    assert!(matches!(a, AnyWorld::Morpho(_)));
    assert_eq!(log_a.hash(), log_b.hash());
    assert_eq!(a.metrics(), b.metrics());
    assert_eq!(a.state_hash(), b.state_hash());
    let (fresh, _) = AnyWorld::new(&s).unwrap();
    assert_eq!(replay(fresh, &log_a).state_hash(), a.state_hash());
    assert_ne!(log_a.hash(), run_any(&s, 8, 0).1.hash());
    // The WETH shock (x0.6 at 1 h) gets borrower-1 liquidated.
    let m = a.metrics();
    assert!(m.summary.liquidations > 0);
    // One entry per market.
    assert!(m.snapshots.iter().all(|s| s.reserves.len() == 2));
    assert_eq!(m.summary.deficit.len(), 2);
}

#[test]
fn morpho_metrics_map_onto_reserve_columns() {
    // Borrowing in both markets: the AdaptiveCurve one accrues interest and fees.
    let mut s = crash(0);
    borrow_in_86(&mut s, 100_000);
    s.liquidators.clear();
    let m = run_morpho(&s).metrics();
    let first = &m.snapshots[0].reserves[M86];
    assert_eq!(
        (first.supplied, first.debt, first.cash),
        (usdc(10_000_000), usdc(100_000), usdc(9_900_000))
    );
    // 1% utilisation: a supply rate about 1% of the borrow rate, less the 10% fee.
    assert!(!first.variable_borrow_rate.is_zero());
    let supply_rate = first.variable_borrow_rate / U256::from(100) * U256::from(9) / U256::from(10);
    assert!(first.liquidity_rate.abs_diff(supply_rate) <= U256::from(10));
    let end = m.snapshots.last().unwrap();
    assert!(end.reserves[M86].debt > usdc(100_000));
    assert!(!end.reserves[M86].treasury_accrued.is_zero());
    // No IRM: no interest, no rate; no fee: no treasury; no liquidation: no deficit.
    let r = end.reserves[M945];
    assert_eq!(r.debt, usdc(200_000));
    for x in [
        r.variable_borrow_rate,
        r.liquidity_rate,
        r.treasury_accrued,
        r.treasury_fees,
        r.deficit,
    ] {
        assert_eq!(x, U256::ZERO);
    }
    // The HF is the worse market's: at 1800 USD, 94.5% of 180k over 200k.
    assert_eq!(end.min_hf, U256::from(850_500_000_000_000_000u64));
}

/// The repay is limited by the liquidator's wallet: no close factor.
#[test]
fn morpho_liquidation_repays_up_to_the_wallet() {
    let m = run_morpho(&crash(50_000)).metrics();
    let first = m.liquidations[0];
    assert_eq!((first.collateral, first.debt), (M945, M945));
    // Shares rounded down, then their assets up: the wallet, within one unit.
    assert!(first.debt_repaid <= usdc(50_000));
    assert!(first.debt_repaid + U256::ONE >= usdc(50_000));
    assert!(!first.bad_debt);
}

/// Limited by the borrower's collateral: all of it is seized and the rest socialised.
#[test]
fn morpho_liquidation_seizes_all_collateral_and_socialises_the_rest() {
    let m = run_morpho(&crash(1_000_000)).metrics();
    let first = m.liquidations[0];
    assert!(first.bad_debt);
    assert_eq!(first.collateral_seized, weth(100));
    let deficit = usdc(200_000) - first.debt_repaid;
    assert_eq!(m.summary.deficit, vec![U256::ZERO, deficit]);
    let end = m.snapshots.last().unwrap();
    assert_eq!(end.reserves[M945].supplied, usdc(10_000_000) - deficit);
    // At 1 USD per USDC.
    assert_eq!(m.summary.deficit_usd, deficit * U256::from(10u64.pow(12)));
}

/// Two markets with the same tokens draw on one USDC wallet.
#[test]
fn morpho_liquidators_share_wallets_across_markets() {
    let mut s = crash(50_000);
    borrow_in_86(&mut s, 200_000);
    let w = run_morpho(&s);
    let m = w.metrics();
    let markets: Vec<usize> = m.liquidations.iter().map(|l| l.debt).collect();
    assert!(
        markets.contains(&M86) && markets.contains(&M945),
        "{markets:?}"
    );
    let l = &w.liquidators()[0];
    assert_eq!(l.liquidations, m.liquidations.len() as u64);
    // USDC is 1 USD flat: the wallet's gain is the PnL plus gas, to a USDC unit per sale.
    let gain = (l.wallet[USDC] - usdc(50_000)) * U256::from(10u64.pow(12));
    let n = U256::from(l.liquidations);
    let want = l.pnl_usd + n * U256::from(5_000_000_000_000_000_000u64);
    assert!(
        gain.abs_diff(want) <= n * U256::from(10u64.pow(12)),
        "{gain} vs {want}"
    );
}

#[test]
fn morpho_scenario_variants() {
    let mut s = morpho();
    s.morpho_markets[1].irm = MorphoIrm::AdaptiveCurve as i32;
    s.morpho_markets[1].lltv = "0".into();
    s.morpho_markets[1].fee = "250000000000000000".into();
    // LLTV 0: borrower-1 cannot borrow.
    assert_eq!(
        error(&s),
        "positions.morpho_borrows: InsufficientCollateral"
    );
    s.positions[1].morpho_borrows.clear();
    run_any(&s, 1, 0);
}

#[test]
fn invalid_morpho_scenarios_are_rejected() {
    let check = |f: &dyn Fn(&mut Scenario), field: &str| {
        let mut s = morpho();
        f(&mut s);
        let err = AnyWorld::new(&s)
            .err()
            .unwrap_or_else(|| panic!("{field} accepted"));
        assert_eq!(err.field, field, "{err}");
    };
    // Exactly one of Aave reserves or Morpho markets.
    check(
        &|s| {
            s.assets[0].reserve =
                serde_json::from_str::<Scenario>(FIXTURE).unwrap().assets[0].reserve
        },
        "reserve",
    );
    check(&|s| s.morpho_markets.clear(), "reserve");
    check(
        &|s| s.morpho_markets[1].name = "weth-usdc-86".into(),
        "morpho_markets.name",
    );
    check(&|s| s.morpho_markets[0].name.clear(), "morpho_markets.name");
    check(
        &|s| s.morpho_markets[0].loan_asset = "DAI".into(),
        "morpho_markets.loan_asset",
    );
    check(
        &|s| s.morpho_markets[0].collateral_asset = "DAI".into(),
        "morpho_markets.collateral_asset",
    );
    check(
        &|s| s.morpho_markets[0].collateral_asset = "USDC".into(),
        "morpho_markets.collateral_asset",
    );
    check(
        &|s| s.morpho_markets[0].lltv = "1000000000000000000".into(),
        "morpho_markets.lltv",
    );
    check(
        &|s| s.morpho_markets[0].lltv = String::new(),
        "morpho_markets.lltv",
    );
    check(
        &|s| s.morpho_markets[0].fee = "250000000000000001".into(),
        "morpho_markets.fee",
    );
    check(
        &|s| s.morpho_markets[0].irm = MorphoIrm::Unspecified as i32,
        "morpho_markets.irm",
    );
    // Positions: the right kind, a known market, a positive amount.
    check(
        &|s| {
            s.positions[0].supplies = vec![TokenAmount {
                asset: "USDC".into(),
                amount: "1".into(),
            }]
        },
        "positions",
    );
    check(
        &|s| s.positions[0].morpho_supplies[0].market = "nope".into(),
        "positions.morpho_supplies.market",
    );
    check(
        &|s| s.positions[1].morpho_collateral[0].market = "nope".into(),
        "positions.morpho_collateral.market",
    );
    check(
        &|s| s.positions[1].morpho_borrows[0].market = "nope".into(),
        "positions.morpho_borrows.market",
    );
    check(
        &|s| s.positions[1].morpho_borrows[0].amount = "0".into(),
        "positions.morpho_borrows.amount",
    );
    check(
        &|s| s.positions[1].account = "lender".into(),
        "positions.account",
    );
    check(
        &|s| s.liquidators[0].name = "lender".into(),
        "liquidators.name",
    );
    check(
        &|s| {
            s.withdrawals = vec![Withdrawal {
                at_ms: 0,
                account: "lender".into(),
                asset: "USDC".into(),
                amount: "1".into(),
            }]
        },
        "withdrawals",
    );
    // The shared asset checks still run.
    check(&|s| s.assets[0].oracle = None, "oracle");
    check(&|s| s.assets[0].decimals = 256, "decimals");
    // 10^78 > U256::MAX (about 1.16e77).
    check(&|s| s.assets[0].decimals = 78, "decimals");
}

#[test]
fn aave_scenario_rejects_morpho_positions() {
    let mut s: Scenario = serde_json::from_str(FIXTURE).unwrap();
    s.positions[0].morpho_supplies = vec![amount("m", "1")];
    assert_eq!(World::new(&s).err().unwrap().field, "positions");
    // World::new is Aave's.
    assert_eq!(World::new(&morpho()).err().unwrap().field, "morpho_markets");
}

/// Isolated markets: collateral in a healthy market neither covers nor makes liquidatable
/// another market's debt.
#[test]
fn morpho_shortfall_and_liquidatable_debt_are_per_market() {
    let mut s = crash(0);
    s.liquidators.clear();
    let usd = |x: U256| x * U256::from(10u64.pow(12));
    // At 1800 USD, the 94.5% market is 20k USD short: 200k debt, 180k collateral.
    let m = run_morpho(&s).metrics();
    assert_eq!(m.summary.insolvent_debt_usd, usd(usdc(20_000)));
    // A healthy 86% market for the same borrower: 100 WETH backing 1 USDC unit.
    let p = &mut s.positions[1];
    p.morpho_collateral
        .push(amount("weth-usdc-86", &weth(100).to_string()));
    p.morpho_borrows.push(amount("weth-usdc-86", "1"));
    let m = run_morpho(&s).metrics();
    assert_eq!(m.summary.insolvent_debt_usd, usd(usdc(20_000)));
    // Only the 94.5% market's debt is liquidatable.
    let end = m.snapshots.last().unwrap();
    assert_eq!(end.liquidatable_debt_usd, usd(usdc(200_000)));
}
