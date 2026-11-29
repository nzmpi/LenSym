//! Expected values are the v3.7.0 formulas evaluated by hand (or, where noted, step by step in
//! Python integers with the same roundings: rayMul/rayDiv/percentMul half up, the *Floor/*Ceil
//! variants as named). All operations at t = 0 run at indexes of exactly one ray.

use super::*;
use crate::rates::{CalculateInterestRatesParams, calculate_interest_rates};

fn u(x: u128) -> U256 {
    U256::from(x)
}

const E8: u128 = 100_000_000;
const E18: u128 = 1_000_000_000_000_000_000;
const USDC: u128 = 1_000_000;
const YEAR_MS: u64 = 31_536_000_000;

const WETH_ID: ReserveId = 0;
const USDC_ID: ReserveId = 1;
const LENDER: AccountId = 1;
const BORROWER: AccountId = 2;
const LIQUIDATOR: AccountId = 3;

fn weth() -> ReserveConfig {
    ReserveConfig {
        decimals: 18,
        ltv: 8000,
        liquidation_threshold: 8250,
        liquidation_bonus: 10500,
        reserve_factor: 1000,
        liquidation_protocol_fee: 1000,
        rate_strategy: InterestRateData {
            optimal_usage_ratio: 8000,
            base_variable_borrow_rate: 0,
            variable_rate_slope1: 400,
            variable_rate_slope2: 6000,
        },
    }
}

fn usdc() -> ReserveConfig {
    ReserveConfig {
        decimals: 6,
        ltv: 7500,
        liquidation_threshold: 7800,
        liquidation_bonus: 10450,
        reserve_factor: 1000,
        liquidation_protocol_fee: 1000,
        rate_strategy: InterestRateData {
            optimal_usage_ratio: 9000,
            base_variable_borrow_rate: 0,
            variable_rate_slope1: 600,
            variable_rate_slope2: 6000,
        },
    }
}

fn prices(weth_usd: u128) -> [U256; 2] {
    [u(weth_usd * E8), u(E8)]
}

/// Lender supplies 100_000 USDC; borrower supplies `collateral` wei of WETH and borrows `debt` USDC
/// units, all at t = 0 with WETH at $3000.
fn pool_with_position(collateral: u128, debt: u128) -> AavePool {
    let mut p = AavePool::new(vec![weth(), usdc()]).unwrap();
    p.supply(0, LENDER, USDC_ID, u(100_000 * USDC)).unwrap();
    p.supply(0, BORROWER, WETH_ID, u(collateral)).unwrap();
    p.borrow(0, BORROWER, USDC_ID, u(debt), &prices(3000))
        .unwrap();
    p
}

#[test]
fn supply_and_borrow_set_balances_and_rates() {
    let p = pool_with_position(10 * E18, 20_000 * USDC);
    let usdc = &p.reserves()[USDC_ID].data;
    assert_eq!(usdc.scaled_a_token_supply, u(100_000 * USDC));
    assert_eq!(usdc.scaled_variable_debt, u(20_000 * USDC));
    assert_eq!(usdc.virtual_underlying_balance, u(80_000 * USDC));
    // usage = 20_000 / 100_000 = 0.2; variable = 6% * 0.2 / 0.9: rayMul(6e25, 2e26) = 1.2e25,
    // rayDiv(1.2e25, 9e26) = 13_333_333_333_333_333_333_333_333 (half up of ...333.33);
    // liquidity = rayMul(that, 0.2e27).percentMul(9000) = 0.24% = 2.4e24.
    assert_eq!(
        usdc.current_variable_borrow_rate,
        u(13_333_333_333_333_333_333_333_333)
    );
    assert_eq!(
        usdc.current_liquidity_rate,
        u(2_400_000_000_000_000_000_000_000)
    );
    let b = p.user(BORROWER).unwrap();
    assert!(b[WETH_ID].collateral);
    assert_eq!(b[WETH_ID].scaled_a_token, u(10 * E18));
    assert_eq!(b[USDC_ID].scaled_debt, u(20_000 * USDC));
    // The lender's USDC is collateral too (LTV 75% != 0) though it borrows nothing.
    assert!(p.user(LENDER).unwrap()[USDC_ID].collateral);
}

