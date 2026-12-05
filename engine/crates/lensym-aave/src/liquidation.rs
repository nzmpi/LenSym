//! Liquidation amounts: close factor, collateral with bonus, protocol fee, dust and bad-debt
//! detection. Pure functions of raw inputs; `pool.rs` applies them to the state.
//!
//! Based on aave-dao/aave-v3-origin v3.7.0 (BUSL-1.1), (c) 2026 Aave DAO:
//! `src/contracts/protocol/libraries/logic/LiquidationLogic.sol`
//! <https://github.com/aave-dao/aave-v3-origin/blob/v3.7.0/src/contracts/protocol/libraries/logic/LiquidationLogic.sol>
//! (tag commit cff15de6d1271b0c800fc001f4aea4c263e8a597). Line numbers below refer to that file
//! unless another file is named. Prices are in the oracle base currency (USD, 8 decimals),
//! which the base-currency constants assume.

use lensym_math::U256;
use lensym_math::math_utils::mul_div_ceil;
use lensym_math::percentage::{
    percent_div_ceil, percent_div_floor, percent_mul, percent_mul_ceil, percent_mul_floor,
};
use ruint::uint;

use crate::token_math::{a_token_balance, a_token_burn_scaled};

/// `DEFAULT_LIQUIDATION_CLOSE_FACTOR` (L43): 50%, bps.
pub const DEFAULT_LIQUIDATION_CLOSE_FACTOR: U256 = uint!(5000_U256);
/// `CLOSE_FACTOR_HF_THRESHOLD` (L49): at or below this health factor the whole debt is liquidatable.
pub const CLOSE_FACTOR_HF_THRESHOLD: U256 = uint!(950_000_000_000_000_000_U256);
/// `MIN_BASE_MAX_CLOSE_FACTOR_THRESHOLD` (L56): $2000 in 8-decimal base currency.
pub const MIN_BASE_MAX_CLOSE_FACTOR_THRESHOLD: U256 = uint!(200_000_000_000_U256);
/// `MIN_LEFTOVER_BASE` (L64): half of the above.
pub const MIN_LEFTOVER_BASE: U256 = uint!(100_000_000_000_U256);
/// `ValidationLogic.HEALTH_FACTOR_LIQUIDATION_THRESHOLD` (ValidationLogic.sol L32): 1.0 wad,
/// the [`crate::Protocol`] threshold.
pub const HEALTH_FACTOR_LIQUIDATION_THRESHOLD: U256 =
    lensym_protocol::HEALTH_FACTOR_LIQUIDATION_THRESHOLD;

/// The close factor block of `executeLiquidationCall` (L258-L278): the most debt of this
/// reserve one liquidation may repay. The whole reserve debt, unless the reserve's collateral
/// and debt are both at least $2000, the health factor is above 0.95 and this debt is over
/// half the account's total debt: then half the total debt, converted to debt tokens (floor).
pub fn max_liquidatable_debt(
    borrower_reserve_debt: U256,
    borrower_reserve_debt_base: U256,
    borrower_reserve_collateral_base: U256,
    total_debt_base: U256,
    health_factor: U256,
    debt_price: U256,
    debt_unit: U256,
) -> Option<U256> {
    if borrower_reserve_collateral_base >= MIN_BASE_MAX_CLOSE_FACTOR_THRESHOLD
        && borrower_reserve_debt_base >= MIN_BASE_MAX_CLOSE_FACTOR_THRESHOLD
        && health_factor > CLOSE_FACTOR_HF_THRESHOLD
    {
        let default_liquidatable_base =
            percent_mul(total_debt_base, DEFAULT_LIQUIDATION_CLOSE_FACTOR)?;
        if borrower_reserve_debt_base > default_liquidatable_base {
            return default_liquidatable_base
                .checked_mul(debt_unit)?
                .checked_div(debt_price);
        }
    }
    Some(borrower_reserve_debt)
}

/// What `_calculateAvailableCollateralToLiquidate` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollateralToLiquidate {
    /// Collateral to the liquidator, net of the protocol fee.
    pub collateral: U256,
    /// Debt the liquidator repays.
    pub debt: U256,
    /// Collateral to the treasury.
    pub protocol_fee: U256,
}

