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

//! Conversions between assets and shares, with virtual shares and assets.
//!
//! Port of Morpho Blue (morpho-org/morpho-blue, Morpho Labs) `src/libraries/SharesMathLib.sol`
//! at commit e9df9fba6288dec1323ad10d57e915f9089098ec
//! <https://github.com/morpho-org/morpho-blue/blob/e9df9fba6288dec1323ad10d57e915f9089098ec/src/libraries/SharesMathLib.sol>,
//! MIT (notice above). Line numbers below refer to that file.

use ruint::uint;

use crate::U256;
use crate::math_lib::{mul_div_down, mul_div_up};

/// `VIRTUAL_SHARES` (L20).
pub const VIRTUAL_SHARES: U256 = uint!(1_000_000_U256);
/// `VIRTUAL_ASSETS` (L24).
pub const VIRTUAL_ASSETS: U256 = U256::ONE;

/// `toSharesDown` (L27): `assets * (totalShares + VIRTUAL_SHARES) / (totalAssets + VIRTUAL_ASSETS)`
/// rounded down. `None` where Solidity reverts (an addition or the product overflows).
pub fn to_shares_down(assets: U256, total_assets: U256, total_shares: U256) -> Option<U256> {
    mul_div_down(
        assets,
        total_shares.checked_add(VIRTUAL_SHARES)?,
        total_assets.checked_add(VIRTUAL_ASSETS)?,
    )
}

/// `toAssetsDown` (L32): `shares * (totalAssets + VIRTUAL_ASSETS) / (totalShares + VIRTUAL_SHARES)`
/// rounded down. `None` where Solidity reverts.
pub fn to_assets_down(shares: U256, total_assets: U256, total_shares: U256) -> Option<U256> {
    mul_div_down(
        shares,
        total_assets.checked_add(VIRTUAL_ASSETS)?,
        total_shares.checked_add(VIRTUAL_SHARES)?,
    )
}

/// `toSharesUp` (L37): as [`to_shares_down`], rounded up. `None` where Solidity reverts.
pub fn to_shares_up(assets: U256, total_assets: U256, total_shares: U256) -> Option<U256> {
    mul_div_up(
        assets,
        total_shares.checked_add(VIRTUAL_SHARES)?,
        total_assets.checked_add(VIRTUAL_ASSETS)?,
    )
}

/// `toAssetsUp` (L42): as [`to_assets_down`], rounded up. `None` where Solidity reverts.
pub fn to_assets_up(shares: U256, total_assets: U256, total_shares: U256) -> Option<U256> {
    mul_div_up(
        shares,
        total_assets.checked_add(VIRTUAL_ASSETS)?,
        total_shares.checked_add(VIRTUAL_SHARES)?,
    )
}
