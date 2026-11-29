//! The kinked variable-rate strategy.
//!
//! Based on aave-dao/aave-v3-origin v3.7.0 (that file is MIT; the crate is BUSL-1.1),
//! (c) 2026 Aave DAO:
//! `src/contracts/misc/DefaultReserveInterestRateStrategyV2.sol`
//! <https://github.com/aave-dao/aave-v3-origin/blob/v3.7.0/src/contracts/misc/DefaultReserveInterestRateStrategyV2.sol>
//! (tag commit cff15de6d1271b0c800fc001f4aea4c263e8a597). Line numbers below refer to that file.

use lensym_math::U256;
use lensym_math::percentage::{PERCENTAGE_FACTOR, percent_mul};
use lensym_math::wad_ray::{RAY, ray_div, ray_mul};
use ruint::uint;

use crate::Error;

/// `MAX_BORROW_RATE` (L37), bps.
pub const MAX_BORROW_RATE: u32 = 100_000;
/// `MIN_OPTIMAL_POINT` (L40), bps.
pub const MIN_OPTIMAL_POINT: u32 = 100;
/// `MAX_OPTIMAL_POINT` (L43), bps.
pub const MAX_OPTIMAL_POINT: u32 = 9_900;

/// `InterestRateData`: the strategy parameters of one reserve, in bps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InterestRateData {
    pub optimal_usage_ratio: u32,
    pub base_variable_borrow_rate: u32,
    pub variable_rate_slope1: u32,
    pub variable_rate_slope2: u32,
}

impl InterestRateData {
    /// The checks of `_setInterestRateParams` (L177).
    pub fn validate(&self) -> Result<(), Error> {
        if !(MIN_OPTIMAL_POINT..=MAX_OPTIMAL_POINT).contains(&self.optimal_usage_ratio) {
            return Err(Error::InvalidOptimalUsageRatio);
        }
        if self.variable_rate_slope1 > self.variable_rate_slope2 {
            return Err(Error::Slope2MustBeGteSlope1);
        }
        let max = u64::from(self.base_variable_borrow_rate)
            + u64::from(self.variable_rate_slope1)
            + u64::from(self.variable_rate_slope2);
        if max > u64::from(MAX_BORROW_RATE) {
            return Err(Error::InvalidMaxRate);
        }
        Ok(())
    }
}

/// `_bpsToRay` (L231): `n * 1e23`.
pub fn bps_to_ray(n: u32) -> U256 {
    U256::from(n) * uint!(100_000_000_000_000_000_000_000_U256)
}

/// The fields of `DataTypes.CalculateInterestRatesParams` the strategy reads. `unbacked` is
/// the reserve deficit (`ReserveLogic.updateInterestRatesAndVirtualBalance` passes
/// `reserve.deficit`); `reserve_factor` is in bps.
#[derive(Clone, Copy, Debug, Default)]
pub struct CalculateInterestRatesParams {
    pub unbacked: U256,
    pub liquidity_added: U256,
    pub liquidity_taken: U256,
    pub total_debt: U256,
    pub reserve_factor: U256,
    pub virtual_underlying_balance: U256,
}

