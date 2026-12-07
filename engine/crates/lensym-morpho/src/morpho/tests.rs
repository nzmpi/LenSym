// SPDX-License-Identifier: GPL-2.0-or-later

//! The [`Protocol`] wrappers. Morpho's own behaviour is checked against the real contract by
//! `tests/market_scenarios.rs`.

use super::*;

const DAY_MS: u64 = 86_400_000;
const FEE_RECIPIENT: AccountId = 9;
const ALICE: AccountId = 0;
const BOB: AccountId = 1;

/// Whole tokens of 18 decimals.
fn e(x: u64) -> U256 {
    n(x) * WAD
}

fn n(x: u64) -> U256 {
    U256::from(x)
}

/// Loan asset 0, collateral asset 1, LLTV 86%; Alice lends 1000, Bob posts 1000 and borrows 800.
fn setup() -> (Morpho, [U256; 2]) {
    let mut m = Morpho::new(FEE_RECIPIENT);
    let params = MarketParams {
        loan_token: 0,
        collateral_token: 1,
        irm: Irm::AdaptiveCurve,
        lltv: uint!(860_000_000_000_000_000_U256),
        loan_decimals: 18,
        collateral_decimals: 18,
    };
    assert_eq!(m.create_market(0, params), Ok(0));
    let prices = [n(100_000_000), n(100_000_000)];
    Protocol::supply(&mut m, 0, ALICE, 0, e(1000)).unwrap();
    Protocol::supply_collateral(&mut m, 0, BOB, 0, e(1000)).unwrap();
    Protocol::borrow(&mut m, 0, BOB, 0, e(800), &prices).unwrap();
    (m, prices)
}

#[test]
fn views() {
    let (m, prices) = setup();
    let p = Protocol::position(&m, 0, BOB, 0);
    assert_eq!((p.supplied, p.collateral, p.debt), (e(0), e(1000), e(800)));
    assert_eq!(Protocol::position(&m, 0, ALICE, 0).supplied, e(1000));
    let s = m.market_state(0, 0);
    assert_eq!((s.supplied, s.debt, s.cash), (e(1000), e(800), e(200)));
    assert_eq!(
        m.market_assets(0),
        MarketAssets {
            loan: 0,
            collateral: 1
        }
    );
    // 860 / 800.
    let hf = uint!(1_075_000_000_000_000_000_U256);
    assert_eq!(m.health_factor(0, BOB, &prices), Ok(hf));
    assert_eq!(m.health_factor(0, ALICE, &prices), Ok(U256::MAX));
    assert_eq!(m.liquidation_pairs(BOB), vec![(0, 0)]);
    assert!(m.liquidation_pairs(ALICE).is_empty());
}

#[test]
fn failed_call_changes_nothing() {
    let (mut m, prices) = setup();
    let before = m.clone();
    // 860 is the most Bob can borrow.
    assert_eq!(
        Protocol::borrow(&mut m, 0, BOB, 0, e(61), &prices),
        Err(Error::InsufficientCollateral)
    );
    assert_eq!(
        Protocol::supply(&mut m, 0, BOB, 1, n(1)),
        Err(Error::UnknownReserve)
    );
    assert_eq!(
        Protocol::borrow(&mut m, 0, BOB, 1, e(1), &prices),
        Err(Error::UnknownReserve)
    );
    assert_eq!(
        m.withdraw_collateral(0, 1, e(1), BOB, prices[1]),
        Err(Error::UnknownReserve)
    );
    assert_eq!(
        Protocol::liquidate(&mut m, 0, 2, BOB, 1, 1, e(1), &prices),
        Err(Error::UnknownReserve)
    );
    assert_eq!(m, before);
}

