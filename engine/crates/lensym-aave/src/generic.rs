//! Account data: collateral, debt, LTV, liquidation threshold and health factor.
//!
//! Based on aave-dao/aave-v3-origin v3.7.0 (BUSL-1.1), (c) 2026 Aave DAO:
//! `src/contracts/protocol/libraries/logic/GenericLogic.sol`
//! <https://github.com/aave-dao/aave-v3-origin/blob/v3.7.0/src/contracts/protocol/libraries/logic/GenericLogic.sol>
//! (tag commit cff15de6d1271b0c800fc001f4aea4c263e8a597). Line numbers below refer to that file.
//! Without e-mode, so each reserve's own LTV and liquidation threshold apply.

use lensym_math::U256;
use lensym_math::math_utils::mul_div_ceil;
use lensym_math::percentage::percent_mul_floor;
use lensym_math::wad_ray::wad_div;

use crate::AccountData;

/// One reserve of one account, as `calculateUserAccountData` reads it. Prices are in the
/// oracle's base currency (USD with 8 decimals in Aave v3), `unit` is `10^decimals`.
#[derive(Clone, Copy, Debug)]
pub struct AccountReserve {
    pub price: U256,
    pub unit: U256,
    /// Bps.
    pub ltv: U256,
    /// Bps.
    pub liquidation_threshold: U256,
    /// aToken balance in token units, `None` unless enabled as collateral.
    pub collateral: Option<U256>,
    /// Variable debt in token units, `None` unless borrowing.
    pub debt: Option<U256>,
}