#[test]
fn accrue_one_year() {
    let mut p = pool_with_position(10 * E18, 20_000 * USDC);
    p.accrue(YEAR_MS).unwrap();
    let usdc = &p.reserves()[USDC_ID].data;
    // Python: variable index = calculateCompoundedInterest(13_333..333e0, 0, YEAR).rayMul(RAY).
    assert_eq!(
        usdc.variable_borrow_index,
        u(1_013_422_617_283_950_617_283_950_617)
    );
    // Linear: RAY + 2.4e24 = 1.0024e27.
    assert_eq!(
        usdc.liquidity_index,
        u(1_002_400_000_000_000_000_000_000_000)
    );
    // Debt accrued = floor(2e10 * (index - RAY) / RAY) = 268_452_345; 10% half up = 26_845_235;
    // scaled at 1.0024: floor(26_845_235e27 / 1.0024e27) = 26_780_960.
    assert_eq!(usdc.accrued_to_treasury, u(26_780_960));
    // Rates refreshed on the grown debt (Python, same strategy maths).
    assert_eq!(
        usdc.current_variable_borrow_rate,
        u(13_476_124_591_384_545_274_329_630)
    );
    assert_eq!(
        usdc.current_liquidity_rate,
        u(2_451_680_109_034_010_244_044_648)
    );
    assert_eq!(usdc.last_update_timestamp, 31_536_000);

    // Debt = ceil(2e10 * index / RAY) = 20_268_452_346: 30_000e8 collateral (WETH earns nothing,
    // nobody borrows it), 20_268.452346e8 debt; HF = (30_000e8 * 8250).wadDiv(2_026_845_234_600) / 1e4.
    let d = p.account_data(YEAR_MS, BORROWER, &prices(3000)).unwrap();
    assert_eq!(d.total_collateral_base, u(30_000 * E8));
    assert_eq!(d.total_debt_base, u(2_026_845_234_600));
    assert_eq!(d.health_factor, u(1_221_109_514_308_054_115));
    // Repaying everything returns the accrued debt and clears it.
    assert_eq!(
        p.repay(YEAR_MS, BORROWER, USDC_ID, U256::MAX),
        Ok(u(20_268_452_346))
    );
    assert_eq!(p.user(BORROWER).unwrap()[USDC_ID].scaled_debt, U256::ZERO);
    assert_eq!(p.reserves()[USDC_ID].data.scaled_variable_debt, U256::ZERO);
    // The lender's balance = floor(1e11 * 1.0024) = 100_240 USDC; withdraw it all.
    assert_eq!(
        p.withdraw(YEAR_MS, LENDER, USDC_ID, U256::MAX, &prices(3000)),
        Ok(u(100_240 * USDC))
    );
}

#[test]
fn views_accrue_without_writing() {
    let p = pool_with_position(10 * E18, 20_000 * USDC);
    let mut accrued = p.clone();
    accrued.accrue(YEAR_MS).unwrap();
    assert_eq!(
        p.account_data(YEAR_MS, BORROWER, &prices(3000)),
        accrued.account_data(YEAR_MS, BORROWER, &prices(3000))
    );
    // Within the same second nothing accrues (block.timestamp granularity).
    assert_eq!(
        p.account_data(999, BORROWER, &prices(3000)),
        p.account_data(0, BORROWER, &prices(3000))
    );
}

