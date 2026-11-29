//! Scaled <-> unscaled token amounts, with the rounding that always favours the protocol.
//!
//! Based on aave-dao/aave-v3-origin v3.7.0 (BUSL-1.1), (c) 2026 Aave DAO:
//! `src/contracts/protocol/libraries/helpers/TokenMath.sol`
//! <https://github.com/aave-dao/aave-v3-origin/blob/v3.7.0/src/contracts/protocol/libraries/helpers/TokenMath.sol>
//! (tag commit cff15de6d1271b0c800fc001f4aea4c263e8a597). Line numbers below refer to that file.

use lensym_math::U256;
use lensym_math::wad_ray::{ray_div_ceil, ray_div_floor, ray_mul_ceil, ray_mul_floor};

/// `getATokenMintScaledAmount` (L24): `amount.rayDivFloor(liquidityIndex)`.
pub fn a_token_mint_scaled(amount: U256, liquidity_index: U256) -> Option<U256> {
    ray_div_floor(amount, liquidity_index)
}

/// `getATokenBurnScaledAmount` (L38) and `getATokenTransferScaledAmount` (L52), which are
/// identical: `amount.rayDivCeil(liquidityIndex)`.
pub fn a_token_burn_scaled(amount: U256, liquidity_index: U256) -> Option<U256> {
    ray_div_ceil(amount, liquidity_index)
}

/// `getATokenBalance` (L66): `scaledAmount.rayMulFloor(liquidityIndex)`.
pub fn a_token_balance(scaled: U256, liquidity_index: U256) -> Option<U256> {
    ray_mul_floor(scaled, liquidity_index)
}

/// `getVTokenMintScaledAmount` (L80): `amount.rayDivCeil(variableBorrowIndex)`.
pub fn v_token_mint_scaled(amount: U256, variable_borrow_index: U256) -> Option<U256> {
    ray_div_ceil(amount, variable_borrow_index)
}

/// `getVTokenBurnScaledAmount` (L94): `amount.rayDivFloor(variableBorrowIndex)`.
pub fn v_token_burn_scaled(amount: U256, variable_borrow_index: U256) -> Option<U256> {
    ray_div_floor(amount, variable_borrow_index)
}

/// `getVTokenBalance` (L108): `scaledAmount.rayMulCeil(variableBorrowIndex)`.
pub fn v_token_balance(scaled: U256, variable_borrow_index: U256) -> Option<U256> {
    ray_mul_ceil(scaled, variable_borrow_index)
}
