//! Percentage maths in basis points (`PERCENTAGE_FACTOR` = 1e4 = 100.00%).
//!
//! Based on aave-dao/aave-v3-origin v3.7.0 (BUSL-1.1), (c) 2026 Aave DAO:
//! `src/contracts/protocol/libraries/math/PercentageMath.sol`
//! <https://github.com/aave-dao/aave-v3-origin/blob/v3.7.0/src/contracts/protocol/libraries/math/PercentageMath.sol>
//! (tag commit cff15de6d1271b0c800fc001f4aea4c263e8a597). Line numbers below refer to that file.

use crate::{U256, div_half_up, mul_div_ceil, mul_div_floor, mul_half_up};
use ruint::uint;

/// `PERCENTAGE_FACTOR` (L13).
pub const PERCENTAGE_FACTOR: U256 = uint!(10_000_U256);
/// `HALF_PERCENTAGE_FACTOR` (L16).
pub const HALF_PERCENTAGE_FACTOR: U256 = uint!(5_000_U256);

/// `percentMul` (L25): `value * percentage / 1e4`, rounded half up. `None` where Solidity
/// reverts (`value * percentage + HALF_PERCENTAGE_FACTOR` overflows).
pub fn percent_mul(value: U256, percentage: U256) -> Option<U256> {
    mul_half_up(value, percentage, HALF_PERCENTAGE_FACTOR, PERCENTAGE_FACTOR)
}

/// `percentMulCeil` (L41): `value * percentage / 1e4`, rounded up. `None` where Solidity
/// reverts (`value * percentage` overflows).
pub fn percent_mul_ceil(value: U256, percentage: U256) -> Option<U256> {
    mul_div_ceil(value, percentage, PERCENTAGE_FACTOR)
}

/// `percentMulFloor` (L59): `value * percentage / 1e4`, rounded down. `None` where Solidity
/// reverts (`value * percentage` overflows).
pub fn percent_mul_floor(value: U256, percentage: U256) -> Option<U256> {
    mul_div_floor(value, percentage, PERCENTAGE_FACTOR)
}

/// `percentDiv` (L80): `value * 1e4 / percentage`, rounded half up. `None` where Solidity
/// reverts (`percentage == 0` or `value * 1e4 + percentage / 2` overflows).
pub fn percent_div(value: U256, percentage: U256) -> Option<U256> {
    div_half_up(value, percentage, PERCENTAGE_FACTOR)
}

/// `percentDivFloor` (L94): `value * 1e4 / percentage`, rounded down. `None` where Solidity
/// reverts (`percentage == 0` or `value * 1e4` overflows).
pub fn percent_div_floor(value: U256, percentage: U256) -> Option<U256> {
    mul_div_floor(value, PERCENTAGE_FACTOR, percentage)
}