#[test]
fn liquidation_with_close_factor_and_protocol_fee() {
    // 10 WETH, 24_000 USDC debt (the 80% LTV limit at $3000). WETH falls to $2800:
    // HF = (28_000e8 * 8250).wadDiv(24_000e8) / 1e4 = 0.9625 > 0.95, collateral and debt
    // >= $2000 and this is all the debt: 50% close factor, 12_000 USDC at most.
    let mut p = pool_with_position(10 * E18, 24_000 * USDC);
    let px = prices(2800);
    assert_eq!(
        p.health_factor(0, BORROWER, &px),
        Ok(u(962_500_000_000_000_000))
    );
    let l = p
        .liquidate(0, LIQUIDATOR, BORROWER, WETH_ID, USDC_ID, U256::MAX, &px)
        .unwrap();
    // base = 1e8 * 12_000e6 * 1e18 / (2800e8 * 1e6) = 4_285_714_285_714_285_714;
    // with bonus floor(* 1.05) = 4_499_999_999_999_999_999;
    // bonus part = that - floor(that / 1.05) = 214_285_714_285_714_286; fee = ceil(10%) = 21_428_571_428_571_429.
    assert_eq!(
        l,
        Liquidation {
            debt_repaid: u(12_000 * USDC),
            collateral_received: u(4_478_571_428_571_428_570),
            protocol_fee: u(21_428_571_428_571_429),
            bad_debt: false,
        }
    );
    let b = p.user(BORROWER).unwrap();
    assert_eq!(
        b[WETH_ID].scaled_a_token,
        u(10 * E18 - 4_499_999_999_999_999_999)
    );
    assert!(b[WETH_ID].collateral);
    assert_eq!(b[USDC_ID].scaled_debt, u(12_000 * USDC));
    let weth = &p.reserves()[WETH_ID];
    assert_eq!(weth.treasury_scaled, u(21_428_571_428_571_429));
    // Only the liquidator's part leaves the pool; the fee stays as treasury aTokens.
    assert_eq!(
        weth.data.virtual_underlying_balance,
        u(10 * E18 - 4_478_571_428_571_428_570)
    );
    assert_eq!(
        weth.data.scaled_a_token_supply,
        u(10 * E18 - 4_478_571_428_571_428_570)
    );
    let usdc = &p.reserves()[USDC_ID].data;
    assert_eq!(usdc.virtual_underlying_balance, u(88_000 * USDC));
    assert_eq!(usdc.deficit, U256::ZERO);
    // usage = 12_000 / 100_000 = 0.12: variable = 6% * 0.12 / 0.9 = 0.8%;
    // liquidity = 0.8% * 0.12 * 0.9 = 0.0864%.
    assert_eq!(
        usdc.current_variable_borrow_rate,
        u(8_000_000_000_000_000_000_000_000)
    );
    assert_eq!(
        usdc.current_liquidity_rate,
        u(864_000_000_000_000_000_000_000)
    );
    // floor(5_500_000_000_000_000_001 * 2800e8 / 1e18) = 15_400e8; HF = 15_400 * 0.825 / 12_000.
    assert_eq!(
        p.health_factor(0, BORROWER, &px),
        Ok(u(1_058_750_000_000_000_000))
    );
}

#[test]
fn liquidation_below_095_takes_the_whole_debt() {
    // HF = 25_000 * 0.825 / 24_000 = 0.859375 <= 0.95: close factor 100%.
    let mut p = pool_with_position(10 * E18, 24_000 * USDC);
    let l = p
        .liquidate(
            0,
            LIQUIDATOR,
            BORROWER,
            WETH_ID,
            USDC_ID,
            U256::MAX,
            &prices(2500),
        )
        .unwrap();
    // base = 24_000e6 * 1e8 * 1e18 / (2500e8 * 1e6) = 9.6e18; * 1.05 = 10.08e18 > 10e18 held,
    // so all 10 WETH go and debt = ceil((2500e8 * 10e18 * 1e6 / (1e8 * 1e18)) / 1.05)
    // = ceil(25_000e6 / 1.05) = 23_809_523_810; the remaining 190_476_190 becomes deficit.
    assert_eq!(l.debt_repaid, u(23_809_523_810));
    assert!(l.bad_debt);
    assert_eq!(p.reserves()[USDC_ID].data.deficit, u(190_476_190));
}

