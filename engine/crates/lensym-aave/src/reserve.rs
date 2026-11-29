//! Reserve state: indexes, rates, treasury accrual, virtual balance and deficit.
//!
//! Based on aave-dao/aave-v3-origin v3.7.0 (BUSL-1.1), (c) 2026 Aave DAO:
//! `src/contracts/protocol/libraries/logic/ReserveLogic.sol`
//! <https://github.com/aave-dao/aave-v3-origin/blob/v3.7.0/src/contracts/protocol/libraries/logic/ReserveLogic.sol>
//! (tag commit cff15de6d1271b0c800fc001f4aea4c263e8a597). Line numbers below refer to that file.
//!
//! Aave copies the reserve into a `ReserveCache` and writes back; here the struct is mutated
//! in place, which is equivalent because every `next*` cache field equals the stored value
//! once written (the scaled debt total is kept in sync with every mint and burn).
//! shortcut: SafeCast `toUint120` (token balance mints/burns/transfers, in `pool.rs`) and `toUint128`
//! (indexes, rates, virtual balance, deficit, accruedToTreasury) reverts are not reproduced; they need
//! values above 2^120 (1.3e36), far beyond any scenario.

use lensym_math::U256;
use lensym_math::math_utils::{calculate_compounded_interest, calculate_linear_interest};
use lensym_math::percentage::percent_mul;
use lensym_math::wad_ray::{RAY, ray_mul, ray_mul_floor};

use crate::rates::{CalculateInterestRatesParams, InterestRateData, calculate_interest_rates};
use crate::token_math::{a_token_mint_scaled, v_token_balance};

/// The `DataTypes.ReserveData` fields the model uses, plus the aToken and variable debt token
/// scaled total supplies. Timestamps are seconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReserveData {
    pub liquidity_index: U256,
    pub variable_borrow_index: U256,
    pub current_liquidity_rate: U256,
    pub current_variable_borrow_rate: U256,
    pub last_update_timestamp: u64,
    /// Scaled aTokens owed to the treasury, not minted yet.
    pub accrued_to_treasury: U256,
    pub virtual_underlying_balance: U256,
    /// Debt written off as bad debt, in token units.
    pub deficit: U256,
    /// `AToken.scaledTotalSupply()`.
    pub scaled_a_token_supply: U256,
    /// `VariableDebtToken.scaledTotalSupply()`.
    pub scaled_variable_debt: U256,
}

impl Default for ReserveData {
    /// `init` (L109): both indexes start at one ray; everything else is zero.
    fn default() -> Self {
        Self {
            liquidity_index: RAY,
            variable_borrow_index: RAY,
            current_liquidity_rate: U256::ZERO,
            current_variable_borrow_rate: U256::ZERO,
            last_update_timestamp: 0,
            accrued_to_treasury: U256::ZERO,
            virtual_underlying_balance: U256::ZERO,
            deficit: U256::ZERO,
            scaled_a_token_supply: U256::ZERO,
            scaled_variable_debt: U256::ZERO,
        }
    }
}

impl ReserveData {
    /// `getNormalizedIncome` (L39) at `now`, without writing.
    pub fn normalized_income(&self, now: u64) -> Option<U256> {
        if self.last_update_timestamp == now {
            return Some(self.liquidity_index);
        }
        ray_mul(
            calculate_linear_interest(
                self.current_liquidity_rate,
                self.last_update_timestamp,
                now,
            )?,
            self.liquidity_index,
        )
    }

    /// `getNormalizedDebt` (L63) at `now`, without writing.
    pub fn normalized_debt(&self, now: u64) -> Option<U256> {
        if self.last_update_timestamp == now {
            return Some(self.variable_borrow_index);
        }
        ray_mul(
            calculate_compounded_interest(
                self.current_variable_borrow_rate,
                self.last_update_timestamp,
                now,
            )?,
            self.variable_borrow_index,
        )
    }

    /// `updateState` (L85): `_updateIndexes` then `_accrueToTreasury`, once per timestamp.
    pub fn update_state(&mut self, now: u64, reserve_factor: U256) -> Option<()> {
        if self.last_update_timestamp == now {
            return Some(());
        }
        let curr_variable_borrow_index = self.variable_borrow_index;

        // _updateIndexes (L211): the supply side only moves while it earns, the debt side only
        // while there is debt (a non-zero base rate alone must not move it).
        if !self.current_liquidity_rate.is_zero() {
            self.liquidity_index = ray_mul(
                calculate_linear_interest(
                    self.current_liquidity_rate,
                    self.last_update_timestamp,
                    now,
                )?,
                self.liquidity_index,
            )?;
        }
        if !self.scaled_variable_debt.is_zero() {
            self.variable_borrow_index = ray_mul(
                calculate_compounded_interest(
                    self.current_variable_borrow_rate,
                    self.last_update_timestamp,
                    now,
                )?,
                self.variable_borrow_index,
            )?;
        }

        // _accrueToTreasury (L183): the reserve factor's share of the debt accrued since the last
        // update, rounded down, credited as scaled aTokens at the new liquidity index.
        if !reserve_factor.is_zero() {
            let total_debt_accrued = ray_mul_floor(
                self.scaled_variable_debt,
                self.variable_borrow_index - curr_variable_borrow_index,
            )?;
            let amount_to_mint = percent_mul(total_debt_accrued, reserve_factor)?;
            if !amount_to_mint.is_zero() {
                self.accrued_to_treasury = self
                    .accrued_to_treasury
                    .checked_add(a_token_mint_scaled(amount_to_mint, self.liquidity_index)?)?;
            }
        }

        self.last_update_timestamp = now;
        Some(())
    }

