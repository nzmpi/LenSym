use lensym_aave::U256;
use lensym_engine::{Model, replay};
use lensym_proto::v1::{Liquidator, PriceShock, Scenario, TokenAmount, Withdrawal};
use lensym_sim::metrics::{HF_BUCKET_EDGES, MAX_SNAPSHOTS};
use lensym_sim::{World, run};

const FIXTURE: &str = include_str!("../../lensym-proto/tests/fixtures/scenario.json");
const HOUR: u64 = 3_600_000;
const WETH: usize = 0;
const USDC: usize = 1;
/// Oracle latency (24 s) + reaction delay (12 s) of the fixture.
const REACT: u64 = 36_000;

fn wad(x: u64) -> U256 {
    U256::from(x) * U256::from(10u64).pow(U256::from(18))
}

/// USDC token units (6 decimals) to wad USD at $1.
fn usdc_usd(x: U256) -> U256 {
    x * U256::from(10u64.pow(12))
}

/// Flat prices, WETH x 0.6 at 1 h, one liquidator with 1M USDC.
fn crash() -> Scenario {
    let mut s: Scenario = serde_json::from_str(FIXTURE).unwrap();
    for a in &mut s.assets {
        let p = a.price_process.as_mut().unwrap();
        let gbm = p.gbm.as_mut().unwrap();
        gbm.volatility = "0".into();
        gbm.drift = "0".into();
        p.jumps = None;
        p.shocks.clear();
        a.oracle.as_mut().unwrap().via_bridge = false;
    }
    s.assets[WETH].price_process.as_mut().unwrap().shocks = vec![PriceShock {
        at_ms: HOUR,
        multiplier: "600000000000000000".into(),
    }];
    s.bridge = None;
    s.withdrawals.clear();
    s.liquidators = vec![Liquidator {
        name: "bot".into(),
        reaction_delay_ms: 12_000,
        capital: vec![TokenAmount {
            asset: "USDC".into(),
            amount: "1000000000000".into(),
        }],
        gas_cost_usd: "5000000000000000000".into(),
        bridged_capital: vec![],
    }];
    s
}

fn at(mut s: Scenario, horizon_ms: u64) -> World {
    s.horizon_ms = horizon_ms;
    run(&s, 1, 0).unwrap().0
}

#[test]
fn fixture_metrics_replay_and_add_up() {
    let s: Scenario = serde_json::from_str(FIXTURE).unwrap();
    let (world, log) = run(&s, 7, 3).unwrap();
    let m = world.metrics();
    let (fresh, _) = World::new(&s).unwrap();
    assert_eq!(replay(fresh, &log).metrics(), m);

    // Hourly over 24 h: 0 h .. 23 h, plus the horizon.
    let times: Vec<_> = m.snapshots.iter().map(|s| s.time_ms).collect();
    let want: Vec<_> = (0..=24).map(|h| h * HOUR).collect();
    assert_eq!(times, want);

    let sum = &m.summary;
    assert!(sum.liquidations > 0);
    assert_eq!(sum.liquidations, m.liquidations.len() as u64);
    assert_eq!(sum.liquidations, sum.liquidators[0].liquidations);
    let repaid = m
        .liquidations
        .iter()
        .map(|l| l.debt_repaid_usd)
        .sum::<U256>();
    assert_eq!(sum.debt_repaid_usd, repaid);
    assert_eq!(sum.withdrawals_served + sum.withdrawals_failed, 1);
}

#[test]
fn snapshots_do_not_change_the_simulation() {
    let s: Scenario = serde_json::from_str(FIXTURE).unwrap();
    let (hourly, _) = run(&s, 7, 3).unwrap();
    let mut dense = s.clone();
    dense.snapshot_interval_ms = 10_000;
    let (dense, _) = run(&dense, 7, 3).unwrap();
    assert_eq!(hourly.state_hash(), dense.state_hash());
    assert_eq!(hourly.metrics().liquidations, dense.metrics().liquidations);
    assert_eq!(dense.metrics().snapshots.len(), 8_640 + 1);
}