#[test]
fn bad_debt_becomes_deficit() {
    // 1 WETH, 2_400 USDC debt; WETH crashes to $2000: HF = 2000 * 0.825 / 2400 = 0.6875.
    let mut p = pool_with_position(E18, 2_400 * USDC);
    let px = prices(2000);
    let l = p
        .liquidate(0, LIQUIDATOR, BORROWER, WETH_ID, USDC_ID, U256::MAX, &px)
        .unwrap();
    // Covering 2_400 USDC needs 1.26 WETH, only 1 held: take it all;
    // debt = ceil(2_000e6 / 1.05) = 1_904_761_905;
    // bonus part = 1e18 - floor(1e18 / 1.05) = 47_619_047_619_047_620, fee = ceil(10%) = 4_761_904_761_904_762.
    assert_eq!(
        l,
        Liquidation {
            debt_repaid: u(1_904_761_905),
            collateral_received: u(995_238_095_238_095_238),
            protocol_fee: u(4_761_904_761_904_762),
            bad_debt: true,
        }
    );
    let b = p.user(BORROWER).unwrap();
    assert_eq!(b[WETH_ID].scaled_a_token, U256::ZERO);
    assert!(!b[WETH_ID].collateral);
    // All debt burnt; the unpaid 2_400e6 - 1_904_761_905 = 495_238_095 is the reserve deficit.
    assert_eq!(b[USDC_ID].scaled_debt, U256::ZERO);
    let usdc = &p.reserves()[USDC_ID].data;
    assert_eq!(usdc.deficit, u(495_238_095));
    assert_eq!(usdc.scaled_variable_debt, U256::ZERO);
    // 100_000 - 2_400 lent + 1_904.761905 repaid.
    assert_eq!(usdc.virtual_underlying_balance, u(99_504_761_905));
    // No debt left: liquidity rate 0, variable rate = base (0).
    assert_eq!(usdc.current_liquidity_rate, U256::ZERO);
    assert_eq!(p.health_factor(0, BORROWER, &px), Ok(U256::MAX));

    // The deficit enters the strategy as `unbacked`: a new borrow sees it in the supply usage.
    p.supply(0, 4, WETH_ID, u(10 * E18)).unwrap();
    p.borrow(0, 4, USDC_ID, u(10_000 * USDC), &px).unwrap();
    let usdc = &p.reserves()[USDC_ID];
    let expected = calculate_interest_rates(
        &CalculateInterestRatesParams {
            unbacked: u(495_238_095),
            total_debt: u(10_000 * USDC),
            reserve_factor: u(1000),
            virtual_underlying_balance: u(89_504_761_905),
            ..Default::default()
        },
        &usdc.config.rate_strategy,
    )
    .unwrap();
    assert_eq!(usdc.data.current_liquidity_rate, expected.0);
    let without_deficit = calculate_interest_rates(
        &CalculateInterestRatesParams {
            unbacked: U256::ZERO,
            total_debt: u(10_000 * USDC),
            reserve_factor: u(1000),
            virtual_underlying_balance: u(89_504_761_905),
            ..Default::default()
        },
        &usdc.config.rate_strategy,
    )
    .unwrap();
    assert!(expected.0 < without_deficit.0);
    assert_eq!(expected.1, without_deficit.1);
}

#[test]
fn liquidation_must_not_leave_dust() {
    // As in bad_debt_becomes_deficit, but covering 1_500 of 2_400 USDC leaves $900 < $1000.
    let mut p = pool_with_position(E18, 2_400 * USDC);
    let before = p.clone();
    assert_eq!(
        p.liquidate(
            0,
            LIQUIDATOR,
            BORROWER,
            WETH_ID,
            USDC_ID,
            u(1_500 * USDC),
            &prices(2000)
        ),
        Err(Error::MustNotLeaveDust)
    );
    assert_eq!(p, before);
}

