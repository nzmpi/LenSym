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

//! Wad approximation of `e^x` used by the AdaptiveCurveIrm.
//!
//! Port of Morpho Blue (morpho-org/morpho-blue, Morpho Labs)
//! `src/periphery/adaptive-curve-irm/libraries/ExpLib.sol` at commit
//! e9df9fba6288dec1323ad10d57e915f9089098ec
//! <https://github.com/morpho-org/morpho-blue/blob/e9df9fba6288dec1323ad10d57e915f9089098ec/src/periphery/adaptive-curve-irm/libraries/ExpLib.sol>,
//! MIT (notice above). Line numbers below refer to that file.

use ruint::uint;

use crate::I256;
use crate::adaptive_curve_irm::WAD_INT;

const LN_2: i128 = 693_147_180_559_945_309;
/// `LN_2_INT` (L12): ln(2) in wad.
pub const LN_2_INT: I256 = I256::from_i128(LN_2);
/// `LN_WEI_INT` (L15): ln(1e-18) in wad.
pub const LN_WEI_INT: I256 = I256::from_i128(-41_446_531_673_892_822_312);
/// `WEXP_UPPER_BOUND` (L19).
pub const WEXP_UPPER_BOUND: I256 = I256::from_i128(93_859_467_695_000_404_319);
/// `WEXP_UPPER_VALUE` (L22).
pub const WEXP_UPPER_VALUE: I256 = I256::from_raw(uint!(
    57_716_089_161_558_943_949_701_069_502_944_508_345_128_422_502_756_744_429_568_U256
));

/// `wExp` (L25). Never reverts: the Solidity body is `unchecked`, so this uses wrapping
/// operations (no wrap can happen once `x` is inside the bounds, L35-41).
pub fn w_exp(x: I256) -> I256 {
    // L28
    if x < LN_WEI_INT {
        return I256::ZERO;
    }
    // L30
    if x >= WEXP_UPPER_BOUND {
        return WEXP_UPPER_VALUE;
    }
    // L34: `LN_2_INT / 2` is truncated, as in Solidity.
    let rounding_adjustment = I256::from_i128(if x.is_negative() {
        -(LN_2 / 2)
    } else {
        LN_2 / 2
    });
    // L36
    let q = x.wrapping_add(rounding_adjustment).wrapping_div(LN_2_INT);
    // L38
    let r = x.wrapping_sub(q.wrapping_mul(LN_2_INT));
    // L42
    let two = I256::from_i128(2);
    let exp_r = WAD_INT
        .wrapping_add(r)
        .wrapping_add(r.wrapping_mul(r).wrapping_div(WAD_INT).wrapping_div(two));
    // L45-46. |q| <= 136 inside the bounds, so its low limb is its value.
    if !q.is_negative() {
        exp_r.wrapping_shl(q.into_raw().as_limbs()[0] as usize)
    } else {
        exp_r.sar(q.wrapping_neg().into_raw().as_limbs()[0] as usize)
    }
}