#[test]
fn snapshot_at_t0() {
    let w = at(crash(), 0);
    let m = w.metrics();
    assert_eq!(m.snapshots.len(), 1);
    let snap = &m.snapshots[0];

    let r = &snap.reserves[USDC];
    assert_eq!(r.supplied, U256::from(10_000_000_000_000u64));
    assert_eq!(r.debt, U256::from(200_000_000_000u64));
    assert_eq!(r.cash, U256::from(9_800_000_000_000u64));
    // 200k / 10M = 2%, ray.
    assert_eq!(
        r.utilisation,
        U256::from(2u64) * U256::from(10u64).pow(U256::from(25))
    );
    assert!(r.variable_borrow_rate > U256::ZERO);
    assert_eq!(snap.reserves[WETH].debt, U256::ZERO);

    // HF 1.2375 sits in [1.1, 1.25): bucket 3.
    assert_eq!(snap.hf_buckets.len(), HF_BUCKET_EDGES.len() + 1);
    assert_eq!(snap.hf_buckets[3].accounts, 1);
    assert_eq!(snap.hf_buckets[3].debt_usd, wad(200_000));
    assert_eq!(snap.hf_buckets.iter().map(|b| b.accounts).sum::<u32>(), 1);
    assert_eq!(snap.liquidatable_debt_usd, U256::ZERO);
    assert_eq!(snap.min_hf, U256::from(1_237_500_000_000_000_000u64));
    assert_eq!(snap.prices[WETH].error_bps, 0);
}

#[test]
fn oracle_error_and_staleness() {
    let mut s = crash();
    s.snapshot_interval_ms = 1_000;
    let w = at(s, HOUR + 30_000);
    let m = w.metrics();
    assert_eq!(m.snapshots.len(), 3_630 + 1);

    // At 1 h + 1 s the crash is published but not on chain: 3000 vs 1800 = +66.66%.
    let snap = m
        .snapshots
        .iter()
        .find(|s| s.time_ms == HOUR + 1_000)
        .unwrap();
    assert_eq!(snap.prices[WETH].true_price, wad(1_800));
    assert_eq!(snap.prices[WETH].on_chain_price, wad(3_000));
    assert_eq!(snap.prices[WETH].error_bps, 6_666);
    assert_eq!(snap.prices[WETH].staleness_ms, HOUR + 1_000);
    // After the arrival at 1 h + 24 s, no error.
    assert_eq!(m.snapshots.last().unwrap().prices[WETH].error_bps, 0);

    let sum = &m.summary;
    assert_eq!(sum.max_abs_oracle_error_bps, vec![6_666, 0]);
    // WETH: the initial price stayed until 1 h + 24 s; USDC never updates (24 h heartbeat).
    assert_eq!(sum.max_staleness_ms, vec![HOUR + 24_000, HOUR + 30_000]);
}