#[test]
fn liquidation_validation() {
    let mut p = pool_with_position(10 * E18, 24_000 * USDC);
    let healthy = prices(3000);
    let low = prices(2800);
    assert_eq!(
        p.liquidate(
            0,
            LIQUIDATOR,
            BORROWER,
            WETH_ID,
            USDC_ID,
            U256::MAX,
            &healthy
        ),
        Err(Error::HealthFactorNotBelowThreshold)
    );
    assert_eq!(
        p.liquidate(0, BORROWER, BORROWER, WETH_ID, USDC_ID, U256::MAX, &low),
        Err(Error::SelfLiquidation)
    );
    // The borrower supplied no USDC, so it is not collateral.
    assert_eq!(
        p.liquidate(0, LIQUIDATOR, BORROWER, USDC_ID, USDC_ID, U256::MAX, &low),
        Err(Error::CollateralCannotBeLiquidated)
    );
    assert_eq!(
        p.liquidate(0, LIQUIDATOR, BORROWER, WETH_ID, WETH_ID, U256::MAX, &low),
        Err(Error::SpecifiedCurrencyNotBorrowedByUser)
    );
}

#[test]
fn borrow_limits_and_atomicity() {
    let mut p = pool_with_position(10 * E18, 24_000 * USDC);
    let before = p.clone();
    // One more unit past 80% LTV: 30_000e8 < percentDivCeil(24_000.000001e8, 8000).
    assert_eq!(
        p.borrow(0, BORROWER, USDC_ID, u(1), &prices(3000)),
        Err(Error::CollateralCannotCoverNewBorrow)
    );
    assert_eq!(p, before);
    // No collateral at all.
    assert_eq!(
        p.borrow(0, 9, USDC_ID, u(1), &prices(3000)),
        Err(Error::LtvValidationFailed)
    );
    assert_eq!(p, before);
    // More than the aToken supply.
    assert_eq!(
        p.borrow(0, BORROWER, USDC_ID, u(100_001 * USDC), &prices(3000)),
        Err(Error::InvalidAmount)
    );
    // Within the supply but above the 76_000 USDC left: the virtual balance underflows.
    p.supply(0, 5, WETH_ID, u(1000 * E18)).unwrap();
    assert_eq!(
        p.borrow(0, 5, USDC_ID, u(76_001 * USDC), &prices(3000)),
        Err(Error::Math)
    );
    p.borrow(0, 5, USDC_ID, u(76_000 * USDC), &prices(3000))
        .unwrap();
    assert_eq!(
        p.reserves()[USDC_ID].data.virtual_underlying_balance,
        U256::ZERO
    );
}

#[test]
fn withdraw_checks_health_factor() {
    let mut p = pool_with_position(10 * E18, 20_000 * USDC);
    let before = p.clone();
    // Leaving 8 WETH: HF = 24_000 * 0.825 / 20_000 = 0.99 < 1.
    assert_eq!(
        p.withdraw(0, BORROWER, WETH_ID, u(2 * E18), &prices(3000)),
        Err(Error::HealthFactorLowerThanLiquidationThreshold)
    );
    assert_eq!(p, before);
    assert_eq!(
        p.withdraw(0, BORROWER, WETH_ID, u(11 * E18), &prices(3000)),
        Err(Error::NotEnoughAvailableUserBalance)
    );
    // 1 WETH is fine: HF = 27_000 * 0.825 / 20_000 = 1.11375.
    assert_eq!(
        p.withdraw(0, BORROWER, WETH_ID, u(E18), &prices(3000)),
        Ok(u(E18))
    );
    // A lender without debt can withdraw everything; the collateral flag goes with it.
    assert_eq!(
        p.withdraw(0, LENDER, USDC_ID, u(80_000 * USDC), &prices(3000)),
        Ok(u(80_000 * USDC))
    );
    assert!(p.user(LENDER).unwrap()[USDC_ID].collateral);
    p.repay(0, BORROWER, USDC_ID, U256::MAX).unwrap();
    p.withdraw(0, LENDER, USDC_ID, U256::MAX, &prices(3000))
        .unwrap();
    assert!(!p.user(LENDER).unwrap()[USDC_ID].collateral);
}

