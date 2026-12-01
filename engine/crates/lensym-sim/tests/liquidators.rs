use lensym_aave::{Protocol, U256};
use lensym_proto::v1::{Bridge, Liquidator, PriceShock, Scenario, TokenAmount, Withdrawal};
use lensym_sim::{World, run};

const FIXTURE: &str = include_str!("../../lensym-proto/tests/fixtures/scenario.json");
const HOUR: u64 = 3_600_000;
const WETH: usize = 0;
const USDC: usize = 1;
/// Oracle latency (24 s) + reaction delay (12 s) of the fixture.
const REACT: u64 = 36_000;
const BORROWER: u32 = 1;

fn usdc(x: u64) -> TokenAmount {
    TokenAmount {
        asset: "USDC".into(),
        amount: (x * 1_000_000).to_string(),
    }
}

/// Flat prices; WETH x `multiplier` at 1 h; one liquidator with `capital` USDC.
fn crash(multiplier: &str, capital: u64) -> Scenario {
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
        multiplier: multiplier.into(),
    }];
    s.bridge = None;
    s.withdrawals.clear();
    s.liquidators = vec![Liquidator {
        name: "bot".into(),
        reaction_delay_ms: 12_000,
        capital: if capital == 0 {
            vec![]
        } else {
            vec![usdc(capital)]
        },
        gas_cost_usd: "5000000000000000000".into(),
        bridged_capital: vec![],
    }];
    s
}

fn at(mut s: Scenario, horizon_ms: u64) -> World {
    s.horizon_ms = horizon_ms;
    run(&s, 1, 0).unwrap().0
}

fn collateral(w: &World, reserve: usize) -> U256 {
    w.pool().user(BORROWER).unwrap()[reserve].scaled_a_token
}

#[test]
fn crash_is_liquidated_after_latency_and_reaction() {
    let s = crash("600000000000000000", 1_000_000);
    let before = at(s.clone(), HOUR + REACT - 1);
    assert_eq!(before.liquidators()[0].liquidations, 0);

    let w = at(s, HOUR + REACT);
    let l = &w.liquidators()[0];
    assert_eq!(l.liquidations, 1);
    // WETH at $1800: 100 WETH cover less than 200k * 1.05, so all collateral is seized
    // and the rest of the debt becomes deficit.
    assert!(collateral(&w, WETH).is_zero());
    assert!(!w.pool().reserves()[USDC].data.deficit.is_zero());
    // USDC is $1 flat, so the wallet's gain is the PnL plus gas, to the USDC wei.
    let gain = (l.wallet[USDC] - U256::from(1_000_000_000_000u64)) * U256::from(10u64.pow(12));
    let want = l.pnl_usd + U256::from(5_000_000_000_000_000_000u64);
    assert!(
        gain.abs_diff(want) < U256::from(10u64.pow(12)),
        "{gain} vs {want}"
    );
    assert!(l.pnl_usd > U256::ZERO);
}

#[test]
fn unprofitable_liquidation_is_skipped() {
    let mut s = crash("600000000000000000", 1_000_000);
    // $1M gas dwarfs the ~$7k bonus.
    s.liquidators[0].gas_cost_usd = "1000000000000000000000000".into();
    let w = at(s, 2 * HOUR);
    assert_eq!(w.liquidators()[0].liquidations, 0);
    assert!(!collateral(&w, WETH).is_zero());
}

#[test]
fn small_wallet_liquidates_repeatedly_after_each_reaction_delay() {
    // WETH at $2100: HF 0.866; 10k USDC per liquidation leaves HF < 1.
    let s = crash("700000000000000000", 10_000);
    assert_eq!(at(s.clone(), HOUR + REACT).liquidators()[0].liquidations, 1);
    let w = at(s, HOUR + REACT + 12_000);
    assert_eq!(w.liquidators()[0].liquidations, 2);
    let prices = w.pool_prices();
    let hf = w
        .pool()
        .health_factor(HOUR + REACT + 12_000, BORROWER, &prices)
        .unwrap();
    assert!(hf < U256::from(10u64.pow(18)));
}

