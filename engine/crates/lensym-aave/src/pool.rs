//! The Aave v3 pool: reserves, account balances and the operations of [`Protocol`].
//!
//! Based on aave-dao/aave-v3-origin v3.7.0 (BUSL-1.1), (c) 2026 Aave DAO, tag commit
//! cff15de6d1271b0c800fc001f4aea4c263e8a597, files under `src/contracts/`:
//! - `protocol/libraries/logic/SupplyLogic.sol` (`executeSupply` L40, `executeWithdraw` L106)
//! - `protocol/libraries/logic/BorrowLogic.sol` (`executeBorrow` L41, `executeRepay` L126)
//! - `protocol/libraries/logic/LiquidationLogic.sol` (`executeLiquidationCall` L166,
//!   `_burnCollateralATokens` L469, `_burnDebtTokens` L506, `_burnBadDebt` L636)
//! - `protocol/libraries/logic/ValidationLogic.sol` (`validateSupply` L39, `validateWithdraw` L72,
//!   `validateBorrow` L103, `validateRepay` L167, `validateLiquidationCall` L253,
//!   `validateHFAndLtv` L346, `validateHFAndLtvzero` L398)
//! - `protocol/libraries/logic/PoolLogic.sol` (`executeSyncIndexesState` L65, `executeSyncRatesState` L77)
//! - `protocol/tokenization/base/ScaledBalanceTokenBase.sol` (`_mintScaled` L69, `_burnScaled` L105)
//! - `protocol/pool/PoolConfigurator.sol` (`configureReserveAsCollateral` L118,
//!   `setReserveFactor` L273, `setLiquidationProtocolFee` L315)
//!
//! Every reserve is active, unpaused, unfrozen and borrowable; there is no e-mode, isolation,
//! siloed borrowing, cap, flash loan or liquidation grace period. Liquidators always receive
//! the underlying (`receiveAToken = false`). Aave's per-user `isBorrowing` flag is not stored:
//! it always equals "scaled debt is non-zero" here, because every mint is non-zero and the
//! flag is cleared exactly when a burn empties the balance.

use std::collections::BTreeMap;

use lensym_math::U256;
use lensym_math::math_utils::mul_div_ceil;
use lensym_math::percentage::{PERCENTAGE_FACTOR, percent_div_ceil, percent_mul};

use crate::generic::{AccountReserve, calculate_user_account_data};
use crate::liquidation::{
    HEALTH_FACTOR_LIQUIDATION_THRESHOLD, calculate_available_collateral_to_liquidate,
    collateral_depletion, leaves_dust, max_liquidatable_debt,
};
use crate::rates::InterestRateData;
use crate::reserve::ReserveData;
use crate::token_math::{
    a_token_balance, a_token_burn_scaled, a_token_mint_scaled, v_token_balance,
    v_token_burn_scaled, v_token_mint_scaled,
};
use crate::{
    AccountData, AccountId, Error, Liquidation, MarketAssets, MarketState, Position, Protocol,
    ReserveId,
};

/// A reserve's risk configuration. Percentages in bps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReserveConfig {
    pub decimals: u8,
    pub ltv: u32,
    pub liquidation_threshold: u32,
    /// Includes the 100% principal (10500 = 5% bonus); 0 when not a collateral.
    pub liquidation_bonus: u32,
    pub reserve_factor: u32,
    /// The treasury's share of the liquidation bonus.
    pub liquidation_protocol_fee: u32,
    pub rate_strategy: InterestRateData,
}