/// The views at a later time match a real accrual to it, the fee recipient's shares included.
#[test]
fn views_accrue_like_accrual() {
    let (mut m, _) = setup();
    m.set_fee(0, 0, uint!(100_000_000_000_000_000_U256))
        .unwrap();
    let t = 30 * DAY_MS;
    let (debt, state, fees) = (
        Protocol::position(&m, t, BOB, 0).debt,
        m.market_state(t, 0),
        Protocol::position(&m, t, FEE_RECIPIENT, 0).supplied,
    );
    assert!(debt > e(800) && !fees.is_zero());
    let mut hashed = Vec::new();
    m.hash_state(10, &mut |x| hashed.push(x));
    m.accrue_interest(block_timestamp(t), 0).unwrap();
    assert_eq!(Protocol::position(&m, t, BOB, 0).debt, debt);
    assert_eq!(m.market_state(t, 0), state);
    assert_eq!(Protocol::position(&m, t, FEE_RECIPIENT, 0).supplied, fees);
    let mut after = Vec::new();
    m.hash_state(10, &mut |x| after.push(x));
    assert_eq!(hashed.len(), after.len());
    assert_ne!(hashed, after);
}

#[test]
fn repay_and_withdraw_all() {
    let (mut m, prices) = setup();
    let t = DAY_MS;
    let debt = Protocol::position(&m, t, BOB, 0).debt;
    let shares = U256::from(m.position(0, BOB).borrow_shares);
    assert_eq!(
        m.repay(block_timestamp(t), 0, U256::ZERO, shares, BOB)
            .map(|r| r.0),
        Ok(debt)
    );
    assert_eq!(m.position(0, BOB).borrow_shares, 0);
    let supplied = Protocol::position(&m, t, ALICE, 0).supplied;
    assert!(supplied > e(1000));
    assert_eq!(
        Protocol::withdraw(&mut m, t, ALICE, 0, U256::MAX, &prices),
        Ok(supplied)
    );
    assert_eq!(
        m.withdraw_collateral(block_timestamp(t), 0, e(1000), BOB, prices[1]),
        Ok(())
    );
    assert_eq!(m.position(0, BOB), Position::default());
}

#[test]
fn liquidate_repays_debt_to_cover() {
    let (mut m, _) = setup();
    // Collateral at 0.9: max borrow 774 < 800.
    let prices = [n(100_000_000), n(90_000_000)];
    assert!(m.health_factor(0, BOB, &prices).unwrap() < WAD);
    assert_eq!(
        Protocol::liquidate(&mut m, 0, 2, BOB, 0, 1, U256::MAX, &prices),
        Err(Error::InconsistentInput)
    );
    let l = Protocol::liquidate(&mut m, 0, 2, BOB, 0, 0, e(100), &prices).unwrap();
    assert_eq!(l.debt_repaid, e(100));
    assert!(!l.bad_debt && l.protocol_fee.is_zero());
    let l2 = Protocol::liquidate(&mut m, 0, 2, BOB, 0, 0, U256::MAX, &prices);
    let p = Protocol::position(&m, 0, BOB, 0);
    assert_eq!(p.debt, e(0));
    assert_eq!(
        e(1000) - p.collateral,
        l.collateral_received + l2.unwrap().collateral_received
    );
}

#[test]
fn liquidate_seizes_all_collateral_and_writes_off_bad_debt() {
    let (mut m, _) = setup();
    let prices = [n(100_000_000), n(50_000_000)];
    let l = Protocol::liquidate(&mut m, 0, 2, BOB, 0, 0, U256::MAX, &prices).unwrap();
    assert_eq!(l.collateral_received, e(1000));
    assert!(l.bad_debt && l.debt_repaid < e(800));
    assert_eq!(m.position(0, BOB), Position::default());
    let s = m.market_state(0, 0);
    // The deficit is the socialised debt: the debt not repaid, taken from the suppliers.
    assert_eq!(s.deficit, e(800) - l.debt_repaid);
    assert_eq!(s.supplied, e(1000) - s.deficit);
    assert_eq!(m.bad_debt(0), s.deficit);
}