#[test]
fn amount_checks() {
    let mut p = AavePool::new(vec![weth(), usdc()]).unwrap();
    assert_eq!(
        p.supply(0, 1, USDC_ID, U256::ZERO),
        Err(Error::InvalidAmount)
    );
    assert_eq!(p.user(1), None);
    assert_eq!(p.supply(0, 1, 7, u(1)), Err(Error::UnknownReserve));
    assert_eq!(
        p.repay(0, 1, USDC_ID, u(1)),
        Err(Error::NoDebtOfSelectedType)
    );
    assert_eq!(
        p.repay(0, 1, USDC_ID, U256::ZERO),
        Err(Error::InvalidAmount)
    );
    assert_eq!(
        p.withdraw(0, 1, USDC_ID, U256::MAX, &prices(3000)),
        Err(Error::InvalidAmount)
    );
}

#[test]
fn config_validation() {
    let bad = |f: fn(&mut ReserveConfig)| {
        let mut c = weth();
        f(&mut c);
        AavePool::new(vec![c]).unwrap_err()
    };
    assert_eq!(bad(|c| c.ltv = 8300), Error::InvalidReserveParams);
    assert_eq!(
        bad(|c| c.liquidation_bonus = 10000),
        Error::InvalidReserveParams
    );
    // 9600 * 1.05 = 10_080 > 100%.
    assert_eq!(
        bad(|c| c.liquidation_threshold = 9600),
        Error::InvalidReserveParams
    );
    assert_eq!(
        bad(|c| {
            c.ltv = 0;
            c.liquidation_threshold = 0;
        }),
        Error::InvalidReserveParams
    );
    assert_eq!(
        bad(|c| c.reserve_factor = 10_001),
        Error::InvalidReserveFactor
    );
    assert_eq!(
        bad(|c| c.liquidation_protocol_fee = 10_001),
        Error::InvalidLiquidationProtocolFee
    );
    assert_eq!(bad(|c| c.decimals = 78), Error::InvalidDecimals);
    assert_eq!(
        bad(|c| c.rate_strategy.optimal_usage_ratio = 0),
        Error::InvalidOptimalUsageRatio
    );
    // A non-collateral reserve: threshold and bonus both 0.
    let mut c = weth();
    (c.ltv, c.liquidation_threshold, c.liquidation_bonus) = (0, 0, 0);
    assert!(AavePool::new(vec![c]).is_ok());
}