impl ReserveConfig {
    /// The PoolConfigurator checks for these values. Returns `10^decimals`.
    fn validate(&self) -> Result<U256, Error> {
        let (ltv, lt, bonus) = (
            U256::from(self.ltv),
            U256::from(self.liquidation_threshold),
            U256::from(self.liquidation_bonus),
        );
        // configureReserveAsCollateral (L118).
        if ltv > lt {
            return Err(Error::InvalidReserveParams);
        }
        if lt.is_zero() {
            if !bonus.is_zero() {
                return Err(Error::InvalidReserveParams);
            }
        } else if bonus <= PERCENTAGE_FACTOR
            || percent_mul(lt, bonus).ok_or(Error::Math)? > PERCENTAGE_FACTOR
        {
            return Err(Error::InvalidReserveParams);
        }
        // setReserveFactor (L273), setLiquidationProtocolFee (L315).
        if U256::from(self.reserve_factor) > PERCENTAGE_FACTOR {
            return Err(Error::InvalidReserveFactor);
        }
        if U256::from(self.liquidation_protocol_fee) > PERCENTAGE_FACTOR {
            return Err(Error::InvalidLiquidationProtocolFee);
        }
        self.rate_strategy.validate()?;
        U256::from(10)
            .checked_pow(U256::from(self.decimals))
            .ok_or(Error::InvalidDecimals)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reserve {
    pub config: ReserveConfig,
    /// `10^decimals`.
    pub unit: U256,
    pub data: ReserveData,
    /// The treasury's minted scaled aToken balance (liquidation protocol fees). Reserve-factor
    /// income stays in `data.accrued_to_treasury` until `mintToTreasury`, which the model
    /// does not call.
    pub treasury_scaled: U256,
}

impl Reserve {
    fn reserve_factor(&self) -> U256 {
        U256::from(self.config.reserve_factor)
    }

    fn update_state(&mut self, now: u64) -> Result<(), Error> {
        let rf = self.reserve_factor();
        self.data.update_state(now, rf).ok_or(Error::Math)
    }

    fn update_rates(&mut self, added: U256, taken: U256) -> Result<(), Error> {
        let rf = self.reserve_factor();
        self.data
            .update_interest_rates_and_virtual_balance(&self.config.rate_strategy, rf, added, taken)
            .ok_or(Error::Math)
    }
}

/// One account's position in one reserve.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserReserve {
    pub scaled_a_token: U256,
    pub scaled_debt: U256,
    /// `UserConfiguration.isUsingAsCollateral`.
    pub collateral: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AavePool {
    reserves: Vec<Reserve>,
    users: BTreeMap<AccountId, Vec<UserReserve>>,
}

/// Aave runs on `block.timestamp` seconds; the engine on ms. Interest accrues per whole second,
/// so events in the same second see the same indexes, as transactions in one block do.
fn block_timestamp(now_ms: u64) -> u64 {
    now_ms / 1000
}

fn math<T>(v: Option<T>) -> Result<T, Error> {
    v.ok_or(Error::Math)
}

impl AavePool {
    /// Empty reserves (indexes at one ray), in [`ReserveId`] order.
    pub fn new(configs: Vec<ReserveConfig>) -> Result<Self, Error> {
        let reserves = configs
            .into_iter()
            .map(|config| {
                Ok(Reserve {
                    unit: config.validate()?,
                    config,
                    data: ReserveData::default(),
                    treasury_scaled: U256::ZERO,
                })
            })
            .collect::<Result<_, Error>>()?;
        Ok(Self {
            reserves,
            users: BTreeMap::new(),
        })
    }

    pub fn reserves(&self) -> &[Reserve] {
        &self.reserves
    }

    /// The account's positions, one per reserve; `None` if it never interacted.
    pub fn user(&self, account: AccountId) -> Option<&[UserReserve]> {
        self.users.get(&account).map(Vec::as_slice)
    }

    /// `PoolLogic.executeGetUserAccountData`.
    pub fn account_data(
        &self,
        now_ms: u64,
        account: AccountId,
        prices: &[U256],
    ) -> Result<AccountData, Error> {
        self.account_data_at(block_timestamp(now_ms), account, prices)
    }

    /// (liquidity index, debt index) of `reserve` at `now_ms`, saturating on overflow (only
    /// reachable with absurd rates).
    fn indexes(&self, now_ms: u64, reserve: ReserveId) -> (U256, U256) {
        let (d, now) = (&self.reserves[reserve].data, block_timestamp(now_ms));
        (
            d.normalized_income(now).unwrap_or(U256::MAX),
            d.normalized_debt(now).unwrap_or(U256::MAX),
        )
    }

    fn check_reserve(&self, id: ReserveId) -> Result<(), Error> {
        if id < self.reserves.len() {
            Ok(())
        } else {
            Err(Error::UnknownReserve)
        }
    }

    fn user_mut(&mut self, account: AccountId) -> &mut Vec<UserReserve> {
        let n = self.reserves.len();
        self.users
            .entry(account)
            .or_insert_with(|| vec![UserReserve::default(); n])
    }

    /// Runs `f` as one transaction: on error, the reserves and these accounts are restored.
    fn atomic<T>(
        &mut self,
        accounts: &[AccountId],
        f: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let reserves = self.reserves.clone();
        let users: Vec<_> = accounts
            .iter()
            .map(|a| (*a, self.users.get(a).cloned()))
            .collect();
        let out = f(self);
        if out.is_err() {
            self.reserves = reserves;
            for (a, u) in users {
                match u {
                    Some(u) => self.users.insert(a, u),
                    None => self.users.remove(&a),
                };
            }
        }
        out
    }

    fn account_data_at(
        &self,
        now: u64,
        account: AccountId,
        prices: &[U256],
    ) -> Result<AccountData, Error> {
        assert_eq!(prices.len(), self.reserves.len(), "one price per reserve");
        let inputs = match self.users.get(&account) {
            None => Vec::new(),
            Some(user) => self
                .reserves
                .iter()
                .zip(user)
                .zip(prices)
                .filter(|((_, u), _)| u.collateral || !u.scaled_debt.is_zero())
                .map(|((r, u), price)| {
                    let collateral = if u.collateral {
                        Some(math(a_token_balance(
                            u.scaled_a_token,
                            math(r.data.normalized_income(now))?,
                        ))?)
                    } else {
                        None
                    };
                    let debt = if u.scaled_debt.is_zero() {
                        None
                    } else {
                        Some(math(v_token_balance(
                            u.scaled_debt,
                            math(r.data.normalized_debt(now))?,
                        ))?)
                    };
                    Ok(AccountReserve {
                        price: *price,
                        unit: r.unit,
                        ltv: U256::from(r.config.ltv),
                        liquidation_threshold: U256::from(r.config.liquidation_threshold),
                        collateral,
                        debt,
                    })
                })
                .collect::<Result<Vec<_>, Error>>()?,
        };
        math(calculate_user_account_data(inputs))
    }

    /// `validateHFAndLtvzero` (via `validateHealthFactor`).
    fn validate_hf_and_ltv_zero(
        &self,
        now: u64,
        account: AccountId,
        asset: ReserveId,
        prices: &[U256],
    ) -> Result<(), Error> {
        let d = self.account_data_at(now, account, prices)?;
        if d.health_factor < HEALTH_FACTOR_LIQUIDATION_THRESHOLD {
            return Err(Error::HealthFactorLowerThanLiquidationThreshold);
        }
        if d.has_zero_ltv_collateral && self.reserves[asset].config.ltv != 0 {
            return Err(Error::LtvValidationFailed);
        }
        Ok(())
    }

    fn supply_tx(
        &mut self,
        now: u64,
        account: AccountId,
        id: ReserveId,
        amount: U256,
    ) -> Result<(), Error> {
        let r = &mut self.reserves[id];
        r.update_state(now)?;
        let scaled = math(a_token_mint_scaled(amount, r.data.liquidity_index))?;
        // validateSupply: only the amount check applies (no flags, caps).
        if scaled.is_zero() {
            return Err(Error::InvalidAmount);
        }
        r.update_rates(amount, U256::ZERO)?;
        r.data.scaled_a_token_supply = math(r.data.scaled_a_token_supply.checked_add(scaled))?;
        let ltv = r.config.ltv;
        let u = &mut self.user_mut(account)[id];
        let is_first_supply = u.scaled_a_token.is_zero();
        u.scaled_a_token = math(u.scaled_a_token.checked_add(scaled))?;
        // validateUseAsCollateral without e-mode: the reserve's LTV is non-zero.
        if is_first_supply && ltv != 0 {
            u.collateral = true;
        }
        Ok(())
    }

    fn withdraw_tx(
        &mut self,
        now: u64,
        account: AccountId,
        id: ReserveId,
        amount: U256,
        prices: &[U256],
    ) -> Result<U256, Error> {
        self.reserves[id].update_state(now)?;
        let index = self.reserves[id].data.liquidity_index;
        let u = self.user_mut(account)[id].clone();
        let (scaled, amount) = if amount == U256::MAX {
            (
                u.scaled_a_token,
                math(a_token_balance(u.scaled_a_token, index))?,
            )
        } else {
            (math(a_token_burn_scaled(amount, index))?, amount)
        };
        if scaled.is_zero() {
            return Err(Error::InvalidAmount);
        }
        if scaled > u.scaled_a_token {
            return Err(Error::NotEnoughAvailableUserBalance);
        }
        let r = &mut self.reserves[id];
        r.update_rates(U256::ZERO, amount)?;
        r.data.scaled_a_token_supply -= scaled;
        let u = &mut self.user_mut(account)[id];
        u.scaled_a_token -= scaled;
        if u.collateral {
            if u.scaled_a_token.is_zero() {
                u.collateral = false;
            }
            if self.users[&account]
                .iter()
                .any(|u| !u.scaled_debt.is_zero())
            {
                self.validate_hf_and_ltv_zero(now, account, id, prices)?;
            }
        }
        Ok(amount)
    }

    fn borrow_tx(
        &mut self,
        now: u64,
        account: AccountId,
        id: ReserveId,
        amount: U256,
        prices: &[U256],
    ) -> Result<(), Error> {
        let r = &mut self.reserves[id];
        r.update_state(now)?;
        let index = r.data.variable_borrow_index;
        let scaled = math(v_token_mint_scaled(amount, index))?;
        // validateBorrow: amount and aToken total supply checks (no flags, caps).
        if scaled.is_zero() {
            return Err(Error::InvalidAmount);
        }
        let a_token_total_supply = math(a_token_balance(
            r.data.scaled_a_token_supply,
            r.data.liquidity_index,
        ))?;
        if a_token_total_supply < math(v_token_balance(scaled, index))? {
            return Err(Error::InvalidAmount);
        }
        r.data.scaled_variable_debt = math(r.data.scaled_variable_debt.checked_add(scaled))?;
        r.update_rates(U256::ZERO, amount)?;
        let u = &mut self.user_mut(account)[id];
        u.scaled_debt = math(u.scaled_debt.checked_add(scaled))?;

        // validateHFAndLtv.
        let d = self.account_data_at(now, account, prices)?;
        if d.ltv.is_zero() {
            return Err(Error::LtvValidationFailed);
        }
        if d.health_factor < HEALTH_FACTOR_LIQUIDATION_THRESHOLD {
            return Err(Error::HealthFactorLowerThanLiquidationThreshold);
        }
        if d.total_collateral_base < math(percent_div_ceil(d.total_debt_base, d.ltv))? {
            return Err(Error::CollateralCannotCoverNewBorrow);
        }
        Ok(())
    }

    fn repay_tx(
        &mut self,
        now: u64,
        account: AccountId,
        id: ReserveId,
        amount: U256,
    ) -> Result<U256, Error> {
        self.reserves[id].update_state(now)?;
        let index = self.reserves[id].data.variable_borrow_index;
        let u = &mut self.user_mut(account)[id];
        let debt = math(v_token_balance(u.scaled_debt, index))?;
        // validateRepay.
        if amount.is_zero() {
            return Err(Error::InvalidAmount);
        }
        if u.scaled_debt.is_zero() {
            return Err(Error::NoDebtOfSelectedType);
        }
        let payback = amount.min(debt);
        let scaled = math(v_token_burn_scaled(payback, index))?;
        if scaled.is_zero() {
            return Err(Error::InvalidBurnAmount);
        }
        u.scaled_debt = math(u.scaled_debt.checked_sub(scaled))?;
        let r = &mut self.reserves[id];
        r.data.scaled_variable_debt = math(r.data.scaled_variable_debt.checked_sub(scaled))?;
        r.update_rates(payback, U256::ZERO)?;
        Ok(payback)
    }

    /// `_burnDebtTokens` (LiquidationLogic L506): burns the liquidated debt, or all of it when
    /// no collateral is left, in which case the unpaid rest becomes reserve deficit.
    fn burn_debt_tokens(
        &mut self,
        account: AccountId,
        id: ReserveId,
        borrower_reserve_debt: U256,
        debt_to_liquidate: U256,
        has_no_collateral_left: bool,
    ) -> Result<(), Error> {
        let index = self.reserves[id].data.variable_borrow_index;
        if !borrower_reserve_debt.is_zero() {
            let burn = if has_no_collateral_left {
                borrower_reserve_debt
            } else {
                debt_to_liquidate
            };
            let scaled = math(v_token_burn_scaled(burn, index))?;
            if scaled.is_zero() {
                return Err(Error::InvalidBurnAmount);
            }
            let u = &mut self.user_mut(account)[id];
            u.scaled_debt = math(u.scaled_debt.checked_sub(scaled))?;
            let d = &mut self.reserves[id].data;
            d.scaled_variable_debt = math(d.scaled_variable_debt.checked_sub(scaled))?;
        }
        let r = &mut self.reserves[id];
        let outstanding = math(borrower_reserve_debt.checked_sub(debt_to_liquidate))?;
        if has_no_collateral_left && !outstanding.is_zero() {
            r.data.deficit = math(r.data.deficit.checked_add(outstanding))?;
        }
        r.update_rates(debt_to_liquidate, U256::ZERO)
    }

    #[allow(clippy::too_many_arguments)]
    fn liquidate_tx(
        &mut self,
        now: u64,
        liquidator: AccountId,
        borrower: AccountId,
        c: ReserveId,
        d: ReserveId,
        debt_to_cover: U256,
        prices: &[U256],
    ) -> Result<Liquidation, Error> {
        self.reserves[d].update_state(now)?;
        self.reserves[c].update_state(now)?;
        let account = self.account_data_at(now, borrower, prices)?;

        let liquidity_index = self.reserves[c].data.liquidity_index;
        let u = self.user_mut(borrower).clone();
        let scaled_collateral = u[c].scaled_a_token;
        let collateral_balance = math(a_token_balance(scaled_collateral, liquidity_index))?;
        let reserve_debt = math(v_token_balance(
            u[d].scaled_debt,
            self.reserves[d].data.variable_borrow_index,
        ))?;

        // validateLiquidationCall (no flags or grace period).
        if borrower == liquidator {
            return Err(Error::SelfLiquidation);
        }
        if account.health_factor >= HEALTH_FACTOR_LIQUIDATION_THRESHOLD {
            return Err(Error::HealthFactorNotBelowThreshold);
        }
        if !u[c].collateral {
            return Err(Error::CollateralCannotBeLiquidated);
        }
        if reserve_debt.is_zero() {
            return Err(Error::SpecifiedCurrencyNotBorrowedByUser);
        }

        let (cr, dr) = (&self.reserves[c], &self.reserves[d]);
        let bonus = U256::from(cr.config.liquidation_bonus);
        let (c_price, c_unit, d_price, d_unit) = (prices[c], cr.unit, prices[d], dr.unit);
        let reserve_debt_base = math(mul_div_ceil(reserve_debt, d_price, d_unit))?;
        let reserve_collateral_base = math(collateral_balance.checked_mul(c_price))? / c_unit;
        let max_debt = math(max_liquidatable_debt(
            reserve_debt,
            reserve_debt_base,
            reserve_collateral_base,
            account.total_debt_base,
            account.health_factor,
            d_price,
            d_unit,
        ))?;
        let amounts = math(calculate_available_collateral_to_liquidate(
            c_price,
            c_unit,
            d_price,
            d_unit,
            debt_to_cover.min(max_debt),
            collateral_balance,
            bonus,
            U256::from(cr.config.liquidation_protocol_fee),
        ))?;
        let (collateral_amount, debt_amount, mut fee) =
            (amounts.collateral, amounts.debt, amounts.protocol_fee);

        if math(leaves_dust(
            reserve_debt,
            debt_amount,
            collateral_balance,
            collateral_amount,
            fee,
            c_price,
            c_unit,
            d_price,
            d_unit,
        ))? {
            return Err(Error::MustNotLeaveDust);
        }

        let (fully_consumed, has_no_collateral_left) = math(collateral_depletion(
            collateral_amount,
            fee,
            scaled_collateral,
            liquidity_index,
            c_price,
            c_unit,
            account.total_collateral_base,
        ))?;
        if fully_consumed || has_no_collateral_left {
            self.user_mut(borrower)[c].collateral = false;
        }

        self.burn_debt_tokens(
            borrower,
            d,
            reserve_debt,
            debt_amount,
            has_no_collateral_left,
        )?;

        // _burnCollateralATokens (L469): rates first, then the burn.
        self.reserves[c].update_rates(U256::ZERO, collateral_amount)?;
        let scaled_burn = math(a_token_burn_scaled(collateral_amount, liquidity_index))?;
        if scaled_burn.is_zero() {
            return Err(Error::InvalidBurnAmount);
        }
        let uc = &mut self.user_mut(borrower)[c];
        uc.scaled_a_token = math(uc.scaled_a_token.checked_sub(scaled_burn))?;
        let rc = &mut self.reserves[c];
        rc.data.scaled_a_token_supply =
            math(rc.data.scaled_a_token_supply.checked_sub(scaled_burn))?;

        // L414: the fee moves as aTokens to the treasury, capped at what the borrower has left.
        if !fee.is_zero() {
            let mut scaled_fee = math(a_token_burn_scaled(fee, liquidity_index))?;
            let uc = &mut self.user_mut(borrower)[c];
            if scaled_fee > uc.scaled_a_token {
                scaled_fee = uc.scaled_a_token;
                fee = math(a_token_balance(scaled_fee, liquidity_index))?;
            }
            uc.scaled_a_token -= scaled_fee;
            let rc = &mut self.reserves[c];
            rc.treasury_scaled = math(rc.treasury_scaled.checked_add(scaled_fee))?;
        }

        // _burnBadDebt (L636): write off every remaining debt, in reserve order.
        if has_no_collateral_left {
            for id in 0..self.reserves.len() {
                let scaled_debt = self.users[&borrower][id].scaled_debt;
                if scaled_debt.is_zero() {
                    continue;
                }
                self.reserves[id].update_state(now)?;
                let debt = math(v_token_balance(
                    scaled_debt,
                    self.reserves[id].data.variable_borrow_index,
                ))?;
                self.burn_debt_tokens(borrower, id, debt, U256::ZERO, true)?;
            }
        }

        Ok(Liquidation {
            debt_repaid: debt_amount,
            collateral_received: collateral_amount,
            protocol_fee: fee,
            bad_debt: has_no_collateral_left,
        })
    }
}

impl Protocol for AavePool {
    /// `SupplyLogic.executeSupply`.
    fn supply(
        &mut self,
        now_ms: u64,
        account: AccountId,
        reserve: ReserveId,
        amount: U256,
    ) -> Result<(), Error> {
        self.check_reserve(reserve)?;
        self.atomic(&[account], |p| {
            p.supply_tx(block_timestamp(now_ms), account, reserve, amount)
        })
    }

    /// `SupplyLogic.executeWithdraw`.
    fn withdraw(
        &mut self,
        now_ms: u64,
        account: AccountId,
        reserve: ReserveId,
        amount: U256,
        prices: &[U256],
    ) -> Result<U256, Error> {
        self.check_reserve(reserve)?;
        self.atomic(&[account], |p| {
            p.withdraw_tx(block_timestamp(now_ms), account, reserve, amount, prices)
        })
    }

    /// `BorrowLogic.executeBorrow` (variable rate, underlying released to the borrower).
    fn borrow(
        &mut self,
        now_ms: u64,
        account: AccountId,
        reserve: ReserveId,
        amount: U256,
        prices: &[U256],
    ) -> Result<(), Error> {
        self.check_reserve(reserve)?;
        self.atomic(&[account], |p| {
            p.borrow_tx(block_timestamp(now_ms), account, reserve, amount, prices)
        })
    }

    /// `BorrowLogic.executeRepay` with the underlying (not aTokens), on one's own behalf.
    fn repay(
        &mut self,
        now_ms: u64,
        account: AccountId,
        reserve: ReserveId,
        amount: U256,
    ) -> Result<U256, Error> {
        self.check_reserve(reserve)?;
        self.atomic(&[account], |p| {
            p.repay_tx(block_timestamp(now_ms), account, reserve, amount)
        })
    }

    /// An Aave supply is the collateral (if enabled): `supply`.
    fn supply_collateral(
        &mut self,
        now_ms: u64,
        account: AccountId,
        reserve: ReserveId,
        amount: U256,
    ) -> Result<(), Error> {
        self.supply(now_ms, account, reserve, amount)
    }

    /// An Aave supply is the collateral (if enabled): `withdraw`.
    fn withdraw_collateral(
        &mut self,
        now_ms: u64,
        account: AccountId,
        reserve: ReserveId,
        amount: U256,
        prices: &[U256],
    ) -> Result<U256, Error> {
        self.withdraw(now_ms, account, reserve, amount, prices)
    }

    /// What PoolConfigurator does around a parameter change (`setReserveFactor` L279/L287):
    /// `executeSyncIndexesState` then `executeSyncRatesState`, for every reserve. Rates are
    /// refreshed because accrual changes the utilization they depend on.
    fn accrue(&mut self, now_ms: u64) -> Result<(), Error> {
        let now = block_timestamp(now_ms);
        self.atomic(&[], |p| {
            p.reserves.iter_mut().try_for_each(|r| {
                r.update_state(now)?;
                r.update_rates(U256::ZERO, U256::ZERO)
            })
        })
    }

    /// `LiquidationLogic.executeLiquidationCall` with `receiveAToken = false`.
    fn liquidate(
        &mut self,
        now_ms: u64,
        liquidator: AccountId,
        borrower: AccountId,
        collateral: ReserveId,
        debt: ReserveId,
        debt_to_cover: U256,
        prices: &[U256],
    ) -> Result<Liquidation, Error> {
        self.check_reserve(collateral)?;
        self.check_reserve(debt)?;
        self.atomic(&[borrower], |p| {
            p.liquidate_tx(
                block_timestamp(now_ms),
                liquidator,
                borrower,
                collateral,
                debt,
                debt_to_cover,
                prices,
            )
        })
    }

    fn health_factor(
        &self,
        now_ms: u64,
        account: AccountId,
        prices: &[U256],
    ) -> Result<U256, Error> {
        Ok(self.account_data(now_ms, account, prices)?.health_factor)
    }

    /// aToken balance as `supplied`, and as `collateral` if enabled; variable debt.
    fn position(&self, now_ms: u64, account: AccountId, reserve: ReserveId) -> Position {
        let (income, debt_index) = self.indexes(now_ms, reserve);
        let u = self
            .user(account)
            .map_or_else(UserReserve::default, |u| u[reserve].clone());
        let supplied = a_token_balance(u.scaled_a_token, income).unwrap_or(U256::MAX);
        Position {
            supplied,
            collateral: if u.collateral { supplied } else { U256::ZERO },
            debt: v_token_balance(u.scaled_debt, debt_index).unwrap_or(U256::MAX),
        }
    }

    /// Cash is the virtual underlying balance; treasury amounts are aToken balances.
    fn market_state(&self, now_ms: u64, reserve: ReserveId) -> MarketState {
        let (income, debt_index) = self.indexes(now_ms, reserve);
        let r = &self.reserves[reserve];
        let d = &r.data;
        let tokens = |scaled| a_token_balance(scaled, income).unwrap_or(U256::MAX);
        MarketState {
            supplied: tokens(d.scaled_a_token_supply),
            debt: v_token_balance(d.scaled_variable_debt, debt_index).unwrap_or(U256::MAX),
            cash: d.virtual_underlying_balance,
            liquidity_rate: d.current_liquidity_rate,
            variable_borrow_rate: d.current_variable_borrow_rate,
            deficit: d.deficit,
            treasury_accrued: tokens(d.accrued_to_treasury),
            treasury_fees: tokens(r.treasury_scaled),
        }
    }

    /// A reserve lends and is the collateral of its own asset.
    fn market_assets(&self, reserve: ReserveId) -> MarketAssets {
        self.check_reserve(reserve).expect("valid reserve id");
        MarketAssets {
            loan: reserve,
            collateral: reserve,
        }
    }

    /// Every collateral-enabled reserve with every reserve in debt, by reserve id.
    fn liquidation_pairs(&self, borrower: AccountId) -> Vec<(ReserveId, ReserveId)> {
        let Some(user) = self.user(borrower) else {
            return Vec::new();
        };
        let collateral = (0..user.len()).filter(|&c| user[c].collateral);
        collateral
            .flat_map(|c| {
                (0..user.len())
                    .filter(|&d| !user[d].scaled_debt.is_zero())
                    .map(move |d| (c, d))
            })
            .collect()
    }

    fn hash_state(&self, accounts: AccountId, put: &mut dyn FnMut(U256)) {
        for r in &self.reserves {
            let d = &r.data;
            for x in [
                d.liquidity_index,
                d.variable_borrow_index,
                d.current_liquidity_rate,
                d.current_variable_borrow_rate,
                U256::from(d.last_update_timestamp),
                d.accrued_to_treasury,
                d.virtual_underlying_balance,
                d.deficit,
                d.scaled_a_token_supply,
                d.scaled_variable_debt,
                r.treasury_scaled,
            ] {
                put(x);
            }
        }
        for account in 0..accounts {
            for u in self.user(account).unwrap_or_default() {
                put(u.scaled_a_token);
                put(u.scaled_debt);
                put(U256::from(u.collateral as u8));
            }
        }
    }
}

#[cfg(test)]
mod tests;
