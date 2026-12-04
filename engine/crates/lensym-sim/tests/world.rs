use lensym_aave::{Error as PoolError, Protocol, U256};
use lensym_engine::{Model, replay};
use lensym_proto::v1::{Oracle, PriceShock, Scenario, Withdrawal};
use lensym_sim::{World, run, to_base};

const FIXTURE: &str = include_str!("../../lensym-proto/tests/fixtures/scenario.json");
const HOUR: u64 = 3_600_000;
const USDC: usize = 1;
const WETH: usize = 0;

fn fixture() -> Scenario {
    serde_json::from_str(FIXTURE).unwrap()
}

/// The fixture without randomness or bridge: flat prices, oracle off the bridge.
fn flat() -> Scenario {
    let mut s = fixture();
    for a in &mut s.assets {
        let p = a.price_process.as_mut().unwrap();
        p.gbm.as_mut().unwrap().volatility = "0".into();
        p.gbm.as_mut().unwrap().drift = "0".into();
        p.jumps = None;
        p.shocks.clear();
        a.oracle.as_mut().unwrap().via_bridge = false;
    }
    s.liquidators.clear();
    s.bridge = None;
    s.withdrawals.clear();
    s
}

fn withdrawal(at_ms: u64, account: &str, asset: &str, amount: &str) -> Withdrawal {
    Withdrawal {
        at_ms,
        account: account.into(),
        asset: asset.into(),
        amount: amount.into(),
    }
}

#[test]
fn fixture_runs_deterministically_and_replays() {
    let s = fixture();
    let (world, log) = run(&s, 7, 3).unwrap();
    let (again, log2) = run(&s, 7, 3).unwrap();
    assert_eq!(log.hash(), log2.hash());
    assert_eq!(world.state_hash(), again.state_hash());
    assert_ne!(log.hash(), run(&s, 7, 4).unwrap().1.hash());

    // The 40% crash at 1 h gets the borrower liquidated, so replay covers liquidators.
    assert!(world.liquidators()[0].liquidations > 0);

    let (fresh, _) = World::new(&s).unwrap();
    assert_eq!(replay(fresh, &log).state_hash(), world.state_hash());

    // 24 h of 12 s ticks for each of the 2 assets, at least.
    assert!(log.entries().len() > 2 * 86_400_000 / 12_000);
    // The lender's withdrawal ran (cash: 10M - 200k USDC, so 5M is paid).
    assert_eq!(
        world.withdrawals()[0].outcome,
        Some(Ok(U256::from(5_000_000_000_000u64)))
    );
}

#[test]
fn positions_open_at_t0() {
    let (world, _) = World::new(&fixture()).unwrap();
    let b = world.account("borrower-1").unwrap();
    let hf = world
        .pool()
        .health_factor(0, b, &world.pool_prices())
        .unwrap();
    // 100 WETH * $3000 * 0.825 / $200k debt = 1.2375.
    assert_eq!(hf, U256::from(1_237_500_000_000_000_000u64));
    // Liquidators follow the positions.
    assert_eq!(world.account("bot-1"), Some(2));
}

#[test]
fn withdrawals_are_all_or_nothing() {
    let mut s = flat();
    s.withdrawals = vec![
        // More than the reserve's cash (10M - 200k borrowed): fails whole.
        withdrawal(1_000, "lender", "USDC", "10000000000000"),
        // All of the borrower's collateral: health factor check fails.
        withdrawal(2_000, "borrower-1", "WETH", &U256::MAX.to_string()),
        // Fits: paid.
        withdrawal(3_000, "lender", "USDC", "9800000000000"),
    ];
    s.horizon_ms = 2_500;
    let (mid, _) = run(&s, 1, 0).unwrap();
    let (start, _) = World::new(&s).unwrap();
    // The failures left the pool unchanged.
    assert_eq!(mid.pool().reserves(), start.pool().reserves());
    let w = mid.withdrawals();
    assert!(matches!(w[0].outcome, Some(Err(_))));
    assert_eq!(
        w[1].outcome,
        Some(Err(PoolError::HealthFactorLowerThanLiquidationThreshold))
    );
    assert_eq!(w[2].outcome, None);

    s.horizon_ms = 3_000;
    let (end, _) = run(&s, 1, 0).unwrap();
    assert_eq!(
        end.withdrawals()[2].outcome,
        Some(Ok(U256::from(9_800_000_000_000u64)))
    );
}

#[test]
fn shock_reaches_chain_after_latency() {
    let mut s = flat();
    s.assets[WETH].price_process.as_mut().unwrap().shocks = vec![PriceShock {
        at_ms: HOUR,
        multiplier: "600000000000000000".into(),
    }];
    let latency = s.assets[WETH].oracle.as_ref().unwrap().latency_ms;
    let crashed = U256::from(1_800u64) * U256::from(10u64).pow(U256::from(18));

    s.horizon_ms = HOUR + latency - 1;
    let (w, _) = run(&s, 1, 0).unwrap();
    assert_eq!(w.true_price(WETH), crashed);
    assert_eq!(
        w.on_chain(WETH).price(),
        crashed * U256::from(5) / U256::from(3)
    );

    s.horizon_ms = HOUR + latency;
    let (w, _) = run(&s, 1, 0).unwrap();
    assert_eq!(w.on_chain(WETH).price(), crashed);
    assert_eq!(w.on_chain(WETH).current().published_at, HOUR);
    assert_eq!(w.pool_prices()[WETH], U256::from(180_000_000_000u64));
}

