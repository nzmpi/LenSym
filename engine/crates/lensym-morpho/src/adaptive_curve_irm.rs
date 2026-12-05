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

//! The AdaptiveCurveIrm borrow-rate maths, with its fixed constants.
//!
//! Port of Morpho Blue (morpho-org/morpho-blue, Morpho Labs) at commit
//! e9df9fba6288dec1323ad10d57e915f9089098ec, MIT (notice above), from these files under
//! `src/periphery/adaptive-curve-irm/` (<https://github.com/morpho-org/morpho-blue/tree/e9df9fba6288dec1323ad10d57e915f9089098ec/src/periphery/adaptive-curve-irm>):
//! - `libraries/AdaptiveCurveIrmLib.sol` (`IrmLib Lxx` below): `_borrowRate`, `_curve`,
//!   `_newRateAtTarget`. They are the same code as the private functions of
//!   `AdaptiveCurveIrm.sol` (L76-149), which Morpho calls.
//! - `libraries/ConstantsLib.sol` (`Constants Lxx`), `libraries/MathLib.sol` (`MathLib Lxx`),
//!   `libraries/UtilsLib.sol` (`UtilsLib Lxx`).

use crate::exp_lib::w_exp;
use crate::math_lib::{WAD, w_div_down};
use crate::{I256, U256};

/// `WAD_INT` (MathLib L6).
pub const WAD_INT: I256 = I256::from_raw(WAD);

const YEAR: i128 = 365 * 24 * 60 * 60;
/// `CURVE_STEEPNESS` (Constants L10): 4.
pub const CURVE_STEEPNESS: I256 = I256::from_i128(4_000_000_000_000_000_000);
/// `ADJUSTMENT_SPEED` (Constants L16): 50/year, per second.
pub const ADJUSTMENT_SPEED: I256 = I256::from_i128(50_000_000_000_000_000_000 / YEAR);
/// `TARGET_UTILIZATION` (Constants L20): 90%.
pub const TARGET_UTILIZATION: I256 = I256::from_i128(900_000_000_000_000_000);
/// `INITIAL_RATE_AT_TARGET` (Constants L24): 4%/year, per second.
pub const INITIAL_RATE_AT_TARGET: I256 = I256::from_i128(40_000_000_000_000_000 / YEAR);
/// `MIN_RATE_AT_TARGET` (Constants L28): 0.1%/year, per second.
pub const MIN_RATE_AT_TARGET: I256 = I256::from_i128(1_000_000_000_000_000 / YEAR);
/// `MAX_RATE_AT_TARGET` (Constants L32): 200%/year, per second.
pub const MAX_RATE_AT_TARGET: I256 = I256::from_i128(2_000_000_000_000_000_000 / YEAR);

/// `wMulToZero` (MathLib L14): `(x * y) / WAD_INT`, rounded towards zero. `None` on overflow.
pub fn w_mul_to_zero(x: I256, y: I256) -> Option<I256> {
    x.checked_mul(y)?.checked_div(WAD_INT)
}

/// `wDivToZero` (MathLib L19): `(x * WAD_INT) / y`, rounded towards zero. `None` on overflow
/// or `y == 0`.
pub fn w_div_to_zero(x: I256, y: I256) -> Option<I256> {
    x.checked_mul(WAD_INT)?.checked_div(y)
}

/// `bound` (UtilsLib L11): `max(min(x, high), low)`; returns `low` if `low > high`.
pub fn bound(x: I256, low: I256, high: I256) -> I256 {
    let z = if high < x { high } else { x };
    if low > z { low } else { z }
}

