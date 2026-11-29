//! Wad (1e18) and ray (1e27) maths.
//!
//! Based on aave-dao/aave-v3-origin v3.7.0 (BUSL-1.1), (c) 2026 Aave DAO:
//! `src/contracts/protocol/libraries/math/WadRayMath.sol`
//! <https://github.com/aave-dao/aave-v3-origin/blob/v3.7.0/src/contracts/protocol/libraries/math/WadRayMath.sol>
//! (tag commit cff15de6d1271b0c800fc001f4aea4c263e8a597). Line numbers below refer to that file.

use crate::{U256, div_half_up, mul_div_ceil, mul_div_floor, mul_half_up};
use ruint::uint;

/// `WAD` (L20).
pub const WAD: U256 = uint!(1_000_000_000_000_000_000_U256);
/// `HALF_WAD` (L21).
pub const HALF_WAD: U256 = uint!(500_000_000_000_000_000_U256);
/// `RAY` (L23).
pub const RAY: U256 = uint!(1_000_000_000_000_000_000_000_000_000_U256);
/// `HALF_RAY` (L24).
pub const HALF_RAY: U256 = uint!(500_000_000_000_000_000_000_000_000_U256);
/// `WAD_RAY_RATIO` (L26).
pub const WAD_RAY_RATIO: U256 = uint!(1_000_000_000_U256);

/// `wadMul` (L35): `a * b` in wad, rounded half up. `None` where Solidity reverts
/// (`a * b + HALF_WAD` overflows).
pub fn wad_mul(a: U256, b: U256) -> Option<U256> {
    mul_half_up(a, b, HALF_WAD, WAD)
}

/// `wadDiv` (L53): `a / b` in wad, rounded half up. `None` where Solidity reverts
/// (`b == 0` or `a * WAD + b / 2` overflows).
pub fn wad_div(a: U256, b: U256) -> Option<U256> {
    div_half_up(a, b, WAD)
}

/// `rayMul` (L64): `a * b` in ray, rounded half up. `None` where Solidity reverts
/// (`a * b + HALF_RAY` overflows).
pub fn ray_mul(a: U256, b: U256) -> Option<U256> {
    mul_half_up(a, b, HALF_RAY, RAY)
}

/// `rayMulFloor` (L74): `a * b` in ray, rounded down. `None` where Solidity reverts
/// (`a * b` overflows).
pub fn ray_mul_floor(a: U256, b: U256) -> Option<U256> {
    mul_div_floor(a, b, RAY)
}

/// `rayMulCeil` (L85): `a * b` in ray, rounded up. `None` where Solidity reverts
/// (`a * b` overflows).
pub fn ray_mul_ceil(a: U256, b: U256) -> Option<U256> {
    mul_div_ceil(a, b, RAY)
}

/// `rayDiv` (L104): `a / b` in ray, rounded half up. `None` where Solidity reverts
/// (`b == 0` or `a * RAY + b / 2` overflows).
pub fn ray_div(a: U256, b: U256) -> Option<U256> {
    div_half_up(a, b, RAY)
}

/// `rayDivCeil` (L114): `a / b` in ray, rounded up. `None` where Solidity reverts
/// (`b == 0` or `a * RAY` overflows).
pub fn ray_div_ceil(a: U256, b: U256) -> Option<U256> {
    mul_div_ceil(a, RAY, b)
}

/// `rayDivFloor` (L125): `a / b` in ray, rounded down. `None` where Solidity reverts
/// (`b == 0` or `a * RAY` overflows).
pub fn ray_div_floor(a: U256, b: U256) -> Option<U256> {
    mul_div_floor(a, RAY, b)
}

/// `rayToWad` (L141): ray to wad, rounded half up. Never reverts.
pub fn ray_to_wad(a: U256) -> U256 {
    let (b, remainder) = a.div_rem(WAD_RAY_RATIO);
    // Cannot overflow: b <= MAX / 1e9.
    if remainder >= WAD_RAY_RATIO >> 1 {
        b + U256::ONE
    } else {
        b
    }
}

