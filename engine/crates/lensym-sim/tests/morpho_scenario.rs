//! Morpho scenario validation. A valid one is refused as not runnable until the Morpho World.

use lensym_proto::v1::{MarketAmount, MorphoIrm, Scenario, TokenAmount, Withdrawal};
use lensym_sim::World;

const FIXTURE: &str = include_str!("../../lensym-proto/tests/fixtures/scenario.json");
const MORPHO: &str = include_str!("../../lensym-proto/tests/fixtures/morpho_scenario.json");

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
    World::new(s).err().expect("rejected").to_string()
}

#[test]
fn valid_morpho_scenario_is_not_runnable_yet() {
    assert_eq!(
        error(&morpho()),
        "morpho_markets: Morpho scenarios are not runnable yet"
    );
    let mut s = morpho();
    s.morpho_markets[1].irm = MorphoIrm::AdaptiveCurve as i32;
    s.morpho_markets[1].lltv = "0".into();
    s.morpho_markets[1].fee = "250000000000000000".into();
    assert_eq!(
        error(&s),
        "morpho_markets: Morpho scenarios are not runnable yet"
    );
}

#[test]
fn invalid_morpho_scenarios_are_rejected() {
    let check = |f: &dyn Fn(&mut Scenario), field: &str| {
        let mut s = morpho();
        f(&mut s);
        let err = World::new(&s)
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
}