    /// `updateInterestRatesAndVirtualBalance` (L130): new rates from the strategy, then the
    /// virtual balance moves by `added - taken` (taking more than it holds reverts).
    pub fn update_interest_rates_and_virtual_balance(
        &mut self,
        rate_data: &InterestRateData,
        reserve_factor: U256,
        liquidity_added: U256,
        liquidity_taken: U256,
    ) -> Option<()> {
        let total_variable_debt =
            v_token_balance(self.scaled_variable_debt, self.variable_borrow_index)?;
        let (liquidity_rate, variable_rate) = calculate_interest_rates(
            &CalculateInterestRatesParams {
                unbacked: self.deficit,
                liquidity_added,
                liquidity_taken,
                total_debt: total_variable_debt,
                reserve_factor,
                virtual_underlying_balance: self.virtual_underlying_balance,
            },
            rate_data,
        )?;
        self.current_liquidity_rate = liquidity_rate;
        self.current_variable_borrow_rate = variable_rate;
        self.virtual_underlying_balance = self
            .virtual_underlying_balance
            .checked_add(liquidity_added)?
            .checked_sub(liquidity_taken)?;
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(x: u128) -> U256 {
        U256::from(x)
    }

    const YEAR: u64 = 31_536_000;

    /// 1000 tokens (6 decimals) of scaled debt at 10% variable / 5% liquidity rate.
    fn reserve() -> ReserveData {
        ReserveData {
            current_liquidity_rate: u(50_000_000_000_000_000_000_000_000),
            current_variable_borrow_rate: u(100_000_000_000_000_000_000_000_000),
            scaled_variable_debt: u(1_000_000_000),
            scaled_a_token_supply: u(2_000_000_000),
            ..Default::default()
        }
    }

    #[test]
    fn update_state_moves_indexes_and_accrues_to_treasury() {
        let mut r = reserve();
        r.update_state(YEAR, u(1000)).unwrap();
        // Linear: RAY + 5e25 * YEAR / YEAR = 1.05e27, times the old index (RAY).
        assert_eq!(r.liquidity_index, u(1_050_000_000_000_000_000_000_000_000));
        // Compounded at 10% for a year = 1_105_166_666_666_666_666_666_666_667 (see
        // lensym_math::math_utils tests), times RAY.
        assert_eq!(
            r.variable_borrow_index,
            u(1_105_166_666_666_666_666_666_666_667)
        );
        // Debt accrued = floor(1e9 * 105_166_666_666_666_666_666_666_667 / 1e27) = 105_166_666;
        // 10% of it, half up = 10_516_667; scaled at 1.05: floor(10_516_667e27 / 1.05e27) = 10_015_873.
        assert_eq!(r.accrued_to_treasury, u(10_015_873));
        assert_eq!(r.last_update_timestamp, YEAR);
    }

    #[test]
    fn update_state_is_once_per_timestamp() {
        let mut r = reserve();
        r.update_state(YEAR, u(1000)).unwrap();
        let once = r.clone();
        r.update_state(YEAR, u(1000)).unwrap();
        assert_eq!(r, once);
    }

    #[test]
    fn no_debt_keeps_the_borrow_index_and_no_rate_keeps_the_liquidity_index() {
        let mut r = ReserveData {
            current_variable_borrow_rate: u(100_000_000_000_000_000_000_000_000),
            ..Default::default()
        };
        r.update_state(YEAR, u(1000)).unwrap();
        assert_eq!(r.liquidity_index, RAY);
        assert_eq!(r.variable_borrow_index, RAY);
        assert_eq!(r.accrued_to_treasury, U256::ZERO);
        assert_eq!(r.last_update_timestamp, YEAR);
    }

    #[test]
    fn normalized_views_match_update_state() {
        let r = reserve();
        let mut updated = r.clone();
        updated.update_state(YEAR, U256::ZERO).unwrap();
        assert_eq!(r.normalized_income(YEAR), Some(updated.liquidity_index));
        assert_eq!(r.normalized_debt(YEAR), Some(updated.variable_borrow_index));
    }

    #[test]
    fn virtual_balance_cannot_go_negative() {
        let mut r = ReserveData::default();
        let data = InterestRateData {
            optimal_usage_ratio: 8000,
            ..Default::default()
        };
        assert_eq!(
            r.update_interest_rates_and_virtual_balance(&data, U256::ZERO, U256::ZERO, u(1)),
            None
        );
        r.update_interest_rates_and_virtual_balance(&data, U256::ZERO, u(5), U256::ZERO)
            .unwrap();
        assert_eq!(r.virtual_underlying_balance, u(5));
    }
}