/// `wadToRay` (L157): wad to ray. `None` where Solidity reverts (`a * WAD_RAY_RATIO` overflows).
pub fn wad_to_ray(a: U256) -> Option<U256> {
    a.checked_mul(WAD_RAY_RATIO)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: U256 = U256::MAX;

    fn u(x: u128) -> U256 {
        U256::from(x)
    }

    /// Asserts `f` succeeds at `limit` and returns `None` at `limit + 1`.
    fn assert_limit(f: fn(U256, U256) -> Option<U256>, limit: U256, b: U256) {
        assert!(f(limit, b).is_some(), "should pass at a = {limit}, b = {b}");
        if limit < MAX {
            assert_eq!(
                f(limit + U256::ONE, b),
                None,
                "should revert at a = {limit} + 1, b = {b}"
            );
        }
    }

    const BS: [u128; 7] = [
        1,
        2,
        3,
        7,
        1_000_000_000_000_000_000,
        1_000_000_000_000_000_000_000_000_000,
        u128::MAX,
    ];

    #[test]
    fn constants() {
        assert_eq!(WAD, U256::from(10u64).pow(u(18)));
        assert_eq!(RAY, U256::from(10u64).pow(u(27)));
        assert_eq!(HALF_WAD * u(2), WAD);
        assert_eq!(HALF_RAY * u(2), RAY);
        assert_eq!(WAD * WAD_RAY_RATIO, RAY);
    }

    #[test]
    fn wad_mul_values() {
        assert_eq!(wad_mul(u(2) * WAD, u(3) * WAD), Some(u(6) * WAD));
        assert_eq!(
            wad_mul(u(15) * WAD / u(10), HALF_WAD),
            Some(u(75) * WAD / u(100))
        );
        // Exactly half rounds up; just below half rounds down.
        assert_eq!(wad_mul(u(1), HALF_WAD), Some(u(1)));
        assert_eq!(wad_mul(u(1), HALF_WAD - u(1)), Some(u(0)));
        assert_eq!(wad_mul(u(0), MAX), Some(u(0)));
        assert_eq!(wad_mul(MAX, u(0)), Some(u(0)));
        assert_eq!(wad_mul(u(1), MAX), None);
    }

    #[test]
    fn wad_mul_overflow_boundary() {
        for b in BS.map(u).into_iter().chain([MAX]) {
            // Literal Solidity guard: revert iff a > (not(0) - HALF_WAD) / b.
            assert_limit(wad_mul, (MAX - HALF_WAD) / b, b);
        }
    }

    #[test]
    fn wad_div_values() {
        assert_eq!(wad_div(u(6) * WAD, u(3) * WAD), Some(u(2) * WAD));
        assert_eq!(wad_div(WAD, u(3) * WAD), Some(u(333_333_333_333_333_333)));
        assert_eq!(
            wad_div(u(2) * WAD, u(3) * WAD),
            Some(u(666_666_666_666_666_667))
        );
        // 1 / 2e18 = 0.5 wei: half rounds up; with odd b, b / 2 truncates first.
        assert_eq!(wad_div(u(1), u(2) * WAD), Some(u(1)));
        assert_eq!(wad_div(u(1), u(2) * WAD + u(1)), Some(u(0)));
        assert_eq!(wad_div(u(0), u(1)), Some(u(0)));
        assert_eq!(wad_div(u(0), u(0)), None);
        assert_eq!(wad_div(WAD, u(0)), None);
        assert_eq!(wad_div(MAX, MAX), None);
    }

    #[test]
    fn wad_div_overflow_boundary() {
        for b in BS.map(u).into_iter().chain([MAX]) {
            // Literal Solidity guard: revert iff a > (not(0) - b / 2) / WAD.
            assert_limit(wad_div, (MAX - b / u(2)) / WAD, b);
        }
    }

    #[test]
    fn ray_mul_values() {
        assert_eq!(ray_mul(u(2) * RAY, u(3) * RAY), Some(u(6) * RAY));
        assert_eq!(ray_mul(u(1), HALF_RAY), Some(u(1)));
        assert_eq!(ray_mul(u(1), HALF_RAY - u(1)), Some(u(0)));
        assert_eq!(ray_mul(MAX, u(0)), Some(u(0)));
        assert_eq!(ray_mul(u(1), MAX), None);
    }

    #[test]
    fn ray_mul_floor_ceil_values() {
        assert_eq!(ray_mul_floor(u(2) * RAY, u(3) * RAY), Some(u(6) * RAY));
        assert_eq!(ray_mul_ceil(u(2) * RAY, u(3) * RAY), Some(u(6) * RAY));
        // 1 * (RAY - 1) / RAY = 0.999..: floor 0, ceil 1, half-up 1.
        assert_eq!(ray_mul_floor(u(1), RAY - u(1)), Some(u(0)));
        assert_eq!(ray_mul_ceil(u(1), RAY - u(1)), Some(u(1)));
        // Exactly half: floor 0, ceil 1.
        assert_eq!(ray_mul_floor(u(1), HALF_RAY), Some(u(0)));
        assert_eq!(ray_mul_ceil(u(1), HALF_RAY), Some(u(1)));
        assert_eq!(ray_mul_ceil(u(1), u(1)), Some(u(1)));
        assert_eq!(ray_mul_floor(u(0), MAX), Some(u(0)));
        assert_eq!(ray_mul_ceil(MAX, u(0)), Some(u(0)));
        // Unlike rayMul, the floor/ceil guards have no HALF_RAY slack.
        assert_eq!(ray_mul(MAX, u(1)), None);
        assert_eq!(ray_mul_floor(MAX, u(1)), Some(MAX / RAY));
        assert_eq!(ray_mul_ceil(MAX, u(1)), Some(MAX / RAY + u(1)));
        assert_eq!(ray_mul_floor(u(2), MAX), None);
        assert_eq!(ray_mul_ceil(u(2), MAX), None);
    }

    #[test]
    fn ray_mul_overflow_boundaries() {
        for b in BS.map(u).into_iter().chain([MAX]) {
            // rayMul: revert iff a > (not(0) - HALF_RAY) / b.
            assert_limit(ray_mul, (MAX - HALF_RAY) / b, b);
            // rayMulFloor / rayMulCeil: revert iff a > not(0) / b.
            assert_limit(ray_mul_floor, MAX / b, b);
            assert_limit(ray_mul_ceil, MAX / b, b);
        }
    }

    #[test]
    fn ray_div_values() {
        assert_eq!(ray_div(u(6) * RAY, u(3) * RAY), Some(u(2) * RAY));
        assert_eq!(ray_div(u(1), u(2) * RAY), Some(u(1)));
        assert_eq!(ray_div(u(1), u(2) * RAY + u(1)), Some(u(0)));
        assert_eq!(ray_div(u(0), u(1)), Some(u(0)));
        assert_eq!(ray_div(RAY, u(0)), None);
        assert_eq!(ray_div(u(0), u(0)), None);
    }

    #[test]
    fn ray_div_floor_ceil_values() {
        // 1 / 3 ray = 0.333.. ray.
        let third = u(333_333_333_333_333_333_333_333_333);
        assert_eq!(ray_div_floor(RAY, u(3) * RAY), Some(third));
        assert_eq!(ray_div_ceil(RAY, u(3) * RAY), Some(third + u(1)));
        assert_eq!(ray_div(RAY, u(3) * RAY), Some(third));
        // Exactly half: floor 0, ceil 1.
        assert_eq!(ray_div_floor(u(1), u(2) * RAY), Some(u(0)));
        assert_eq!(ray_div_ceil(u(1), u(2) * RAY), Some(u(1)));
        // Exact division: no rounding.
        assert_eq!(ray_div_ceil(u(6) * RAY, u(3) * RAY), Some(u(2) * RAY));
        assert_eq!(ray_div_floor(u(0), u(1)), Some(u(0)));
        assert_eq!(ray_div_ceil(u(0), u(1)), Some(u(0)));
        assert_eq!(ray_div_floor(RAY, u(0)), None);
        assert_eq!(ray_div_ceil(RAY, u(0)), None);
        assert_eq!(ray_div_floor(u(0), u(0)), None);
        assert_eq!(ray_div_ceil(u(0), u(0)), None);
        // Largest numerator with b = 1 is exact; b = MAX rounds a tiny quotient up.
        let max_a = MAX / RAY;
        assert_eq!(ray_div_ceil(max_a, u(1)), Some(max_a * RAY));
        assert_eq!(ray_div_floor(max_a, MAX), Some(u(0)));
        assert_eq!(ray_div_ceil(max_a, MAX), Some(u(1)));
    }

    #[test]
    fn ray_div_overflow_boundaries() {
        for b in BS.map(u).into_iter().chain([MAX]) {
            // rayDiv: revert iff a > (not(0) - b / 2) / RAY.
            assert_limit(ray_div, (MAX - b / u(2)) / RAY, b);
            // rayDivFloor / rayDivCeil: revert iff a > not(0) / RAY.
            assert_limit(ray_div_floor, MAX / RAY, b);
            assert_limit(ray_div_ceil, MAX / RAY, b);
        }
    }

    #[test]
    fn ray_to_wad_values() {
        assert_eq!(ray_to_wad(RAY), WAD);
        assert_eq!(ray_to_wad(u(0)), u(0));
        // Remainder exactly WAD_RAY_RATIO / 2 rounds up.
        assert_eq!(ray_to_wad(u(499_999_999)), u(0));
        assert_eq!(ray_to_wad(u(500_000_000)), u(1));
        assert_eq!(ray_to_wad(u(1_499_999_999)), u(1));
        assert_eq!(ray_to_wad(u(1_500_000_000)), u(2));
        // MAX ends in ...129639935: remainder below half, so no round-up.
        assert_eq!(MAX % WAD_RAY_RATIO, u(129_639_935));
        assert_eq!(ray_to_wad(MAX), MAX / WAD_RAY_RATIO);
        // Largest round-up case.
        let top = MAX - u(129_639_935) - u(1) - u(499_999_999);
        assert_eq!(top % WAD_RAY_RATIO, u(500_000_000));
        assert_eq!(ray_to_wad(top), top / WAD_RAY_RATIO + u(1));
    }

    #[test]
    fn wad_to_ray_values() {
        assert_eq!(wad_to_ray(WAD), Some(RAY));
        assert_eq!(wad_to_ray(u(0)), Some(u(0)));
        assert_eq!(wad_to_ray(u(1)), Some(WAD_RAY_RATIO));
        let limit = MAX / WAD_RAY_RATIO;
        assert_eq!(wad_to_ray(limit), Some(limit * WAD_RAY_RATIO));
        assert_eq!(wad_to_ray(limit + u(1)), None);
        assert_eq!(wad_to_ray(MAX), None);
    }
}