/// `_calculateAvailableCollateralToLiquidate` (L583). `liquidation_bonus` includes the 100%
/// principal (10500 = 5% bonus); `protocol_fee` is the treasury's share of the bonus, bps.
#[allow(clippy::too_many_arguments)]
pub fn calculate_available_collateral_to_liquidate(
    collateral_price: U256,
    collateral_unit: U256,
    debt_price: U256,
    debt_unit: U256,
    debt_to_cover: U256,
    borrower_collateral_balance: U256,
    liquidation_bonus: U256,
    protocol_fee: U256,
) -> Option<CollateralToLiquidate> {
    // L599: collateral worth `debt_to_cover`, floor.
    let base_collateral = debt_price
        .checked_mul(debt_to_cover)?
        .checked_mul(collateral_unit)?
        .checked_div(collateral_price.checked_mul(debt_unit)?)?;
    let max_collateral = percent_mul_floor(base_collateral, liquidation_bonus)?;

    let (mut collateral, debt) = if max_collateral > borrower_collateral_balance {
        // L605: not enough collateral; repay only what the whole balance pays for, rounded up.
        let debt_value = collateral_price
            .checked_mul(borrower_collateral_balance)?
            .checked_mul(debt_unit)?
            .checked_div(debt_price.checked_mul(collateral_unit)?)?;
        (
            borrower_collateral_balance,
            percent_div_ceil(debt_value, liquidation_bonus)?,
        )
    } else {
        (max_collateral, debt_to_cover)
    };

    // L614: the fee is a share of the bonus part only, rounded up, taken out of the collateral.
    let mut fee = U256::ZERO;
    if !protocol_fee.is_zero() {
        let bonus_collateral = collateral - percent_div_floor(collateral, liquidation_bonus)?;
        fee = percent_mul_ceil(bonus_collateral, protocol_fee)?;
        collateral = collateral.checked_sub(fee)?;
    }
    Some(CollateralToLiquidate {
        collateral,
        debt,
        protocol_fee: fee,
    })
}

/// The dust rule (L303-L325): `true` if the liquidation must revert with `MustNotLeaveDust`,
/// i.e. it repays only part of the debt, takes only part of the collateral, and leaves less
/// than `MIN_LEFTOVER_BASE` of either.
#[allow(clippy::too_many_arguments)]
pub fn leaves_dust(
    borrower_reserve_debt: U256,
    debt_to_liquidate: U256,
    borrower_collateral_balance: U256,
    collateral_to_liquidate: U256,
    protocol_fee: U256,
    collateral_price: U256,
    collateral_unit: U256,
    debt_price: U256,
    debt_unit: U256,
) -> Option<bool> {
    let collateral_taken = collateral_to_liquidate.checked_add(protocol_fee)?;
    if debt_to_liquidate >= borrower_reserve_debt || collateral_taken >= borrower_collateral_balance
    {
        return Some(false);
    }
    let debt_left = mul_div_ceil(
        borrower_reserve_debt - debt_to_liquidate,
        debt_price,
        debt_unit,
    )?;
    let collateral_left = (borrower_collateral_balance - collateral_taken)
        .checked_mul(collateral_price)?
        / collateral_unit;
    Some(!(debt_left >= MIN_LEFTOVER_BASE && collateral_left >= MIN_LEFTOVER_BASE))
}