/// Bad debt in two debt reserves after 10 days of interest (indexes no longer one ray), where
/// the protocol fee hits the scaled-balance cap. Expected values: the hand steps below, and the
/// full state from a separate Python re-implementation of the v3.7.0 Solidity (ReserveLogic,
/// the V2 strategy, GenericLogic, Supply/Borrow/LiquidationLogic) run on the same operations.
#[test]
fn multi_reserve_bad_debt_after_interest_with_fee_cap() {
    let mut p = AavePool::new(vec![weth(), usdc()]).unwrap();
    let px = prices(3000);
    p.supply(0, LENDER, USDC_ID, u(100_000 * USDC)).unwrap();
    p.supply(0, 4, WETH_ID, u(100 * E18)).unwrap();
    p.supply(0, BORROWER, WETH_ID, u(E18)).unwrap();
    // $1800 + $600 = $2400, the 80% LTV limit of 1 WETH at $3000.
    p.borrow(0, BORROWER, USDC_ID, u(1_800 * USDC), &px)
        .unwrap();
    p.borrow(0, BORROWER, WETH_ID, u(E18 / 5), &px).unwrap();
    // WETH usage 0.2 / 101: variable = 4% * usage / 0.8 = 99_009_900_990_099_009_900_990;
    // USDC usage 0.018: variable = 6% * 0.018 / 0.9 = 0.12%, liquidity = 0.12% * 0.018 * 0.9.
    assert_eq!(
        p.reserves()[WETH_ID].data.current_variable_borrow_rate,
        u(99_009_900_990_099_009_900_990)
    );
    assert_eq!(
        p.reserves()[USDC_ID].data.current_variable_borrow_rate,
        u(1_200_000_000_000_000_000_000_000)
    );
    assert_eq!(
        p.reserves()[USDC_ID].data.current_liquidity_rate,
        u(19_440_000_000_000_000_000_000)
    );

    // 10 days later WETH is at $1700. Collateral $1700.00000821 vs debt $2140.06010229:
    // HF 0.655 <= 0.95, so the whole USDC debt is liquidatable.
    let t = 10 * 86_400_000;
    let crash = prices(1700);
    let d = p.account_data(t, BORROWER, &crash).unwrap();
    assert_eq!(d.total_collateral_base, u(170_000_000_821));
    assert_eq!(d.total_debt_base, u(214_006_010_229));
    assert_eq!(d.health_factor, u(655_355_429_164_109_020));

    let l = p
        .liquidate(t, LIQUIDATOR, BORROWER, WETH_ID, USDC_ID, U256::MAX, &crash)
        .unwrap();
    // WETH liquidity index = RAY + 176_453_288_893_245_760_220 * 864_000 / YEAR (floored)
    //   = 1_000_000_004_834_336_682_006_733_156; balance = floor(1e18 * index / RAY) = 1_000_000_004_834_336_682.
    // Covering 1800.05918 USDC needs ~1.11 WETH: capped at the whole balance;
    // debt = ceil(floor(1700e8 * balance * 1e6 / (1e8 * 1e18)) / 1.05) = ceil(1_700_000_008 / 1.05) = 1_619_047_627.
    // fee = ceil(10% * (balance - floor(balance / 1.05))) = 4_761_904_784_925_413; collateral = balance - fee.
    // Scaled: ceil(collateral / index) = 995_238_095_238_095_238 is burnt, leaving 4_761_904_761_904_762,
    // but the fee needs ceil(fee / index) = 4_761_904_761_904_763: capped (L421-L427), so the fee
    // becomes floor(4_761_904_761_904_762 * index / RAY) = 4_761_904_784_925_412, one wei less.
    assert_eq!(
        l,
        Liquidation {
            debt_repaid: u(1_619_047_627),
            collateral_received: u(995_238_100_049_411_269),
            protocol_fee: u(4_761_904_784_925_412),
            bad_debt: true,
        }
    );
    let b = p.user(BORROWER).unwrap();
    assert_eq!(b[WETH_ID].scaled_a_token, U256::ZERO);
    assert!(!b[WETH_ID].collateral);
    assert_eq!(b[WETH_ID].scaled_debt, U256::ZERO);
    assert_eq!(b[USDC_ID].scaled_debt, U256::ZERO);

    let weth = &p.reserves()[WETH_ID];
    assert_eq!(weth.treasury_scaled, u(4_761_904_761_904_762));
    // _burnBadDebt: the whole WETH debt, ceil(0.2e18 * 1_000_002_712_603_706_228_780_495_008 / RAY).
    assert_eq!(weth.data.deficit, u(200_000_542_520_741_246));
    assert_eq!(weth.data.scaled_variable_debt, U256::ZERO);
    assert_eq!(
        weth.data.variable_borrow_index,
        u(1_000_002_712_603_706_228_780_495_008)
    );
    assert_eq!(weth.data.accrued_to_treasury, u(54_252_073_862));
    // 101 - 0.2 lent - collateral received.
    assert_eq!(
        weth.data.virtual_underlying_balance,
        u(99_804_761_899_950_588_731)
    );
    assert_eq!(weth.data.current_variable_borrow_rate, U256::ZERO);
    let usdc = &p.reserves()[USDC_ID].data;
    // ceil(1800e6 * 1_000_032_877_252_773_796_517_889_963 / RAY) = 1_800_059_180, minus the repaid debt.
    assert_eq!(usdc.deficit, u(1_800_059_180 - 1_619_047_627));
    assert_eq!(usdc.scaled_variable_debt, U256::ZERO);
    assert_eq!(
        usdc.liquidity_index,
        u(1_000_000_532_602_739_726_027_397_260)
    );
    assert_eq!(usdc.accrued_to_treasury, u(5_917));
    assert_eq!(usdc.virtual_underlying_balance, u(99_819_047_627));
}

