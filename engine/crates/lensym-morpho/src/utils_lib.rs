// MIT License
//
// Copyright (c) 2023-2026 Morpho Association
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

//! Morpho's integer helpers.
//!
//! Port of Morpho Blue (morpho-org/morpho-blue, Morpho Labs) `src/libraries/UtilsLib.sol` at
//! commit e9df9fba6288dec1323ad10d57e915f9089098ec
//! <https://github.com/morpho-org/morpho-blue/blob/e9df9fba6288dec1323ad10d57e915f9089098ec/src/libraries/UtilsLib.sol>,
//! MIT (notice above). Line numbers below refer to that file. The assembly bodies are replaced
//! by the plain operations they compute.

use crate::U256;

/// `exactlyOneZero` (L13): `xor(iszero(x), iszero(y))`.
pub fn exactly_one_zero(x: U256, y: U256) -> bool {
    x.is_zero() != y.is_zero()
}

/// `min` (L20).
pub fn min(x: U256, y: U256) -> U256 {
    x.min(y)
}

/// `toUint128` (L27). `None` where Solidity reverts with `ErrorsLib.MAX_UINT128_EXCEEDED`.
pub fn to_uint128(x: U256) -> Option<u128> {
    u128::try_from(x).ok()
}

/// `zeroFloorSub` (L33): `max(0, x - y)`, `mul(gt(x, y), sub(x, y))`.
pub fn zero_floor_sub(x: U256, y: U256) -> U256 {
    x.saturating_sub(y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        let (z, one, max) = (U256::ZERO, U256::ONE, U256::MAX);
        assert!(!exactly_one_zero(z, z));
        assert!(exactly_one_zero(z, one) && exactly_one_zero(max, z));
        assert!(!exactly_one_zero(one, max));
        assert_eq!(min(one, max), one);
        assert_eq!(min(max, one), one);
        assert_eq!(to_uint128(U256::from(u128::MAX)), Some(u128::MAX));
        assert_eq!(to_uint128(U256::from(u128::MAX) + one), None);
        assert_eq!(zero_floor_sub(one, max), z);
        assert_eq!(zero_floor_sub(max, one), max - one);
        assert_eq!(zero_floor_sub(one, one), z);
    }
}