#[test]
fn bad_debt_before_and_after_liquidation() {
    // On chain but not yet liquidated: the borrower is insolvent and liquidatable.
    let w = at(crash(), HOUR + REACT - 1);
    let m = w.metrics();
    let last = m.snapshots.last().unwrap();
    assert_eq!(last.hf_buckets[0].accounts, 1);
    assert!(last.liquidatable_debt_usd > wad(200_000));
    assert!(last.min_hf < U256::from(10u64.pow(18)));
    // Debt (~200k plus interest) minus 100 WETH at $1800.
    let insolvent = m.summary.insolvent_debt_usd;
    assert!(
        insolvent > wad(20_000) && insolvent < wad(20_100),
        "{insolvent}"
    );
    assert_eq!(m.summary.deficit_usd, U256::ZERO);
    assert!(m.liquidations.is_empty());

    // The liquidation seizes all collateral; the rest becomes Aave deficit.
    let w = at(crash(), HOUR + REACT);
    let m = w.metrics();
    assert_eq!(m.liquidations.len(), 1);
    let l = m.liquidations[0];
    assert_eq!((l.time_ms, l.liquidator, l.borrower), (HOUR + REACT, 0, 1));
    assert_eq!((l.collateral, l.debt), (WETH, USDC));
    assert!(l.bad_debt);
    assert_eq!(l.debt_repaid_usd, usdc_usd(l.debt_repaid));
    // 18 decimals: tokens * $1800.
    assert_eq!(
        l.collateral_seized_usd,
        l.collateral_seized * U256::from(1_800)
    );
    let sum = &m.summary;
    assert!(sum.deficit[USDC] > U256::ZERO);
    assert_eq!(sum.deficit_usd, usdc_usd(sum.deficit[USDC]));
    assert_eq!(sum.insolvent_debt_usd, U256::ZERO);
    assert_eq!(sum.collateral_seized_usd, l.collateral_seized_usd);
    assert!(sum.liquidators[0].pnl_usd > U256::ZERO);
    assert_eq!(
        m.snapshots
            .last()
            .unwrap()
            .hf_buckets
            .iter()
            .map(|b| b.accounts)
            .sum::<u32>(),
        0
    );
}

#[test]
fn withdrawal_counts_and_unserved_value() {
    let mut s = crash();
    let w = |at_ms, account: &str, asset: &str, amount: String| Withdrawal {
        at_ms,
        account: account.into(),
        asset: asset.into(),
        amount,
    };
    s.withdrawals = vec![
        // More than the cash: fails, 10M USDC unserved.
        w(1_000, "lender", "USDC", "10000000000000".into()),
        // "All" of the borrower's WETH: fails the HF check, 100 WETH at $3000 unserved.
        w(2_000, "borrower-1", "WETH", U256::MAX.to_string()),
        w(3_000, "lender", "USDC", "1000000".into()),
    ];
    let sum = at(s, 10_000).metrics().summary;
    assert_eq!((sum.withdrawals_served, sum.withdrawals_failed), (1, 2));
    assert_eq!(sum.withdrawals_unserved_usd, wad(10_000_000) + wad(300_000));
}

#[test]
fn snapshot_shows_the_state_before_same_time_events() {
    let mut s = crash();
    s.snapshot_interval_ms = 1_000;
    s.withdrawals = vec![Withdrawal {
        at_ms: 1_000,
        account: "lender".into(),
        asset: "USDC".into(),
        amount: "1000000000000".into(),
    }];
    let m = at(s, 2_000).metrics();
    let cash: Vec<_> = m.snapshots.iter().map(|s| s.reserves[USDC].cash).collect();
    let before = U256::from(9_800_000_000_000u64);
    // At 1 s the withdrawal has not run yet; by 2 s (the horizon) it has.
    assert_eq!(
        cash,
        [before, before, before - U256::from(1_000_000_000_000u64)]
    );
}

#[test]
fn snapshot_interval_is_validated() {
    let check = |horizon_ms, interval, ok: bool| {
        let mut s = crash();
        s.horizon_ms = horizon_ms;
        s.snapshot_interval_ms = interval;
        // ok: the interval passes (a u64::MAX horizon then fails on MAX_STEPS).
        match World::new(&s) {
            Err(e) if e.field == "snapshot_interval_ms" => {
                assert!(!ok, "{horizon_ms}/{interval}: {e}")
            }
            _ => assert!(ok, "{horizon_ms}/{interval} accepted"),
        }
    };
    check(HOUR, 0, false);
    // 9,999 before the horizon plus the horizon: exactly the cap.
    check((MAX_SNAPSHOTS - 1) * 1_000, 1_000, true);
    check((MAX_SNAPSHOTS - 1) * 1_000 + 1, 1_000, false);
    check(u64::MAX, 1, false);
    check(u64::MAX, u64::MAX, true);
}