/// The collateral-depletion block (L341-L377): `(reserve_fully_consumed, has_no_collateral_left)`.
/// The scaled amounts the burn and the fee transfer take, each rounded up and capped at the
/// scaled balance, are valued back in base currency; if that equals the account's whole
/// collateral, no collateral is left and the remaining debt becomes bad debt.
pub fn collateral_depletion(
    collateral_to_liquidate: U256,
    protocol_fee: U256,
    borrower_scaled_collateral: U256,
    liquidity_index: U256,
    collateral_price: U256,
    collateral_unit: U256,
    total_collateral_base: U256,
) -> Option<(bool, bool)> {
    let consumed = a_token_burn_scaled(collateral_to_liquidate, liquidity_index)?
        .checked_add(a_token_burn_scaled(protocol_fee, liquidity_index)?)?
        .min(borrower_scaled_collateral);
    let fully_consumed = consumed == borrower_scaled_collateral;
    let consumed_base = a_token_balance(consumed, liquidity_index)?
        .checked_mul(collateral_price)?
        / collateral_unit;
    Some((fully_consumed, consumed_base == total_collateral_base))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lensym_math::wad_ray::RAY;

    fn u(x: u128) -> U256 {
        U256::from(x)
    }

    const E8: u128 = 100_000_000;
    const E18: u128 = 1_000_000_000_000_000_000;
    const WETH_PRICE: u128 = 3000 * E8;
    const USDC_PRICE: u128 = E8;
    const USDC_UNIT: u128 = 1_000_000;

    fn max_debt(debt: u128, debt_base: u128, coll_base: u128, total_base: u128, hf: u128) -> U256 {
        max_liquidatable_debt(
            u(debt),
            u(debt_base),
            u(coll_base),
            u(total_base),
            u(hf),
            u(USDC_PRICE),
            u(USDC_UNIT),
        )
        .unwrap()
    }

    #[test]
    fn close_factor_branches() {
        let hf_above = 960_000_000_000_000_000; // 0.96 > 0.95
        // All conditions met, the reserve is the whole debt: 50% of 10_000e8 = 5_000e8 base,
        // * 1e6 / 1e8 = 5_000e6 USDC.
        assert_eq!(
            max_debt(
                10_000_000_000,
                10_000 * E8,
                20_000 * E8,
                10_000 * E8,
                hf_above
            ),
            u(5_000_000_000)
        );
        // HF exactly 0.95 is not above the threshold: the whole debt.
        assert_eq!(
            max_debt(
                10_000_000_000,
                10_000 * E8,
                20_000 * E8,
                10_000 * E8,
                950_000_000_000_000_000
            ),
            u(10_000_000_000)
        );
        // Collateral below $2000: the whole debt.
        assert_eq!(
            max_debt(
                10_000_000_000,
                10_000 * E8,
                1_999 * E8,
                10_000 * E8,
                hf_above
            ),
            u(10_000_000_000)
        );
        // Debt below $2000: the whole debt.
        assert_eq!(
            max_debt(1_999_000_000, 1_999 * E8, 20_000 * E8, 1_999 * E8, hf_above),
            u(1_999_000_000)
        );
        // This reserve is 4_000e8 of a 10_000e8 total, not over 50%: the whole reserve debt.
        assert_eq!(
            max_debt(
                4_000_000_000,
                4_000 * E8,
                20_000 * E8,
                10_000 * E8,
                hf_above
            ),
            u(4_000_000_000)
        );
        assert_eq!(
            max_debt(
                10_000_000_000,
                10_000 * E8 + 1,
                20_000 * E8,
                10_000 * E8 + 1,
                hf_above
            ),
            // 50% of 1_000_000_000_001 = 500_000_000_000.5 -> 500_000_000_001 (half up);
            // * 1e6 / 1e8 = 5_000_000_000 (floor).
            u(5_000_000_000)
        );
    }

    fn collateral(debt_to_cover: u128, balance: u128, fee: u128) -> CollateralToLiquidate {
        calculate_available_collateral_to_liquidate(
            u(WETH_PRICE),
            u(E18),
            u(USDC_PRICE),
            u(USDC_UNIT),
            u(debt_to_cover),
            u(balance),
            u(10500),
            u(fee),
        )
        .unwrap()
    }

    #[test]
    fn collateral_with_bonus_and_no_fee() {
        // 3000 USDC at $1 for WETH at $3000: base = 1e8 * 3000e6 * 1e18 / (3000e8 * 1e6) = 1e18;
        // with 5% bonus: floor(1e18 * 10500 / 1e4) = 1.05e18.
        assert_eq!(
            collateral(3_000_000_000, 100 * E18, 0),
            CollateralToLiquidate {
                collateral: u(1_050_000_000_000_000_000),
                debt: u(3_000_000_000),
                protocol_fee: U256::ZERO,
            }
        );
    }

    #[test]
    fn protocol_fee_comes_out_of_the_bonus() {
        // As above, then bonus = 1.05e18 - floor(1.05e18 * 1e4 / 10500) = 0.05e18;
        // fee 10% of it, rounded up = 0.005e18; the liquidator gets 1.045e18.
        assert_eq!(
            collateral(3_000_000_000, 100 * E18, 1000),
            CollateralToLiquidate {
                collateral: u(1_045_000_000_000_000_000),
                debt: u(3_000_000_000),
                protocol_fee: u(5_000_000_000_000_000),
            }
        );
        // 1000 USDC: base = floor(1e8 * 1e9 * 1e18 / 3e17) = 333_333_333_333_333_333;
        // max = floor(* 1.05) = 349_999_999_999_999_999;
        // bonus = 349_999_999_999_999_999 - floor(349_999_999_999_999_999 / 1.05) = 349_999_999_999_999_999 - 333_333_333_333_333_332
        //   = 16_666_666_666_666_667; fee = ceil(10% of it) = 1_666_666_666_666_667.
        assert_eq!(
            collateral(1_000_000_000, 100 * E18, 1000),
            CollateralToLiquidate {
                collateral: u(348_333_333_333_333_332),
                debt: u(1_000_000_000),
                protocol_fee: u(1_666_666_666_666_667),
            }
        );
    }

    #[test]
    fn collateral_capped_by_balance() {
        // Covering 3000 USDC needs 1.05 WETH but only 0.5 WETH is there: take all 0.5e18;
        // debt = ceil((3000e8 * 0.5e18 * 1e6 / (1e8 * 1e18)) * 1e4 / 10500)
        //      = ceil(1_500_000_000 / 1.05) = 1_428_571_429.
        // Fee: bonus = 0.5e18 - floor(0.5e18 / 1.05) = 0.5e18 - 476_190_476_190_476_190 = 23_809_523_809_523_810;
        // 10% rounded up = 2_380_952_380_952_381.
        assert_eq!(
            collateral(3_000_000_000, E18 / 2, 1000),
            CollateralToLiquidate {
                collateral: u(E18 / 2 - 2_380_952_380_952_381),
                debt: u(1_428_571_429),
                protocol_fee: u(2_380_952_380_952_381),
            }
        );
    }

    #[test]
    fn dust_rule() {
        let check = |debt: u128, repay: u128, balance: u128, coll: u128| {
            leaves_dust(
                u(debt),
                u(repay),
                u(balance),
                u(coll),
                U256::ZERO,
                u(WETH_PRICE),
                u(E18),
                u(USDC_PRICE),
                u(USDC_UNIT),
            )
            .unwrap()
        };
        // Repays everything: never dust.
        assert!(!check(5_000_000_000, 5_000_000_000, 10 * E18, E18));
        // Takes all collateral: never dust.
        assert!(!check(5_000_000_000, 1_000_000_000, E18, E18));
        // Leaves exactly $1000 of debt (4000 - 3000 USDC) and plenty of collateral: allowed.
        assert!(!check(4_000_000_000, 3_000_000_000, 10 * E18, E18));
        // Leaves $999.999999 of debt: dust.
        assert!(check(4_000_000_000, 3_000_000_001, 10 * E18, E18));
        // Leaves 1/3 WETH = $999.99..: dust. floor((1.4e18 - 1.0666..e18) * 3000e8 / 1e18) < 1000e8.
        assert!(check(
            5_000_000_000,
            1_000_000_000,
            1_400_000_000_000_000_000,
            1_066_666_666_666_666_667
        ));
    }

    #[test]
    fn depletion() {
        // Index 1.5: burning 1e18 takes ceil(1e18 / 1.5) = 666_666_666_666_666_667 scaled, the
        // fee 2 wei takes ceil(2 / 1.5) = 2; together 666_666_666_666_666_669 of a scaled
        // balance of 666_666_666_666_666_668: capped, so fully consumed.
        let index = RAY * u(3) / u(2);
        let total = 3000 * E8;
        assert_eq!(
            collateral_depletion(
                u(E18),
                u(2),
                u(666_666_666_666_666_668),
                index,
                u(WETH_PRICE),
                u(E18),
                u(total)
            ),
            Some((true, true))
        );
        // Half the collateral: neither.
        assert_eq!(
            collateral_depletion(
                u(E18 / 2),
                U256::ZERO,
                u(666_666_666_666_666_668),
                index,
                u(WETH_PRICE),
                u(E18),
                u(total)
            ),
            Some((false, false))
        );
        // All of this reserve, but the account has other collateral: consumed, collateral left.
        assert_eq!(
            collateral_depletion(
                u(E18),
                u(2),
                u(666_666_666_666_666_668),
                index,
                u(WETH_PRICE),
                u(E18),
                u(2 * total)
            ),
            Some((true, false))
        );
    }
}
