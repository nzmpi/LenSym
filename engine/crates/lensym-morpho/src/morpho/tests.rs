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
        Protocol::withdraw_collateral(&mut m, 0, BOB, 1, e(1), &prices),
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
    Protocol::accrue(&mut m, t).unwrap();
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
    assert_eq!(Protocol::repay(&mut m, t, BOB, 0, U256::MAX), Ok(debt));
    assert_eq!(m.position(0, BOB).borrow_shares, 0);
    let supplied = Protocol::position(&m, t, ALICE, 0).supplied;
    assert!(supplied > e(1000));
    assert_eq!(
        Protocol::withdraw(&mut m, t, ALICE, 0, U256::MAX, &prices),
        Ok(supplied)
    );
    assert_eq!(
        Protocol::withdraw_collateral(&mut m, t, BOB, 0, U256::MAX, &prices),
        Ok(e(1000))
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
    assert!(m.market_state(0, 0).supplied < e(1000));
}