/// Hand-computed: the price of one collateral unit in loan units, times 1e36.
#[test]
fn oracle_price_adjusts_for_decimals() {
    let p = |c: u64, l: u64, dc: u8, dl: u8| oracle_price(n(c), n(l), dc, dl);
    let ten = |e: u64| n(10).pow(n(e));
    // `digits` threes.
    let threes = |digits: u64| (ten(digits) - n(1)) / n(3);
    // Equal decimals: 2 USD / 1 USD.
    assert_eq!(p(200_000_000, 100_000_000, 18, 18), Some(n(2) * ten(36)));
    // WETH (18) at 3000 USD in USDC (6) at 1 USD: 1 wei = 3e-9 USDC units.
    assert_eq!(p(300_000_000_000, 100_000_000, 18, 6), Some(n(3) * ten(27)));
    // USDC (6) at 1 USD in WETH (18) at 3000 USD: 1e48 / 3000 = 333...3.33, rounded down.
    assert_eq!(p(100_000_000, 300_000_000_000, 6, 18), Some(threes(45)));
    // 1e36 / 3, rounded down.
    assert_eq!(p(100_000_000, 300_000_000, 18, 18), Some(threes(36)));
    // Negative exponent (36 + 0 - 40 = -4): 12345678900000000 / (3e8 * 1e4) = 4115.2...
    assert_eq!(p(12_345_678_900_000_000, 300_000_000, 40, 0), Some(n(4115)));
    // The divisor overflows: the price is below one unit.
    assert_eq!(
        oracle_price(n(1), U256::MAX / n(2), 77, 0),
        Some(U256::ZERO)
    );
    // 10^113 overflows; a zero loan price divides by zero.
    assert_eq!(p(1, 1, 0, 77), None);
    assert_eq!(p(1, 0, 18, 18), None);
    assert_eq!(p(1, 0, 77, 0), None);
}

/// The decimals reach the market's price: 1 WETH (18) at 3000 USD backs 2580 USDC (6) at 86%.
#[test]
fn borrow_uses_decimals_adjusted_price() {
    let mut m = Morpho::new(FEE_RECIPIENT);
    let params = MarketParams {
        loan_token: 0,
        collateral_token: 1,
        irm: Irm::None,
        lltv: uint!(860_000_000_000_000_000_U256),
        loan_decimals: 6,
        collateral_decimals: 18,
    };
    m.create_market(0, params).unwrap();
    let prices = [n(100_000_000), n(300_000_000_000)];
    let usdc = |x: u64| n(x) * n(1_000_000);
    Protocol::supply(&mut m, 0, ALICE, 0, usdc(10_000)).unwrap();
    Protocol::supply_collateral(&mut m, 0, BOB, 0, e(1)).unwrap();
    assert_eq!(
        Protocol::borrow(&mut m, 0, BOB, 0, usdc(2580) + n(1), &prices),
        Err(Error::InsufficientCollateral)
    );
    Protocol::borrow(&mut m, 0, BOB, 0, usdc(2580), &prices).unwrap();
    assert_eq!(m.health_factor(0, BOB, &prices), Ok(WAD));
}

/// Hand-computed AdaptiveCurve rate at 80% utilisation and the initial rate at target:
/// 1268391679 * (1 + 0.75 * (0.8 - 0.9) / 0.9) = 1162692372 per second (rounded towards 0),
/// times 31536000 s and 1e9.
#[test]
fn market_state_rates_and_treasury() {
    let (mut m, _) = setup();
    let apr = uint!(36_666_666_643_392_000_000_000_000_U256);
    let s = m.market_state(0, 0);
    assert_eq!(s.variable_borrow_rate, apr);
    assert_eq!(s.liquidity_rate, apr * n(8) / n(10));
    assert_eq!(
        (s.deficit, s.treasury_accrued, s.treasury_fees),
        (e(0), e(0), e(0))
    );
    m.set_fee(0, 0, uint!(100_000_000_000_000_000_U256))
        .unwrap();
    let s = m.market_state(0, 0);
    assert_eq!(s.liquidity_rate, apr * n(8) / n(10) * n(9) / n(10));
    // The treasury is the fee recipient's supply, its pending fee shares included.
    let t = 30 * DAY_MS;
    let fees = Protocol::position(&m, t, FEE_RECIPIENT, 0).supplied;
    assert!(!fees.is_zero());
    assert_eq!(m.market_state(t, 0).treasury_accrued, fees);
    // Irm::None: no rate.
    let mut none = Morpho::new(FEE_RECIPIENT);
    let mut params = m.params(0);
    params.irm = Irm::None;
    none.create_market(0, params).unwrap();
    Protocol::supply(&mut none, 0, ALICE, 0, e(1)).unwrap();
    let s = none.market_state(t, 0);
    assert_eq!((s.variable_borrow_rate, s.liquidity_rate), (e(0), e(0)));
}