/// `calculateInterestRates` (L124): `(liquidity rate, variable borrow rate)`, both ray.
/// `None` where Solidity reverts (checked arithmetic).
pub fn calculate_interest_rates(
    params: &CalculateInterestRatesParams,
    data: &InterestRateData,
) -> Option<(U256, U256)> {
    let optimal = bps_to_ray(data.optimal_usage_ratio);
    let slope1 = bps_to_ray(data.variable_rate_slope1);
    let slope2 = bps_to_ray(data.variable_rate_slope2);
    let mut variable_rate = bps_to_ray(data.base_variable_borrow_rate);

    if params.total_debt.is_zero() {
        return Some((U256::ZERO, variable_rate));
    }
    let available = params
        .virtual_underlying_balance
        .checked_add(params.liquidity_added)?
        .checked_sub(params.liquidity_taken)?;
    let available_plus_debt = available.checked_add(params.total_debt)?;
    let borrow_usage = ray_div(params.total_debt, available_plus_debt)?;
    let supply_usage = ray_div(
        params.total_debt,
        available_plus_debt.checked_add(params.unbacked)?,
    )?;

    if borrow_usage > optimal {
        let excess = ray_div(borrow_usage - optimal, RAY - optimal)?;
        variable_rate = variable_rate.checked_add(slope1.checked_add(ray_mul(slope2, excess)?)?)?;
    } else {
        variable_rate =
            variable_rate.checked_add(ray_div(ray_mul(slope1, borrow_usage)?, optimal)?)?;
    }

    let liquidity_rate = percent_mul(
        ray_mul(variable_rate, supply_usage)?,
        PERCENTAGE_FACTOR.checked_sub(params.reserve_factor)?,
    )?;
    Some((liquidity_rate, variable_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(x: u128) -> U256 {
        U256::from(x)
    }

    /// 1e25 = 1% in ray.
    fn pct(x: u128) -> U256 {
        u(x) * u(10_000_000_000_000_000_000_000_000)
    }

    /// optimal 80%, base 1%, slope1 4%, slope2 60%.
    const DATA: InterestRateData = InterestRateData {
        optimal_usage_ratio: 8000,
        base_variable_borrow_rate: 100,
        variable_rate_slope1: 400,
        variable_rate_slope2: 6000,
    };

    fn params(available: u128, debt: u128) -> CalculateInterestRatesParams {
        CalculateInterestRatesParams {
            total_debt: u(debt),
            virtual_underlying_balance: u(available),
            reserve_factor: u(1000),
            ..Default::default()
        }
    }

    #[test]
    fn no_debt_is_base_rate_and_zero_supply_rate() {
        assert_eq!(
            calculate_interest_rates(&params(1000, 0), &DATA),
            Some((U256::ZERO, pct(1)))
        );
    }

    #[test]
    fn below_kink() {
        // usage = 40.rayDiv(100) = 0.4e27; variable = 1% + 4% * 0.4 / 0.8 = 3% (exact);
        // liquidity = 3% * 0.4 * (1 - 10%) = 1.08% = 1.08e25.
        assert_eq!(
            calculate_interest_rates(&params(60, 40), &DATA),
            Some((u(10_800_000_000_000_000_000_000_000), pct(3)))
        );
    }

    #[test]
    fn at_kink_takes_the_slope1_branch() {
        // usage = 0.8e27, not > optimal: variable = 1% + 4% * 0.8 / 0.8 = 5%;
        // liquidity = 5% * 0.8 * 0.9 = 3.6%.
        assert_eq!(
            calculate_interest_rates(&params(20, 80), &DATA),
            Some((pct(36) / u(10), pct(5)))
        );
    }

    #[test]
    fn just_above_kink() {
        // usage = 80_000_001.rayDiv(100_000_001) = (80_000_001e27 + 50_000_000) / 100_000_001
        //   = 800_000_001_999_999_980_000_000_200 (half up), excess over 0.8e27 = 1_999_999_980_000_000_200;
        // excess.rayDiv(0.2e27) = 9_999_999_900_000_001_000; variable = 5% + 60% * that
        //   = 5e25 + rayMul(6e26, 9_999_999_900_000_001_000) = 5e25 + 5_999_999_940_000_000_600;
        // liquidity = rayMul(variable, usage).percentMul(9000), each step half up.
        let (liq, var) = calculate_interest_rates(&params(20_000_000, 80_000_001), &DATA).unwrap();
        assert_eq!(var, pct(5) + u(5_999_999_940_000_000_600));
        assert_eq!(liq, u(36_000_004_409_999_966_700_000_225));
    }

    #[test]
    fn above_kink() {
        // usage = 0.9e27; excess = 0.1 / 0.2 = 0.5e27; variable = 1% + 4% + 60% * 0.5 = 35%;
        // liquidity = 35% * 0.9 * 0.9 = 28.35%.
        assert_eq!(
            calculate_interest_rates(&params(10, 90), &DATA),
            Some((u(283_500_000_000_000_000_000_000_000), pct(35)))
        );
        // 100% usage: 1% + 4% + 60% = 65%.
        assert_eq!(
            calculate_interest_rates(&params(0, 90), &DATA).map(|r| r.1),
            Some(pct(65))
        );
    }

    #[test]
    fn deficit_lowers_only_the_supply_rate() {
        // borrow usage 0.4 as in below_kink (variable 3%); supply usage = 40 / (100 + 100) = 0.2;
        // liquidity = 3% * 0.2 * 0.9 = 0.54%.
        let p = CalculateInterestRatesParams {
            unbacked: u(100),
            ..params(60, 40)
        };
        assert_eq!(
            calculate_interest_rates(&p, &DATA),
            Some((u(5_400_000_000_000_000_000_000_000), pct(3)))
        );
    }

    #[test]
    fn liquidity_added_and_taken_count_as_available() {
        // 30 + 50 - 20 = 60 available, same as below_kink.
        let p = CalculateInterestRatesParams {
            virtual_underlying_balance: u(30),
            liquidity_added: u(50),
            liquidity_taken: u(20),
            ..params(0, 40)
        };
        assert_eq!(
            calculate_interest_rates(&p, &DATA),
            calculate_interest_rates(&params(60, 40), &DATA)
        );
        // Taking more than is available reverts.
        let p = CalculateInterestRatesParams {
            liquidity_taken: u(61),
            ..params(60, 40)
        };
        assert_eq!(calculate_interest_rates(&p, &DATA), None);
    }

    #[test]
    fn validate_matches_set_interest_rate_params() {
        assert_eq!(DATA.validate(), Ok(()));
        let bad_optimal = InterestRateData {
            optimal_usage_ratio: 9_901,
            ..DATA
        };
        assert_eq!(bad_optimal.validate(), Err(Error::InvalidOptimalUsageRatio));
        let bad_slopes = InterestRateData {
            variable_rate_slope1: 6001,
            ..DATA
        };
        assert_eq!(bad_slopes.validate(), Err(Error::Slope2MustBeGteSlope1));
        let bad_max = InterestRateData {
            base_variable_borrow_rate: 100_000 - 6400 + 1,
            ..DATA
        };
        assert_eq!(bad_max.validate(), Err(Error::InvalidMaxRate));
    }
}