/// `calculateUserAccountData` (L65) followed by `calculateAvailableBorrows` (L193), as
/// `PoolLogic.executeGetUserAccountData` returns them. `None` where Solidity reverts.
pub fn calculate_user_account_data(
    reserves: impl IntoIterator<Item = AccountReserve>,
) -> Option<AccountData> {
    let mut total_collateral = U256::ZERO;
    let mut total_debt = U256::ZERO;
    let mut avg_ltv = U256::ZERO;
    let mut avg_liquidation_threshold = U256::ZERO;
    let mut has_zero_ltv_collateral = false;

    for r in reserves {
        if let Some(balance) = r.collateral {
            // _getUserBalanceInBaseCurrency (L242): floor.
            let in_base = balance.checked_mul(r.price)? / r.unit;
            total_collateral = total_collateral.checked_add(in_base)?;
            if r.ltv.is_zero() {
                has_zero_ltv_collateral = true;
            } else {
                avg_ltv = avg_ltv.checked_add(in_base.checked_mul(r.ltv)?)?;
            }
            avg_liquidation_threshold = avg_liquidation_threshold
                .checked_add(in_base.checked_mul(r.liquidation_threshold)?)?;
        }
        if let Some(debt) = r.debt {
            // _getUserDebtInBaseCurrency (L219): ceil.
            total_debt = total_debt.checked_add(mul_div_ceil(debt, r.price, r.unit)?)?;
        }
    }

    // L162: sum(collateral_i * threshold_i) has 8 + 2 decimals; wadDiv by the 8-decimal debt
    // and drop the 2 percentage decimals.
    let health_factor = if total_debt.is_zero() {
        U256::MAX
    } else {
        wad_div(avg_liquidation_threshold, total_debt)? / U256::from(10_000)
    };
    // L166.
    let (ltv, liquidation_threshold) = if total_collateral.is_zero() {
        (U256::ZERO, U256::ZERO)
    } else {
        (
            avg_ltv / total_collateral,
            avg_liquidation_threshold / total_collateral,
        )
    };

    // calculateAvailableBorrows (L193).
    let max_borrow = percent_mul_floor(total_collateral, ltv)?;
    let available_borrows = max_borrow.saturating_sub(total_debt);

    Some(AccountData {
        total_collateral_base: total_collateral,
        total_debt_base: total_debt,
        available_borrows_base: available_borrows,
        current_liquidation_threshold: liquidation_threshold,
        ltv,
        health_factor,
        has_zero_ltv_collateral,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(x: u128) -> U256 {
        U256::from(x)
    }

    const E8: u128 = 100_000_000;
    const E18: u128 = 1_000_000_000_000_000_000;

    /// 10 WETH ($3000, ltv 80%, lt 82.5%) as collateral, 20_000 USDC ($1, 6 decimals) debt.
    fn position() -> [AccountReserve; 2] {
        [
            AccountReserve {
                price: u(3000 * E8),
                unit: u(E18),
                ltv: u(8000),
                liquidation_threshold: u(8250),
                collateral: Some(u(10 * E18)),
                debt: None,
            },
            AccountReserve {
                price: u(E8),
                unit: u(1_000_000),
                ltv: u(7500),
                liquidation_threshold: u(7800),
                collateral: None,
                debt: Some(u(20_000_000_000)),
            },
        ]
    }

    #[test]
    fn two_asset_position() {
        let d = calculate_user_account_data(position()).unwrap();
        // 10e18 * 3000e8 / 1e18 = 30_000e8; ceil(20_000e6 * 1e8 / 1e6) = 20_000e8.
        assert_eq!(d.total_collateral_base, u(30_000 * E8));
        assert_eq!(d.total_debt_base, u(20_000 * E8));
        // (30_000e8 * 8250).wadDiv(20_000e8) / 1e4 = 1.2375e18 (exact).
        assert_eq!(d.health_factor, u(1_237_500_000_000_000_000));
        assert_eq!(d.ltv, u(8000));
        assert_eq!(d.current_liquidation_threshold, u(8250));
        // floor(30_000e8 * 0.8) - 20_000e8 = 4_000e8.
        assert_eq!(d.available_borrows_base, u(4_000 * E8));
        assert!(!d.has_zero_ltv_collateral);
    }

    #[test]
    fn weighted_averages_and_rounding() {
        let mut p = position();
        // Add 7_000.000001 USDC collateral: floor(7_000_000_001 * 1e8 / 1e6) = 700_000_000_100 base.
        p[1].collateral = Some(u(7_000_000_001));
        // Debt of 1 wei WETH: ceil(1 * 3000e8 / 1e18) = 1.
        p[0].debt = Some(u(1));
        let d = calculate_user_account_data(p).unwrap();
        let coll = 30_000 * E8 + 700_000_000_100;
        assert_eq!(d.total_collateral_base, u(coll));
        assert_eq!(d.total_debt_base, u(20_000 * E8 + 1));
        // Integer weighted averages, floored.
        assert_eq!(
            d.ltv,
            u((30_000 * E8 * 8000 + 700_000_000_100 * 7500) / coll)
        );
        let lt_sum = 30_000 * E8 * 8250 + 700_000_000_100 * 7800;
        assert_eq!(d.current_liquidation_threshold, u(lt_sum / coll));
        // wadDiv rounds half up, then / 1e4 floors.
        let debt = 20_000 * E8 + 1;
        let hf = (U256::from(lt_sum) * u(E18) + u(debt / 2)) / u(debt) / u(10_000);
        assert_eq!(d.health_factor, hf);
    }

    #[test]
    fn no_debt_is_max_health_factor_and_zero_ltv_is_flagged() {
        let mut p = position();
        p[1].debt = None;
        p[0].ltv = U256::ZERO;
        let d = calculate_user_account_data(p).unwrap();
        assert_eq!(d.health_factor, U256::MAX);
        assert_eq!(d.ltv, U256::ZERO);
        assert!(d.has_zero_ltv_collateral);
        assert_eq!(d.available_borrows_base, U256::ZERO);
    }

    #[test]
    fn empty_account() {
        let d = calculate_user_account_data([]).unwrap();
        assert_eq!(d.total_collateral_base, U256::ZERO);
        assert_eq!(d.health_factor, U256::MAX);
    }
}
