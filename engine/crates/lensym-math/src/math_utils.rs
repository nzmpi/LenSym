//! Linear and compounded interest.
//!
//! Based on aave-dao/aave-v3-origin v3.7.0 (BUSL-1.1), (c) 2026 Aave DAO:
//! `src/contracts/protocol/libraries/math/MathUtils.sol`
//! <https://github.com/aave-dao/aave-v3-origin/blob/v3.7.0/src/contracts/protocol/libraries/math/MathUtils.sol>
//! (tag commit cff15de6d1271b0c800fc001f4aea4c263e8a597). Line numbers below refer to that file.
//!
//! Timestamps are seconds, as `block.timestamp`; Solidity takes the current one implicitly,
//! here it is an argument.

use crate::U256;
use crate::wad_ray::{RAY, ray_mul};
use ruint::uint;

/// `SECONDS_PER_YEAR` (L15): 365 days, ignoring leap years.
pub const SECONDS_PER_YEAR: U256 = uint!(31_536_000_U256);

/// `calculateLinearInterest` (L23): `RAY + rate * dt / SECONDS_PER_YEAR`. `None` where
/// Solidity reverts (`current < last` or `rate * dt` or the final addition overflows).
pub fn calculate_linear_interest(rate: U256, last_update: u64, current: u64) -> Option<U256> {
    let dt = current.checked_sub(last_update)?;
    let result = rate.checked_mul(U256::from(dt))? / SECONDS_PER_YEAR;
    RAY.checked_add(result)
}

/// `calculateCompoundedInterest` (L50): the 3-term binomial approximation
/// `RAY + x + x * (x / 2 + x * (x / 6))` with `x = rate * dt / SECONDS_PER_YEAR`.
/// Solidity runs it `unchecked`, so the products and sums wrap; only the inner `rayMul`s keep
/// their overflow check. `None` where Solidity reverts (`current < last` or a `rayMul` overflows).
pub fn calculate_compounded_interest(rate: U256, last_update: u64, current: u64) -> Option<U256> {
    let exp = current.checked_sub(last_update)?;
    if exp == 0 {
        return Some(RAY);
    }
    let x = rate.wrapping_mul(U256::from(exp)) / SECONDS_PER_YEAR;
    let inner = (x / uint!(2_U256)).wrapping_add(ray_mul(x, x / uint!(6_U256))?);
    Some(RAY.wrapping_add(x).wrapping_add(ray_mul(x, inner)?))
}

/// `mulDivCeil` (L100): `ceil(a * b / c)`. `None` where Solidity reverts (`c == 0` or
/// `a * b` overflows).
pub fn mul_div_ceil(a: U256, b: U256, c: U256) -> Option<U256> {
    crate::mul_div_ceil(a, b, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(x: u128) -> U256 {
        U256::from(x)
    }

    const YEAR: u64 = 31_536_000;
    /// 10% a year in ray.
    const TEN_PCT: U256 = uint!(100_000_000_000_000_000_000_000_000_U256);

    #[test]
    fn linear_interest() {
        // RAY + 1e26 * YEAR / YEAR = 1.1e27.
        assert_eq!(
            calculate_linear_interest(TEN_PCT, 0, YEAR),
            Some(u(1_100_000_000_000_000_000_000_000_000))
        );
        // Half a year: 1e26 * 15_768_000 / 31_536_000 = 5e25.
        assert_eq!(
            calculate_linear_interest(TEN_PCT, 100, 100 + YEAR / 2),
            Some(u(1_050_000_000_000_000_000_000_000_000))
        );
        // 1 s: floor(1e26 / 31_536_000) = 3_170_979_198_376_458_650 (the division floors).
        assert_eq!(
            calculate_linear_interest(TEN_PCT, 0, 1),
            Some(RAY + u(3_170_979_198_376_458_650))
        );
        assert_eq!(calculate_linear_interest(TEN_PCT, 5, 5), Some(RAY));
        assert_eq!(calculate_linear_interest(TEN_PCT, 6, 5), None);
        assert_eq!(calculate_linear_interest(U256::MAX, 0, 2), None);
    }

    #[test]
    fn compounded_interest() {
        // x = 1e26; x / 6 = 16_666_666_666_666_666_666_666_666 (floor);
        // rayMul(x, x / 6) = (1e26 * 16_666_666_666_666_666_666_666_666 + 5e26) / 1e27
        //   = 1_666_666_666_666_666_666_666_667 (half up);
        // inner = 5e25 + 1_666_666_666_666_666_666_666_667 = 51_666_666_666_666_666_666_666_667;
        // rayMul(x, inner) = (1e26 * inner + 5e26) / 1e27 = 5_166_666_666_666_666_666_666_667;
        // RAY + x + that = 1_105_166_666_666_666_666_666_666_667 (e^0.1 = 1.10517...).
        assert_eq!(
            calculate_compounded_interest(TEN_PCT, 0, YEAR),
            Some(u(1_105_166_666_666_666_666_666_666_667))
        );
        assert_eq!(calculate_compounded_interest(TEN_PCT, 7, 7), Some(RAY));
        assert_eq!(calculate_compounded_interest(TEN_PCT, 8, 7), None);
        // rate * exp wraps instead of reverting (unchecked block): MAX * 1 / YEAR is fine,
        // but then rayMul(x, x / 6) overflows and reverts.
        assert_eq!(calculate_compounded_interest(U256::MAX, 0, 1), None);
    }

    #[test]
    fn mul_div_ceil_values() {
        assert_eq!(mul_div_ceil(u(7), u(3), u(2)), Some(u(11)));
        assert_eq!(mul_div_ceil(u(6), u(3), u(2)), Some(u(9)));
        assert_eq!(mul_div_ceil(u(1), u(1), u(0)), None);
        assert_eq!(mul_div_ceil(U256::MAX, u(2), u(3)), None);
    }
}