/// `_borrowRate` (IrmLib L71): `(avgRate, endRateAtTarget)` for a market with
/// `totalSupplyAssets`, `totalBorrowAssets` and `lastUpdate` (the `Market` fields read, all
/// `uint128` there) at `timestamp` (`block.timestamp`), given the stored `startRateAtTarget`
/// (`0` = first interaction). `None` where Solidity reverts (e.g. `timestamp < lastUpdate` once
/// a rate is stored).
pub fn borrow_rate(
    start_rate_at_target: I256,
    total_supply_assets: u128,
    total_borrow_assets: u128,
    last_update: u128,
    timestamp: U256,
) -> Option<(U256, I256)> {
    // L77-78; the `int256` cast is unchecked in Solidity, hence `from_raw`.
    let utilization = I256::from_raw(if total_supply_assets > 0 {
        w_div_down(
            U256::from(total_borrow_assets),
            U256::from(total_supply_assets),
        )?
    } else {
        U256::ZERO
    });
    // L80-82
    let err_norm_factor = if utilization > TARGET_UTILIZATION {
        WAD_INT.checked_sub(TARGET_UTILIZATION)?
    } else {
        TARGET_UTILIZATION
    };
    // L83
    let err = w_div_to_zero(
        utilization.checked_sub(TARGET_UTILIZATION)?,
        err_norm_factor,
    )?;

    let (avg_rate_at_target, end_rate_at_target) = if start_rate_at_target == I256::ZERO {
        // L90-93
        (INITIAL_RATE_AT_TARGET, INITIAL_RATE_AT_TARGET)
    } else {
        // L97
        let speed = w_mul_to_zero(ADJUSTMENT_SPEED, err)?;
        // L100; the `int256` cast is unchecked.
        let elapsed = I256::from_raw(timestamp.checked_sub(U256::from(last_update))?);
        // L101
        let linear_adaptation = speed.checked_mul(elapsed)?;
        if linear_adaptation == I256::ZERO {
            // L103-106
            (start_rate_at_target, start_rate_at_target)
        } else {
            // L121-123
            let end = new_rate_at_target(start_rate_at_target, linear_adaptation)?;
            let mid = new_rate_at_target(
                start_rate_at_target,
                linear_adaptation.checked_div(I256::from_i128(2))?,
            )?;
            let avg = start_rate_at_target
                .checked_add(end)?
                .checked_add(I256::from_i128(2).checked_mul(mid)?)?
                .checked_div(I256::from_i128(4))?;
            (avg, end)
        }
    };
    // L128; the `uint256` cast is unchecked.
    Some((
        curve(avg_rate_at_target, err)?.into_raw(),
        end_rate_at_target,
    ))
}

/// `_curve` (IrmLib L135): `((1 - 1/C) * err + 1) * rateAtTarget` if `err < 0`, else
/// `((C - 1) * err + 1) * rateAtTarget`. `None` on overflow.
pub fn curve(rate_at_target: I256, err: I256) -> Option<I256> {
    // L137
    let coeff = if err.is_negative() {
        WAD_INT.checked_sub(w_div_to_zero(WAD_INT, CURVE_STEEPNESS)?)?
    } else {
        CURVE_STEEPNESS.checked_sub(WAD_INT)?
    };
    // L139
    w_mul_to_zero(
        w_mul_to_zero(coeff, err)?.checked_add(WAD_INT)?,
        rate_at_target,
    )
}

/// `_newRateAtTarget` (IrmLib L144): `startRateAtTarget * wExp(linearAdaptation)`, bounded to
/// `[MIN_RATE_AT_TARGET, MAX_RATE_AT_TARGET]`. `None` if the product overflows.
pub fn new_rate_at_target(start_rate_at_target: I256, linear_adaptation: I256) -> Option<I256> {
    // L146-147
    Some(bound(
        w_mul_to_zero(start_rate_at_target, w_exp(linear_adaptation))?,
        MIN_RATE_AT_TARGET,
        MAX_RATE_AT_TARGET,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants() {
        // README of contracts/morpho/vectors: initial rate at target 1268391679 per second.
        assert_eq!(INITIAL_RATE_AT_TARGET, I256::from_i128(1_268_391_679));
        assert_eq!(MIN_RATE_AT_TARGET, I256::from_i128(31_709_791));
        assert_eq!(MAX_RATE_AT_TARGET, I256::from_i128(63_419_583_967));
        assert_eq!(ADJUSTMENT_SPEED, I256::from_i128(1_585_489_599_188));
    }

    #[test]
    fn bound_returns_low_when_inverted() {
        let i = I256::from_i128;
        assert_eq!(bound(i(5), i(0), i(10)), i(5));
        assert_eq!(bound(i(-5), i(0), i(10)), i(0));
        assert_eq!(bound(i(50), i(0), i(10)), i(10));
        assert_eq!(bound(i(5), i(10), i(0)), i(10));
    }
}