/// Same-asset (WETH debt, WETH collateral) liquidation after 3 years of interest: the debt and
/// collateral sides of one reserve move together (Aave syncs the caches, LiquidationLogic
/// L401-L408). Values by hand; the final rates from the same Python re-implementation.
#[test]
fn same_asset_liquidation_after_years() {
    let mut p = AavePool::new(vec![weth(), usdc()]).unwrap();
    let px = prices(3000);
    p.supply(0, BORROWER, WETH_ID, u(10 * E18)).unwrap();
    p.borrow(0, BORROWER, WETH_ID, u(8 * E18), &px).unwrap();
    // Usage 0.8, at the kink: variable 4%, liquidity 4% * 0.8 * 0.9 = 2.88%.
    let t = 3 * YEAR_MS;
    let d = p.account_data(t, BORROWER, &px).unwrap();
    // Liquidity index = 1 + 0.0288 * 3 = 1.0864; borrow index: x = 0.12,
    // 1 + 0.12 + 0.12 * (0.06 + 0.12 * 0.02) = 1.127488 (both exact).
    // Collateral 10.864 WETH = 32_592e8; debt 9.019904 WETH = 27_059.712e8;
    // HF = (32_592e8 * 8250).wadDiv(27_059.712e8) / 1e4 = 0.993669112221150025 > 0.95.
    assert_eq!(d.total_collateral_base, u(32_592 * E8));
    assert_eq!(d.total_debt_base, u(2_705_971_200_000));
    assert_eq!(d.health_factor, u(993_669_112_221_150_025));

    let l = p
        .liquidate(t, LIQUIDATOR, BORROWER, WETH_ID, WETH_ID, U256::MAX, &px)
        .unwrap();
    // Close factor 50%: 13_529.856e8 * 1e18 / 3000e8 = 4.509952 WETH. Same price, so the
    // collateral is 4.509952 * 1.05 = 4.7354496; bonus part 0.2254976, fee 10% = 0.02254976.
    assert_eq!(
        l,
        Liquidation {
            debt_repaid: u(4_509_952_000_000_000_000),
            collateral_received: u(4_712_899_840_000_000_000),
            protocol_fee: u(22_549_760_000_000_000),
            bad_debt: false,
        }
    );
    let r = &p.reserves()[WETH_ID];
    assert_eq!(
        r.data.liquidity_index,
        u(1_086_400_000_000_000_000_000_000_000)
    );
    assert_eq!(
        r.data.variable_borrow_index,
        u(1_127_488_000_000_000_000_000_000_000)
    );
    // Debt accrued 8 * 0.127488 = 1.019904 WETH; 10% of it scaled at 1.0864, floored.
    assert_eq!(r.data.accrued_to_treasury, u(93_879_234_167_893_961));
    // Burnt floor(4.509952 / 1.127488) = exactly 4 scaled: 4 left.
    assert_eq!(r.data.scaled_variable_debt, u(4 * E18));
    // 2 + 4.509952 repaid - 4.71289984 received.
    assert_eq!(
        r.data.virtual_underlying_balance,
        u(1_797_052_160_000_000_000)
    );
    // ceil(0.02254976e18 / 1.0864).
    assert_eq!(r.treasury_scaled, u(20_756_406_480_117_821));
    // 10e18 - ceil(4.71289984e18 / 1.0864); the fee only moves to the treasury.
    assert_eq!(r.data.scaled_a_token_supply, u(5_661_911_045_655_375_552));
    // The rates of the second update (collateral side), which sees the debt side's burn and repay:
    // debt 4.509952, available 2 + 4.509952 - 4.71289984 = 1.79705216.
    assert_eq!(
        r.data.current_variable_borrow_rate,
        u(35_753_520_099_152_748_933_655_373)
    );
    assert_eq!(
        r.data.current_liquidity_rate,
        u(23_009_655_590_649_352_690_922_155)
    );
    let b = p.user(BORROWER).unwrap();
    assert_eq!(b[WETH_ID].scaled_a_token, u(5_641_154_639_175_257_731));
    assert!(b[WETH_ID].collateral);
    assert_eq!(
        p.health_factor(t, BORROWER, &px),
        Ok(u(1_121_088_224_441_690_288))
    );
}
