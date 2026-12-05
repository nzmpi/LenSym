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

//! Unsigned wad (1e18) fixed-point maths.
//!
//! Port of Morpho Blue (morpho-org/morpho-blue, Morpho Labs) `src/libraries/MathLib.sol` at
//! commit e9df9fba6288dec1323ad10d57e915f9089098ec
//! <https://github.com/morpho-org/morpho-blue/blob/e9df9fba6288dec1323ad10d57e915f9089098ec/src/libraries/MathLib.sol>,
//! MIT (notice above). Line numbers below refer to that file.

use ruint::uint;

use crate::U256;

/// `WAD` (L4).
pub const WAD: U256 = uint!(1_000_000_000_000_000_000_U256);

/// `wMulDown` (L12): `x * y / WAD` rounded down. `None` if `x * y` overflows.
pub fn w_mul_down(x: U256, y: U256) -> Option<U256> {
    mul_div_down(x, y, WAD)
}

/// `wDivDown` (L17): `x * WAD / y` rounded down. `None` if `y == 0` or `x * WAD` overflows.
pub fn w_div_down(x: U256, y: U256) -> Option<U256> {
    mul_div_down(x, WAD, y)
}

/// `wDivUp` (L22): `x * WAD / y` rounded up. `None` if `y == 0` or `x * WAD + y - 1` overflows.
pub fn w_div_up(x: U256, y: U256) -> Option<U256> {
    mul_div_up(x, WAD, y)
}

/// `mulDivDown` (L27): `(x * y) / d`. `None` if `x * y` overflows or `d == 0`.
pub fn mul_div_down(x: U256, y: U256, d: U256) -> Option<U256> {
    x.checked_mul(y)?.checked_div(d)
}

/// `mulDivUp` (L32): `(x * y + (d - 1)) / d`. `None` if `d == 0` (`d - 1` underflows) or
/// `x * y + (d - 1)` overflows.
pub fn mul_div_up(x: U256, y: U256, d: U256) -> Option<U256> {
    x.checked_mul(y)?
        .checked_add(d.checked_sub(U256::ONE)?)?
        .checked_div(d)
}

/// `wTaylorCompounded` (L38): `e^(x * n) - 1` in wad, from the first three Taylor terms
/// (L39-43). `None` if any step overflows.
pub fn w_taylor_compounded(x: U256, n: U256) -> Option<U256> {
    let first_term = x.checked_mul(n)?;
    let second_term = mul_div_down(first_term, first_term, U256::from(2) * WAD)?;
    let third_term = mul_div_down(second_term, first_term, U256::from(3) * WAD)?;
    first_term.checked_add(second_term)?.checked_add(third_term)
}