#[test]
fn bridged_oracle_update_waits_for_the_halt() {
    let mut s = flat();
    s.bridge = fixture().bridge;
    s.bridge.as_mut().unwrap().drop_probability = "0".into();
    s.assets[WETH].oracle.as_mut().unwrap().via_bridge = true;
    s.assets[WETH].price_process.as_mut().unwrap().shocks = vec![PriceShock {
        at_ms: HOUR + 60_000,
        multiplier: "600000000000000000".into(),
    }];
    // Published inside the [1h, 2h) halt: leaves at 2h, arrives after the 20 min delay.
    let arrive = 2 * HOUR + 1_200_000;
    s.horizon_ms = arrive - 1;
    assert_eq!(run(&s, 1, 0).unwrap().0.on_chain(WETH).current().seq, 0);
    s.horizon_ms = arrive;
    let (w, _) = run(&s, 1, 0).unwrap();
    assert_eq!(w.on_chain(WETH).current().published_at, HOUR + 60_000);
    assert_eq!(w.on_chain(WETH).arrived_at(), arrive);
}

#[test]
fn heartbeat_on_a_tick_publishes_that_ticks_price() {
    let mut s = flat();
    // Drift moves the price every tick; deviation off, so only heartbeats publish.
    let a = &mut s.assets[WETH];
    a.price_process
        .as_mut()
        .unwrap()
        .gbm
        .as_mut()
        .unwrap()
        .drift = "1000000000000000000".into();
    a.oracle = Some(Oracle {
        heartbeat_ms: 60_000,
        deviation_threshold_bps: 0,
        latency_ms: 0,
        via_bridge: false,
    });
    s.horizon_ms = 120_000;
    let (w, _) = run(&s, 1, 0).unwrap();
    let c = w.on_chain(WETH).current();
    assert_eq!((c.seq, c.published_at), (2, 120_000));
    assert_eq!(c.price, w.true_price(WETH));
    assert_ne!(c.price, w.on_chain(USDC).price());
}

#[test]
fn to_base_floors_and_never_returns_zero() {
    assert_eq!(
        to_base(U256::from(3_000_000_000_000_000_000_000u128)),
        U256::from(300_000_000_000u64)
    );
    assert_eq!(to_base(U256::from(19_999_999_999u64)), U256::ONE);
    assert_eq!(to_base(U256::ONE), U256::ONE);
}

#[test]
fn invalid_scenarios_are_rejected() {
    let check = |f: &dyn Fn(&mut Scenario), field: &str| {
        let mut s = flat();
        f(&mut s);
        let err = World::new(&s)
            .err()
            .unwrap_or_else(|| panic!("{field} accepted"));
        assert_eq!(err.field, field, "{err}");
    };
    check(
        &|s| s.assets[0].initial_price = "9999999999".into(),
        "initial_price",
    );
    check(&|s| s.assets[1].symbol = "WETH".into(), "assets.symbol");
    check(&|s| s.assets[0].oracle = None, "oracle");
    check(&|s| s.assets[0].reserve = None, "reserve");
    check(&|s| s.assets[0].decimals = 256, "decimals");
    check(
        &|s| s.assets[0].reserve.as_mut().unwrap().ltv_bps = 9000,
        "assets.reserve",
    );
    check(
        &|s| s.positions[1].account = "lender".into(),
        "positions.account",
    );
    // Beyond the 80% LTV: 100 WETH at $3000 backs at most $240k.
    check(
        &|s| s.positions[1].borrows[0].amount = "240000000001".into(),
        "positions.borrows",
    );
    check(
        &|s| s.positions[1].borrows[0].asset = "DAI".into(),
        "positions.borrows.asset",
    );
    check(
        &|s| s.positions[0].supplies[0].amount = "1.5".into(),
        "positions.supplies.amount",
    );
    check(
        &|s| s.assets[0].oracle.as_mut().unwrap().via_bridge = true,
        "oracle.via_bridge",
    );
    check(
        &|s| s.withdrawals = vec![withdrawal(0, "bot-1", "USDC", "1")],
        "withdrawals.account",
    );
    check(
        &|s| s.withdrawals = vec![withdrawal(0, "lender", "DAI", "1")],
        "withdrawals.asset",
    );
    check(
        &|s| s.withdrawals = vec![withdrawal(0, "lender", "USDC", "0")],
        "withdrawals.amount",
    );
    // 1 ms over the fixture's 24 h horizon: 86.4M steps, above MAX_STEPS.
    check(
        &|s| s.assets[0].price_process.as_mut().unwrap().tick_interval_ms = 1,
        "tick_interval_ms",
    );
    check(
        &|s| s.assets[1].oracle.as_mut().unwrap().heartbeat_ms = 1,
        "oracle.heartbeat_ms",
    );
}

#[test]
fn step_limit_is_inclusive() {
    let mut s = flat();
    s.horizon_ms = lensym_sim::MAX_STEPS * 100;
    s.snapshot_interval_ms = s.horizon_ms;
    for a in &mut s.assets {
        a.price_process.as_mut().unwrap().tick_interval_ms = 100;
        a.oracle.as_mut().unwrap().heartbeat_ms = 100;
    }
    assert!(World::new(&s).is_ok());
    s.horizon_ms += 100;
    s.snapshot_interval_ms = s.horizon_ms;
    assert_eq!(World::new(&s).err().unwrap().field, "tick_interval_ms");
}