#[test]
fn bridged_capital_arrives_and_is_used() {
    let mut s = crash("600000000000000000", 0);
    s.liquidators[0].bridged_capital = vec![usdc(1_000_000)];
    s.bridge = Some(Bridge {
        delay_ms: 2 * HOUR,
        drop_probability: "0".into(),
        halts: vec![],
    });
    // The attempt at 1 h + 36 s finds an empty wallet; arrival at 2 h triggers a new one.
    let before = at(s.clone(), 2 * HOUR + 12_000 - 1);
    assert_eq!(
        before.liquidators()[0].wallet[USDC],
        U256::from(1_000_000_000_000u64)
    );
    assert_eq!(before.liquidators()[0].liquidations, 0);
    assert_eq!(
        at(s.clone(), 2 * HOUR + 12_000).liquidators()[0].liquidations,
        1
    );

    s.bridge.as_mut().unwrap().drop_probability = "1000000000000000000".into();
    let lost = at(s, 3 * HOUR);
    assert!(lost.liquidators()[0].wallet[USDC].is_zero());
    assert_eq!(lost.liquidators()[0].liquidations, 0);
}

#[test]
fn picks_the_most_profitable_pair() {
    // Both pairs profitable; the liquidator must seize the one with the bigger edge. WETH
    // (tried first) nets its 5% bonus less the 10% fee share and a tiny impact; USDC
    // (tried last) nets its own bonus with no sale. Both orders are checked, so neither
    // "first" nor "last" passes.
    for (usdc_bonus, seized) in [(10_800, USDC), (10_100, WETH)] {
        // 10k USDC wallet: both pairs repay the same 10k.
        let mut s = crash("600000000000000000", 10_000);
        s.positions[1].supplies.push(usdc(50_000));
        s.assets[USDC]
            .reserve
            .as_mut()
            .unwrap()
            .liquidation_bonus_bps = usdc_bonus;
        let start = at(s.clone(), 0);
        let w = at(s, HOUR + REACT);
        assert_eq!(w.liquidators()[0].liquidations, 1, "bonus {usdc_bonus}");
        let kept = if seized == WETH { USDC } else { WETH };
        assert!(
            collateral(&w, seized) < collateral(&start, seized),
            "bonus {usdc_bonus}"
        );
        assert_eq!(
            collateral(&w, kept),
            collateral(&start, kept),
            "bonus {usdc_bonus}"
        );
    }
}

#[test]
fn unsellable_collateral_is_skipped() {
    let mut s = crash("600000000000000000", 1_000_000);
    // The borrower also posts 50k USDC; WETH is nearly unsellable.
    s.positions[1].supplies.push(usdc(50_000));
    s.assets[WETH].liquidity.as_mut().unwrap().depth_usd = "1000000000000000000".into();
    let start = at(s.clone(), 0);
    let w = at(s, HOUR + REACT);
    assert_eq!(w.liquidators()[0].liquidations, 1);
    assert_eq!(collateral(&w, WETH), collateral(&start, WETH));
    assert!(collateral(&w, USDC) < collateral(&start, USDC));
}

#[test]
fn invalid_liquidator_scenarios_are_rejected() {
    let check = |f: &dyn Fn(&mut Scenario), field: &str| {
        let mut s = crash("600000000000000000", 1);
        f(&mut s);
        let err = World::new(&s)
            .err()
            .unwrap_or_else(|| panic!("{field} accepted"));
        assert_eq!(err.field, field, "{err}");
    };
    check(&|s| s.assets[0].liquidity = None, "liquidity");
    check(
        &|s| s.liquidators[0].name = "lender".into(),
        "liquidators.name",
    );
    check(
        &|s| s.liquidators[0].capital[0].asset = "DAI".into(),
        "liquidators.capital",
    );
    check(
        &|s| s.liquidators[0].gas_cost_usd = "-1".into(),
        "liquidators.gas_cost_usd",
    );
    check(
        &|s| {
            s.withdrawals = vec![Withdrawal {
                at_ms: 0,
                account: "bot".into(),
                asset: "USDC".into(),
                amount: "1".into(),
            }]
        },
        "withdrawals.account",
    );
}