/// `percentDivCeil` (L107): `value * 1e4 / percentage`, rounded up. `None` where Solidity
/// reverts (`percentage == 0` or `value * 1e4` overflows).
pub fn percent_div_ceil(value: U256, percentage: U256) -> Option<U256> {
    mul_div_ceil(value, PERCENTAGE_FACTOR, percentage)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: U256 = U256::MAX;

    fn u(x: u128) -> U256 {
        U256::from(x)
    }

    /// Asserts `f` succeeds at `limit` and returns `None` at `limit + 1`.
    fn assert_limit(f: fn(U256, U256) -> Option<U256>, limit: U256, p: U256) {
        assert!(
            f(limit, p).is_some(),
            "should pass at value = {limit}, p = {p}"
        );
        if limit < MAX {
            assert_eq!(
                f(limit + U256::ONE, p),
                None,
                "should revert at value = {limit} + 1, p = {p}"
            );
        }
    }

    const PS: [u128; 7] = [1, 2, 3, 5_000, 10_000, 12_345, u128::MAX];

    #[test]
    fn percent_mul_values() {
        assert_eq!(percent_mul(u(10_000), u(5_000)), Some(u(5_000)));
        assert_eq!(percent_mul(u(1_000_000), u(8_250)), Some(u(825_000)));
        // 1 * 50.00% = 0.5: exactly half rounds up, just below rounds down.
        assert_eq!(percent_mul(u(1), u(5_000)), Some(u(1)));
        assert_eq!(percent_mul(u(1), u(4_999)), Some(u(0)));
        assert_eq!(percent_mul(u(3), u(5_000)), Some(u(2)));
        assert_eq!(percent_mul(u(0), MAX), Some(u(0)));
        assert_eq!(percent_mul(MAX, u(0)), Some(u(0)));
        assert_eq!(percent_mul(MAX, u(1)), None);
        // 100.00% is the identity up to the half-factor slack.
        let v = MAX - HALF_PERCENTAGE_FACTOR;
        assert_eq!(percent_mul(v / u(10_000), u(10_000)), Some(v / u(10_000)));
    }

    #[test]
    fn percent_mul_floor_ceil_values() {
        assert_eq!(percent_mul_floor(u(1), u(5_000)), Some(u(0)));
        assert_eq!(percent_mul_ceil(u(1), u(5_000)), Some(u(1)));
        assert_eq!(percent_mul_floor(u(1), u(1)), Some(u(0)));
        assert_eq!(percent_mul_ceil(u(1), u(1)), Some(u(1)));
        assert_eq!(percent_mul_floor(u(19_999), u(5_000)), Some(u(9_999)));
        assert_eq!(percent_mul_ceil(u(19_999), u(5_000)), Some(u(10_000)));
        assert_eq!(percent_mul_ceil(u(20_000), u(5_000)), Some(u(10_000)));
        assert_eq!(percent_mul_floor(MAX, u(0)), Some(u(0)));
        assert_eq!(percent_mul_ceil(u(0), MAX), Some(u(0)));
        // No half-factor slack: MAX * 0.01% is fine for floor/ceil but reverts for percentMul.
        assert_eq!(percent_mul_floor(MAX, u(1)), Some(MAX / u(10_000)));
        assert_eq!(percent_mul_ceil(MAX, u(1)), Some(MAX / u(10_000) + u(1)));
        assert_eq!(percent_mul_floor(MAX, u(2)), None);
        assert_eq!(percent_mul_ceil(MAX, u(2)), None);
    }

    #[test]
    fn percent_mul_overflow_boundaries() {
        for p in PS.map(u).into_iter().chain([MAX]) {
            // percentMul: revert iff value > (not(0) - HALF_PERCENTAGE_FACTOR) / percentage.
            assert_limit(percent_mul, (MAX - HALF_PERCENTAGE_FACTOR) / p, p);
            // percentMulFloor / percentMulCeil: revert iff value > not(0) / percentage.
            assert_limit(percent_mul_floor, MAX / p, p);
            assert_limit(percent_mul_ceil, MAX / p, p);
        }
    }

    #[test]
    fn percent_div_values() {
        assert_eq!(percent_div(u(5_000), u(5_000)), Some(u(10_000)));
        assert_eq!(percent_div(u(825_000), u(8_250)), Some(u(1_000_000)));
        // 1 / 200.00% = 0.5: exactly half rounds up; odd percentage halves truncate first.
        assert_eq!(percent_div(u(1), u(20_000)), Some(u(1)));
        assert_eq!(percent_div(u(1), u(20_001)), Some(u(0)));
        // 1e4 / 3 = 3333.33..
        assert_eq!(percent_div(u(1), u(3)), Some(u(3_333)));
        assert_eq!(percent_div(u(2), u(3)), Some(u(6_667)));
        assert_eq!(percent_div(u(0), u(1)), Some(u(0)));
        assert_eq!(percent_div(u(1), u(0)), None);
        assert_eq!(percent_div(u(0), u(0)), None);
        assert_eq!(percent_div(MAX, MAX), None);
    }

    #[test]
    fn percent_div_floor_ceil_values() {
        assert_eq!(percent_div_floor(u(1), u(3)), Some(u(3_333)));
        assert_eq!(percent_div_ceil(u(1), u(3)), Some(u(3_334)));
        assert_eq!(percent_div_floor(u(1), u(20_000)), Some(u(0)));
        assert_eq!(percent_div_ceil(u(1), u(20_000)), Some(u(1)));
        assert_eq!(percent_div_ceil(u(5_000), u(5_000)), Some(u(10_000)));
        assert_eq!(percent_div_floor(u(0), u(1)), Some(u(0)));
        assert_eq!(percent_div_ceil(u(0), u(1)), Some(u(0)));
        assert_eq!(percent_div_floor(u(1), u(0)), None);
        assert_eq!(percent_div_ceil(u(1), u(0)), None);
        let max_v = MAX / PERCENTAGE_FACTOR;
        assert_eq!(
            percent_div_ceil(max_v, u(1)),
            Some(max_v * PERCENTAGE_FACTOR)
        );
        assert_eq!(percent_div_floor(max_v, MAX), Some(u(0)));
        assert_eq!(percent_div_ceil(max_v, MAX), Some(u(1)));
    }

    #[test]
    fn percent_div_overflow_boundaries() {
        for p in PS.map(u).into_iter().chain([MAX]) {
            // percentDiv: revert iff value > (not(0) - percentage / 2) / PERCENTAGE_FACTOR.
            assert_limit(percent_div, (MAX - p / u(2)) / PERCENTAGE_FACTOR, p);
            // percentDivFloor / percentDivCeil: revert iff value > not(0) / PERCENTAGE_FACTOR.
            assert_limit(percent_div_floor, MAX / PERCENTAGE_FACTOR, p);
            assert_limit(percent_div_ceil, MAX / PERCENTAGE_FACTOR, p);
        }
    }
}
