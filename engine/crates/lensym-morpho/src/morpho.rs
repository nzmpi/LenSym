// SPDX-License-Identifier: GPL-2.0-or-later

//! [`Morpho`]: isolated Morpho Blue markets, implementing [`Protocol`].
//!
//! Port of Morpho Blue (morpho-org/morpho-blue, Morpho Labs) `src/Morpho.sol` at commit
//! e9df9fba6288dec1323ad10d57e915f9089098ec
//! <https://github.com/morpho-org/morpho-blue/blob/e9df9fba6288dec1323ad10d57e915f9089098ec/src/Morpho.sol>,
//! GPL-2.0-or-later; `Lxx` below are its lines. Constants from `src/libraries/ConstantsLib.sol`
//! (MIT, `Constants Lxx`).
//!
//! Not modelled: owner and authorization (`onlyOwner`, `_isSenderAuthorized`), IRM and LLTV
//! enabling, callbacks, flash loans, token transfers (wallets belong to the caller), and the
//! market id (markets are indexed by [`MarketId`], so two markets may have equal params).
//! A failed call leaves the state unchanged and returns the revert reason.

use std::collections::BTreeMap;

use lensym_protocol::{
    self as protocol, AccountId, AssetId, Error, Liquidation, MarketAssets, MarketId, MarketState,
    Protocol,
};
use ruint::uint;

use crate::adaptive_curve_irm::borrow_rate;
use crate::math_lib::{
    WAD, mul_div_down, mul_div_up, w_div_down, w_div_up, w_mul_down, w_taylor_compounded,
};
use crate::shares_math_lib::{to_assets_down, to_assets_up, to_shares_down, to_shares_up};
use crate::utils_lib::{exactly_one_zero, to_uint128, zero_floor_sub};
use crate::{I256, U256};

/// `MAX_FEE` (Constants L5): 25%.
pub const MAX_FEE: U256 = uint!(250_000_000_000_000_000_U256);
/// `ORACLE_PRICE_SCALE` (Constants L8).
pub const ORACLE_PRICE_SCALE: U256 = uint!(1_000_000_000_000_000_000_000_000_000_000_000_000_U256);
/// `LIQUIDATION_CURSOR` (Constants L11): 0.3.
pub const LIQUIDATION_CURSOR: U256 = uint!(300_000_000_000_000_000_U256);
/// `MAX_LIQUIDATION_INCENTIVE_FACTOR` (Constants L14): 1.15.
pub const MAX_LIQUIDATION_INCENTIVE_FACTOR: U256 = uint!(1_150_000_000_000_000_000_U256);

/// A market's interest rate model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Irm {
    /// `irm = address(0)`: no interest is ever accrued.
    None,
    /// `AdaptiveCurveIrm` with its fixed constants.
    AdaptiveCurve,
}

/// `MarketParams`, without the oracle: prices are passed to the calls that read one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketParams {
    pub loan_token: AssetId,
    pub collateral_token: AssetId,
    pub irm: Irm,
    /// Wad, below 1.
    pub lltv: U256,
    /// The tokens' decimals, for the market's oracle price (see [`oracle_price`]).
    pub loan_decimals: u8,
    pub collateral_decimals: u8,
}

/// `Market`: the market's totals, token units and shares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Market {
    pub total_supply_assets: u128,
    pub total_supply_shares: u128,
    pub total_borrow_assets: u128,
    pub total_borrow_shares: u128,
    /// `block.timestamp` of the last accrual, s.
    pub last_update: u64,
    /// Wad.
    pub fee: u128,
}

/// `Position`: one account in one market.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    pub supply_shares: U256,
    pub borrow_shares: u128,
    pub collateral: u128,
}

/// What [`Morpho::liquidate`] did, token units and shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Liquidated {
    pub seized_assets: U256,
    pub repaid_assets: U256,
    pub repaid_shares: U256,
    pub bad_debt_assets: U256,
    pub bad_debt_shares: U256,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MarketData {
    params: MarketParams,
    market: Market,
    /// The IRM's `rateAtTarget` for this market (0 for [`Irm::None`]).
    rate_at_target: I256,
    positions: BTreeMap<AccountId, Position>,
    /// LenSym's running total of the bad debt socialised by liquidations, loan token units
    /// (Morpho only emits it).
    bad_debt: U256,
}

/// Isolated Morpho Blue markets, in creation order. Times are `block.timestamp` seconds;
/// `collateral_price` arguments are the market oracle's price, loan units per collateral unit
/// scaled by [`ORACLE_PRICE_SCALE`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Morpho {
    fee_recipient: AccountId,
    markets: Vec<MarketData>,
}

fn math<T>(v: Option<T>) -> Result<T, Error> {
    v.ok_or(Error::Math)
}

/// `toUint128` (UtilsLib).
fn u128_of(x: U256) -> Result<u128, Error> {
    to_uint128(x).ok_or(Error::MaxUint128Exceeded)
}

fn add(a: u128, b: U256) -> Result<u128, Error> {
    math(a.checked_add(u128_of(b)?))
}

fn sub(a: u128, b: U256) -> Result<u128, Error> {
    math(a.checked_sub(u128_of(b)?))
}

fn u(x: u128) -> U256 {
    U256::from(x)
}

/// `_accrueInterest` (L483-509) on the totals: updates `market` and `rate_at_target` and
/// returns the fee shares to credit to the fee recipient.
fn accrue_market(
    market: &mut Market,
    rate_at_target: &mut I256,
    irm: Irm,
    now: u64,
) -> Result<U256, Error> {
    let elapsed = math(now.checked_sub(market.last_update))?; // L484
    if elapsed == 0 {
        return Ok(U256::ZERO); // L485
    }
    let mut fee_shares = U256::ZERO;
    if irm == Irm::AdaptiveCurve {
        // L488: `AdaptiveCurveIrm.borrowRate` (its L59-72) stores `endRateAtTarget`.
        let (rate, end) = math(borrow_rate(
            *rate_at_target,
            market.total_supply_assets,
            market.total_borrow_assets,
            u128::from(market.last_update),
            U256::from(now),
        ))?;
        *rate_at_target = end;
        // L489-491
        let interest = math(w_mul_down(
            u(market.total_borrow_assets),
            math(w_taylor_compounded(rate, U256::from(elapsed)))?,
        ))?;
        market.total_borrow_assets = add(market.total_borrow_assets, interest)?;
        market.total_supply_assets = add(market.total_supply_assets, interest)?;
        if market.fee != 0 {
            // L494-501
            let fee_amount = math(w_mul_down(interest, u(market.fee)))?;
            fee_shares = math(to_shares_down(
                fee_amount,
                math(u(market.total_supply_assets).checked_sub(fee_amount))?,
                u(market.total_supply_shares),
            ))?;
            market.total_supply_shares = add(market.total_supply_shares, fee_shares)?;
        }
    }
    market.last_update = now; // L508
    Ok(fee_shares)
}

impl MarketData {
    fn position(&self, account: AccountId) -> Position {
        self.positions.get(&account).copied().unwrap_or_default()
    }

    fn position_mut(&mut self, account: AccountId) -> &mut Position {
        self.positions.entry(account).or_default()
    }

    fn accrue(&mut self, now: u64, fee_recipient: AccountId) -> Result<(), Error> {
        let fee_shares = accrue_market(
            &mut self.market,
            &mut self.rate_at_target,
            self.params.irm,
            now,
        )?;
        if !fee_shares.is_zero() {
            let p = self.position_mut(fee_recipient);
            p.supply_shares = math(p.supply_shares.checked_add(fee_shares))?; // L500
        }
        Ok(())
    }

    /// The totals, the fee recipient's new shares and `rateAtTarget` if accrued to `now`,
    /// without writing.
    fn accrued(&self, now: u64) -> Option<(Market, U256, I256)> {
        let (mut market, mut rate) = (self.market, self.rate_at_target);
        let fee_shares = accrue_market(&mut market, &mut rate, self.params.irm, now).ok()?;
        Some((market, fee_shares, rate))
    }

    /// `_isHealthy` with a price (L527-539).
    fn is_healthy_at(&self, account: AccountId, collateral_price: U256) -> Result<bool, Error> {
        let (p, m) = (self.position(account), &self.market);
        let borrowed = math(to_assets_up(
            u(p.borrow_shares),
            u(m.total_borrow_assets),
            u(m.total_borrow_shares),
        ))?;
        let max_borrow = math(w_mul_down(
            math(mul_div_down(
                u(p.collateral),
                collateral_price,
                ORACLE_PRICE_SCALE,
            ))?,
            self.params.lltv,
        ))?;
        Ok(max_borrow >= borrowed)
    }

    /// `_isHealthy` (L515-521).
    fn is_healthy(&self, account: AccountId, collateral_price: U256) -> Result<bool, Error> {
        if self.position(account).borrow_shares == 0 {
            return Ok(true);
        }
        self.is_healthy_at(account, collateral_price)
    }

    /// `supply` (L169-197) after its market check.
    fn supply(
        &mut self,
        now: u64,
        fee_recipient: AccountId,
        mut assets: U256,
        mut shares: U256,
        on_behalf: AccountId,
    ) -> Result<(U256, U256), Error> {
        if !exactly_one_zero(assets, shares) {
            return Err(Error::InconsistentInput); // L178
        }
        self.accrue(now, fee_recipient)?; // L181
        let m = self.market;
        let (ta, ts) = (u(m.total_supply_assets), u(m.total_supply_shares));
        // L183-184
        if !assets.is_zero() {
            shares = math(to_shares_down(assets, ta, ts))?;
        } else {
            assets = math(to_assets_up(shares, ta, ts))?;
        }
        // L186-188
        let p = self.position_mut(on_behalf);
        p.supply_shares = math(p.supply_shares.checked_add(shares))?;
        self.market.total_supply_shares = add(m.total_supply_shares, shares)?;
        self.market.total_supply_assets = add(m.total_supply_assets, assets)?;
        Ok((assets, shares))
    }

    /// `withdraw` (L200-230) after its market check.
    fn withdraw(
        &mut self,
        now: u64,
        fee_recipient: AccountId,
        mut assets: U256,
        mut shares: U256,
        on_behalf: AccountId,
    ) -> Result<(U256, U256), Error> {
        if !exactly_one_zero(assets, shares) {
            return Err(Error::InconsistentInput); // L209
        }
        self.accrue(now, fee_recipient)?; // L214
        let m = self.market;
        let (ta, ts) = (u(m.total_supply_assets), u(m.total_supply_shares));
        // L216-217
        if !assets.is_zero() {
            shares = math(to_shares_up(assets, ta, ts))?;
        } else {
            assets = math(to_assets_down(shares, ta, ts))?;
        }
        // L219-221
        let p = self.position_mut(on_behalf);
        p.supply_shares = math(p.supply_shares.checked_sub(shares))?;
        self.market.total_supply_shares = sub(m.total_supply_shares, shares)?;
        self.market.total_supply_assets = sub(m.total_supply_assets, assets)?;
        // L223
        if self.market.total_borrow_assets > self.market.total_supply_assets {
            return Err(Error::InsufficientLiquidity);
        }
        Ok((assets, shares))
    }

    /// `borrow` (L235-266) after its market check.
    #[allow(clippy::too_many_arguments)]
    fn borrow(
        &mut self,
        now: u64,
        fee_recipient: AccountId,
        mut assets: U256,
        mut shares: U256,
        on_behalf: AccountId,
        collateral_price: U256,
    ) -> Result<(U256, U256), Error> {
        if !exactly_one_zero(assets, shares) {
            return Err(Error::InconsistentInput); // L244
        }
        self.accrue(now, fee_recipient)?; // L249
        let m = self.market;
        let (ta, ts) = (u(m.total_borrow_assets), u(m.total_borrow_shares));
        // L251-252
        if !assets.is_zero() {
            shares = math(to_shares_up(assets, ta, ts))?;
        } else {
            assets = math(to_assets_down(shares, ta, ts))?;
        }
        // L254-256
        let p = self.position_mut(on_behalf);
        p.borrow_shares = add(p.borrow_shares, shares)?;
        self.market.total_borrow_shares = add(m.total_borrow_shares, shares)?;
        self.market.total_borrow_assets = add(m.total_borrow_assets, assets)?;
        // L258-259
        if !self.is_healthy(on_behalf, collateral_price)? {
            return Err(Error::InsufficientCollateral);
        }
        if self.market.total_borrow_assets > self.market.total_supply_assets {
            return Err(Error::InsufficientLiquidity);
        }
        Ok((assets, shares))
    }

    /// `repay` (L269-298) after its market check.
    fn repay(
        &mut self,
        now: u64,
        fee_recipient: AccountId,
        mut assets: U256,
        mut shares: U256,
        on_behalf: AccountId,
    ) -> Result<(U256, U256), Error> {
        if !exactly_one_zero(assets, shares) {
            return Err(Error::InconsistentInput); // L278
        }
        self.accrue(now, fee_recipient)?; // L281
        let m = self.market;
        let (ta, ts) = (u(m.total_borrow_assets), u(m.total_borrow_shares));
        // L283-284
        if !assets.is_zero() {
            shares = math(to_shares_down(assets, ta, ts))?;
        } else {
            assets = math(to_assets_up(shares, ta, ts))?;
        }
        // L286-288
        let p = self.position_mut(on_behalf);
        p.borrow_shares = sub(p.borrow_shares, shares)?;
        self.market.total_borrow_shares = sub(m.total_borrow_shares, shares)?;
        self.market.total_borrow_assets = u128_of(zero_floor_sub(ta, assets))?;
        Ok((assets, shares))
    }

    /// `supplyCollateral` (L303-320) after its market check. Does not accrue (L311).
    fn supply_collateral(&mut self, assets: U256, on_behalf: AccountId) -> Result<(), Error> {
        if assets.is_zero() {
            return Err(Error::ZeroAssets); // L308
        }
        let p = self.position_mut(on_behalf);
        p.collateral = add(p.collateral, assets)?; // L313
        Ok(())
    }

    /// `withdrawCollateral` (L323-342) after its market check.
    fn withdraw_collateral(
        &mut self,
        now: u64,
        fee_recipient: AccountId,
        assets: U256,
        on_behalf: AccountId,
        collateral_price: U256,
    ) -> Result<(), Error> {
        if assets.is_zero() {
            return Err(Error::ZeroAssets); // L328
        }
        self.accrue(now, fee_recipient)?; // L333
        let p = self.position_mut(on_behalf);
        p.collateral = sub(p.collateral, assets)?; // L335
        if !self.is_healthy(on_behalf, collateral_price)? {
            return Err(Error::InsufficientCollateral); // L337
        }
        Ok(())
    }

    /// The liquidation incentive factor (L366-369).
    fn liquidation_incentive_factor(&self) -> Result<U256, Error> {
        let cursor = math(w_mul_down(
            LIQUIDATION_CURSOR,
            math(WAD.checked_sub(self.params.lltv))?,
        ))?;
        Ok(MAX_LIQUIDATION_INCENTIVE_FACTOR
            .min(math(w_div_down(WAD, math(WAD.checked_sub(cursor))?))?))
    }

    /// `liquidate` (L347-417) after its market check.
    #[allow(clippy::too_many_arguments)]
    fn liquidate(
        &mut self,
        now: u64,
        fee_recipient: AccountId,
        borrower: AccountId,
        mut seized_assets: U256,
        mut repaid_shares: U256,
        collateral_price: U256,
    ) -> Result<Liquidated, Error> {
        if !exactly_one_zero(seized_assets, repaid_shares) {
            return Err(Error::InconsistentInput); // L356
        }
        self.accrue(now, fee_recipient)?; // L358
        if self.is_healthy_at(borrower, collateral_price)? {
            return Err(Error::HealthyPosition); // L363
        }
        let lif = self.liquidation_incentive_factor()?;
        let m = self.market;
        let (ta, ts) = (u(m.total_borrow_assets), u(m.total_borrow_shares));
        if !seized_assets.is_zero() {
            // L372-375
            let quoted = math(mul_div_up(
                seized_assets,
                collateral_price,
                ORACLE_PRICE_SCALE,
            ))?;
            repaid_shares = math(to_shares_up(math(w_div_up(quoted, lif))?, ta, ts))?;
        } else {
            // L377-379
            seized_assets = math(mul_div_down(
                math(w_mul_down(
                    math(to_assets_down(repaid_shares, ta, ts))?,
                    lif,
                ))?,
                ORACLE_PRICE_SCALE,
                collateral_price,
            ))?;
        }
        let repaid_assets = math(to_assets_up(repaid_shares, ta, ts))?; // L382
        // L384-388
        let (mut p, mut m) = (self.position(borrower), self.market);
        p.borrow_shares = sub(p.borrow_shares, repaid_shares)?;
        m.total_borrow_shares = sub(m.total_borrow_shares, repaid_shares)?;
        m.total_borrow_assets = u128_of(zero_floor_sub(ta, repaid_assets))?;
        p.collateral = sub(p.collateral, seized_assets)?;
        // L390-403: bad debt is socialised on the suppliers.
        let (mut bad_debt_assets, mut bad_debt_shares) = (U256::ZERO, U256::ZERO);
        if p.collateral == 0 {
            bad_debt_shares = u(p.borrow_shares);
            bad_debt_assets = u(m.total_borrow_assets).min(math(to_assets_up(
                bad_debt_shares,
                u(m.total_borrow_assets),
                u(m.total_borrow_shares),
            ))?);
            m.total_borrow_assets = sub(m.total_borrow_assets, bad_debt_assets)?;
            m.total_supply_assets = sub(m.total_supply_assets, bad_debt_assets)?;
            m.total_borrow_shares = sub(m.total_borrow_shares, bad_debt_shares)?;
            p.borrow_shares = 0;
        }
        self.market = m;
        self.positions.insert(borrower, p);
        self.bad_debt = math(self.bad_debt.checked_add(bad_debt_assets))?;
        Ok(Liquidated {
            seized_assets,
            repaid_assets,
            repaid_shares,
            bad_debt_assets,
            bad_debt_shares,
        })
    }

    /// `setFee` (L123-136) after its owner and market checks.
    fn set_fee(&mut self, now: u64, fee_recipient: AccountId, fee: U256) -> Result<(), Error> {
        if fee == u(self.market.fee) {
            return Err(Error::AlreadySet); // L126
        }
        if fee > MAX_FEE {
            return Err(Error::MaxFeeExceeded); // L127
        }
        self.accrue(now, fee_recipient)?; // L130
        self.market.fee = u128_of(fee)?; // L133, below MAX_FEE
        Ok(())
    }
}

impl Morpho {
    /// No markets yet; fees accrue to `fee_recipient`.
    pub fn new(fee_recipient: AccountId) -> Self {
        Self {
            fee_recipient,
            markets: Vec::new(),
        }
    }

    /// `createMarket` (L150-164): `lastUpdate = now`, and the IRM initialised once (L163).
    /// Returns the new market's id, the number of markets before it.
    pub fn create_market(&mut self, now: u64, params: MarketParams) -> Result<MarketId, Error> {
        // `enableLltv` (L115) rejects these; the model has no enabled set.
        if params.lltv >= WAD {
            return Err(Error::MaxLltvExceeded);
        }
        let market = Market {
            last_update: now,
            ..Market::default()
        };
        let rate_at_target = match params.irm {
            Irm::None => I256::ZERO,
            Irm::AdaptiveCurve => {
                math(borrow_rate(
                    I256::ZERO,
                    0,
                    0,
                    u128::from(now),
                    U256::from(now),
                ))?
                .1
            }
        };
        self.markets.push(MarketData {
            params,
            market,
            rate_at_target,
            positions: BTreeMap::new(),
            bad_debt: U256::ZERO,
        });
        Ok(self.markets.len() - 1)
    }

    pub fn fee_recipient(&self) -> AccountId {
        self.fee_recipient
    }

    /// Number of markets created.
    pub fn markets(&self) -> usize {
        self.markets.len()
    }

    /// Panics on an unknown id, like the other views.
    pub fn params(&self, id: MarketId) -> MarketParams {
        self.markets[id].params
    }

    /// The stored totals (not accrued).
    pub fn market(&self, id: MarketId) -> Market {
        self.markets[id].market
    }

    /// The IRM's stored `rateAtTarget` (0 for [`Irm::None`]).
    pub fn rate_at_target(&self, id: MarketId) -> I256 {
        self.markets[id].rate_at_target
    }

    /// The bad debt socialised by liquidations so far, loan token units.
    pub fn bad_debt(&self, id: MarketId) -> U256 {
        self.markets[id].bad_debt
    }

    /// The stored position (not accrued).
    pub fn position(&self, id: MarketId, account: AccountId) -> Position {
        self.markets[id].position(account)
    }

    /// Market `id`'s oracle price from asset prices; `UnknownReserve` for an unknown id.
    fn price(&self, id: MarketId, prices: &[U256]) -> Result<U256, Error> {
        let p = &self.markets.get(id).ok_or(Error::UnknownReserve)?.params;
        market_price(p, prices)
    }

    /// Runs `f` on a copy of market `id` and keeps it only if `f` succeeds.
    fn atomic<T>(
        &mut self,
        id: MarketId,
        f: impl FnOnce(&mut MarketData, AccountId) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let fee_recipient = self.fee_recipient;
        let data = self.markets.get_mut(id).ok_or(Error::UnknownReserve)?;
        let mut copy = data.clone();
        let out = f(&mut copy, fee_recipient)?;
        *data = copy;
        Ok(out)
    }

    /// `supply`: `(assets, shares)` supplied.
    pub fn supply(
        &mut self,
        now: u64,
        id: MarketId,
        assets: U256,
        shares: U256,
        on_behalf: AccountId,
    ) -> Result<(U256, U256), Error> {
        self.atomic(id, |m, fr| m.supply(now, fr, assets, shares, on_behalf))
    }

    /// `withdraw`: `(assets, shares)` withdrawn.
    pub fn withdraw(
        &mut self,
        now: u64,
        id: MarketId,
        assets: U256,
        shares: U256,
        on_behalf: AccountId,
    ) -> Result<(U256, U256), Error> {
        self.atomic(id, |m, fr| m.withdraw(now, fr, assets, shares, on_behalf))
    }

    /// `borrow`: `(assets, shares)` borrowed.
    pub fn borrow(
        &mut self,
        now: u64,
        id: MarketId,
        assets: U256,
        shares: U256,
        on_behalf: AccountId,
        collateral_price: U256,
    ) -> Result<(U256, U256), Error> {
        self.atomic(id, |m, fr| {
            m.borrow(now, fr, assets, shares, on_behalf, collateral_price)
        })
    }

    /// `repay`: `(assets, shares)` repaid.
    pub fn repay(
        &mut self,
        now: u64,
        id: MarketId,
        assets: U256,
        shares: U256,
        on_behalf: AccountId,
    ) -> Result<(U256, U256), Error> {
        self.atomic(id, |m, fr| m.repay(now, fr, assets, shares, on_behalf))
    }

    /// `supplyCollateral`.
    pub fn supply_collateral(
        &mut self,
        id: MarketId,
        assets: U256,
        on_behalf: AccountId,
    ) -> Result<(), Error> {
        self.atomic(id, |m, _| m.supply_collateral(assets, on_behalf))
    }

    /// `withdrawCollateral`.
    pub fn withdraw_collateral(
        &mut self,
        now: u64,
        id: MarketId,
        assets: U256,
        on_behalf: AccountId,
        collateral_price: U256,
    ) -> Result<(), Error> {
        self.atomic(id, |m, fr| {
            m.withdraw_collateral(now, fr, assets, on_behalf, collateral_price)
        })
    }

    /// `liquidate`, with exactly one of `seized_assets` and `repaid_shares` non-zero.
    pub fn liquidate(
        &mut self,
        now: u64,
        id: MarketId,
        borrower: AccountId,
        seized_assets: U256,
        repaid_shares: U256,
        collateral_price: U256,
    ) -> Result<Liquidated, Error> {
        self.atomic(id, |m, fr| {
            m.liquidate(
                now,
                fr,
                borrower,
                seized_assets,
                repaid_shares,
                collateral_price,
            )
        })
    }

    /// `setFee` (the caller is the owner).
    pub fn set_fee(&mut self, now: u64, id: MarketId, fee: U256) -> Result<(), Error> {
        self.atomic(id, |m, fr| m.set_fee(now, fr, fee))
    }

    /// LenSym's health factor of `account` in market `id` alone (see the `Protocol`
    /// `health_factor`): `wDivDown(maxBorrow, borrowed)` after accrual to `now_ms`, wad;
    /// `U256::MAX` without debt.
    pub fn market_health_factor(
        &self,
        now_ms: u64,
        account: AccountId,
        id: MarketId,
        prices: &[U256],
    ) -> Result<U256, Error> {
        let m = self.markets.get(id).ok_or(Error::UnknownReserve)?;
        let p = m.position(account);
        if p.borrow_shares == 0 {
            return Ok(U256::MAX);
        }
        let (market, _, _) = math(m.accrued(block_timestamp(now_ms)))?;
        let borrowed = math(to_assets_up(
            u(p.borrow_shares),
            u(market.total_borrow_assets),
            u(market.total_borrow_shares),
        ))?;
        let max_borrow = math(w_mul_down(
            math(mul_div_down(
                u(p.collateral),
                market_price(&m.params, prices)?,
                ORACLE_PRICE_SCALE,
            ))?,
            m.params.lltv,
        ))?;
        math(w_div_down(max_borrow, borrowed))
    }

    /// `accrueInterest` (L474-479).
    pub fn accrue_interest(&mut self, now: u64, id: MarketId) -> Result<(), Error> {
        self.atomic(id, |m, fr| m.accrue(now, fr))
    }
}

/// Morpho runs on `block.timestamp` seconds; the engine on ms.
fn block_timestamp(now_ms: u64) -> u64 {
    now_ms / 1000
}

/// LenSym's oracle price for a market (Morpho's oracle is external): what `IOracle.price()`
/// returns, the price of one collateral token unit in loan token units, scaled by
/// [`ORACLE_PRICE_SCALE`], from the base-currency prices of whole tokens (USD, 8 decimals):
///
/// `collateral_price * 10^(36 + loan_decimals - collateral_decimals) / loan_price`
///
/// Rounding: one floor of the exact quotient, also when the exponent is negative (then
/// `collateral_price / (loan_price * 10^-exponent)`, and 0 if that divisor overflows). The
/// price is less than one unit (1e-36 loan unit per collateral unit) low, which values
/// collateral down, never up. `None` (a Solidity panic) if `loan_price` is 0 or the
/// numerator overflows `U256`.
pub fn oracle_price(
    collateral_price: U256,
    loan_price: U256,
    collateral_decimals: u8,
    loan_decimals: u8,
) -> Option<U256> {
    let ten = |e: i32| U256::from(10).checked_pow(U256::from(e));
    let exponent = 36 + i32::from(loan_decimals) - i32::from(collateral_decimals);
    if exponent >= 0 {
        mul_div_down(collateral_price, ten(exponent)?, loan_price)
    } else {
        if loan_price.is_zero() {
            return None;
        }
        let divisor = ten(-exponent).and_then(|t| loan_price.checked_mul(t));
        Some(divisor.map_or(U256::ZERO, |d| collateral_price / d))
    }
}

/// [`oracle_price`] for market `p` from base-currency prices indexed by asset.
fn market_price(p: &MarketParams, prices: &[U256]) -> Result<U256, Error> {
    math(oracle_price(
        prices[p.collateral_token],
        prices[p.loan_token],
        p.collateral_decimals,
        p.loan_decimals,
    ))
}

/// Seconds per year, for rates as APRs.
const YEAR: u64 = 365 * 24 * 60 * 60;
/// Wad to ray.
const WAD_TO_RAY: u64 = 1_000_000_000;

impl Protocol for Morpho {
    /// `supply` of `amount` assets.
    fn supply(
        &mut self,
        now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
    ) -> Result<(), Error> {
        let now = block_timestamp(now_ms);
        self.supply(now, market, amount, U256::ZERO, account)
            .map(|_| ())
    }

    /// `withdraw` of `amount` assets, or of all the shares for `U256::MAX`.
    fn withdraw(
        &mut self,
        now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
        _prices: &[U256],
    ) -> Result<U256, Error> {
        let now = block_timestamp(now_ms);
        self.atomic(market, |m, fr| {
            m.accrue(now, fr)?;
            let (assets, shares) = if amount == U256::MAX {
                (U256::ZERO, m.position(account).supply_shares)
            } else {
                (amount, U256::ZERO)
            };
            Ok(m.withdraw(now, fr, assets, shares, account)?.0)
        })
    }

    /// `borrow` of `amount` assets.
    fn borrow(
        &mut self,
        now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
        prices: &[U256],
    ) -> Result<(), Error> {
        let price = self.price(market, prices)?;
        self.borrow(
            block_timestamp(now_ms),
            market,
            amount,
            U256::ZERO,
            account,
            price,
        )
        .map(|_| ())
    }

    /// `repay` of `amount` assets, or of all the shares if `amount` covers the debt.
    fn repay(
        &mut self,
        now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
    ) -> Result<U256, Error> {
        let now = block_timestamp(now_ms);
        self.atomic(market, |m, fr| {
            m.accrue(now, fr)?;
            let shares = u(m.position(account).borrow_shares);
            let debt = math(to_assets_up(
                shares,
                u(m.market.total_borrow_assets),
                u(m.market.total_borrow_shares),
            ))?;
            let (assets, shares) = if amount >= debt {
                (U256::ZERO, shares)
            } else {
                (amount, U256::ZERO)
            };
            Ok(m.repay(now, fr, assets, shares, account)?.0)
        })
    }

    /// `supplyCollateral`.
    fn supply_collateral(
        &mut self,
        _now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
    ) -> Result<(), Error> {
        self.supply_collateral(market, amount, account)
    }

    /// `withdrawCollateral`; `U256::MAX` withdraws all the collateral.
    fn withdraw_collateral(
        &mut self,
        now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
        prices: &[U256],
    ) -> Result<U256, Error> {
        let price = self.price(market, prices)?;
        let amount = if amount == U256::MAX {
            u(self.position(market, account).collateral)
        } else {
            amount
        };
        self.withdraw_collateral(block_timestamp(now_ms), market, amount, account, price)?;
        Ok(amount)
    }

    /// `accrueInterest` on every market.
    fn accrue(&mut self, now_ms: u64) -> Result<(), Error> {
        let (now, fr) = (block_timestamp(now_ms), self.fee_recipient);
        let mut markets = self.markets.clone();
        for m in &mut markets {
            m.accrue(now, fr)?;
        }
        self.markets = markets;
        Ok(())
    }

    /// `liquidate` in market `collateral == debt`, repaying the borrower's shares worth up to
    /// `debt_to_cover` (all of them if it covers the debt), or seizing all the collateral if
    /// those shares would seize more. Liquidation fees are part of the incentive: no protocol
    /// fee. `bad_debt` if debt was socialised.
    fn liquidate(
        &mut self,
        now_ms: u64,
        _liquidator: AccountId,
        borrower: AccountId,
        collateral: MarketId,
        debt: MarketId,
        debt_to_cover: U256,
        prices: &[U256],
    ) -> Result<Liquidation, Error> {
        if collateral != debt {
            return Err(Error::InconsistentInput);
        }
        let price = self.price(debt, prices)?;
        let now = block_timestamp(now_ms);
        let l = self.atomic(debt, |m, fr| {
            m.accrue(now, fr)?;
            let lif = m.liquidation_incentive_factor()?;
            let p = m.position(borrower);
            let (ta, ts) = (
                u(m.market.total_borrow_assets),
                u(m.market.total_borrow_shares),
            );
            let all = u(p.borrow_shares);
            let shares = if debt_to_cover >= math(to_assets_up(all, ta, ts))? {
                all
            } else {
                math(to_shares_down(debt_to_cover, ta, ts))?
            };
            let seized = math(mul_div_down(
                math(w_mul_down(math(to_assets_down(shares, ta, ts))?, lif))?,
                ORACLE_PRICE_SCALE,
                price,
            ))?;
            if seized > u(p.collateral) {
                m.liquidate(now, fr, borrower, u(p.collateral), U256::ZERO, price)
            } else {
                m.liquidate(now, fr, borrower, U256::ZERO, shares, price)
            }
        })?;
        Ok(Liquidation {
            debt_repaid: l.repaid_assets,
            collateral_received: l.seized_assets,
            protocol_fee: U256::ZERO,
            bad_debt: !l.bad_debt_shares.is_zero(),
        })
    }

    /// Derived by LenSym (Morpho has only the boolean `_isHealthy`): the lowest, over the
    /// markets the account borrows in, of `wDivDown(maxBorrow, borrowed)` with `_isHealthy`'s
    /// `maxBorrow` and `borrowed` (L527-539) after accrual to `now_ms`. Wad, rounded down, so
    /// below 1 exactly when `_isHealthy` is false in some market.
    fn health_factor(
        &self,
        now_ms: u64,
        account: AccountId,
        prices: &[U256],
    ) -> Result<U256, Error> {
        let mut hf = U256::MAX;
        for market in 0..self.markets.len() {
            hf = hf.min(self.market_health_factor(now_ms, account, market, prices)?);
        }
        Ok(hf)
    }

    /// Supply shares as assets (rounded down), collateral, borrow shares as assets (rounded up),
    /// with interest to `now_ms`.
    fn position(&self, now_ms: u64, account: AccountId, market: MarketId) -> protocol::Position {
        let m = &self.markets[market];
        let p = m.position(account);
        let Some((t, fee_shares, _)) = m.accrued(block_timestamp(now_ms)) else {
            return protocol::Position {
                supplied: U256::MAX,
                collateral: u(p.collateral),
                debt: U256::MAX,
            };
        };
        let mut shares = p.supply_shares;
        if account == self.fee_recipient {
            shares = shares.saturating_add(fee_shares);
        }
        protocol::Position {
            supplied: to_assets_down(shares, u(t.total_supply_assets), u(t.total_supply_shares))
                .unwrap_or(U256::MAX),
            collateral: u(p.collateral),
            debt: to_assets_up(
                u(p.borrow_shares),
                u(t.total_borrow_assets),
                u(t.total_borrow_shares),
            )
            .unwrap_or(U256::MAX),
        }
    }

    /// Totals with interest to `now_ms`, and:
    /// - `variable_borrow_rate`: the IRM's borrow rate at `now_ms` (its curve at the current
    ///   utilisation and `rateAtTarget`; 0 for [`Irm::None`]), a per-second wad, as an APR ray
    ///   (times one 365-day year and 1e9, exact);
    /// - `liquidity_rate`: borrow rate × utilisation × (1 − fee), rounded down;
    /// - `deficit`: the bad debt socialised so far (Morpho writes it off from the suppliers
    ///   at once; this is LenSym's running total);
    /// - `treasury_accrued`: the fee recipient's supply shares as assets (rounded down);
    /// - `treasury_fees`: 0 (Morpho has no liquidation protocol fee).
    fn market_state(&self, now_ms: u64, market: MarketId) -> MarketState {
        let m = &self.markets[market];
        let now = block_timestamp(now_ms);
        let Some((t, fee_shares, rate_at_target)) = m.accrued(now) else {
            return MarketState {
                supplied: U256::MAX,
                debt: U256::MAX,
                cash: U256::MAX,
                ..MarketState::default()
            };
        };
        let (supply, borrow) = (u(t.total_supply_assets), u(t.total_borrow_assets));
        let rate = match m.params.irm {
            Irm::None => Some(U256::ZERO),
            // `t.last_update == now`: no adaptation, the curve at the current utilisation.
            Irm::AdaptiveCurve => borrow_rate(
                rate_at_target,
                t.total_supply_assets,
                t.total_borrow_assets,
                u128::from(now),
                U256::from(now),
            )
            .map(|(r, _)| r),
        };
        let borrow_apr = rate
            .and_then(|r| r.checked_mul(U256::from(YEAR * WAD_TO_RAY)))
            .unwrap_or(U256::MAX);
        let liquidity_rate = if supply.is_zero() {
            U256::ZERO
        } else {
            mul_div_down(borrow_apr, borrow, supply)
                .and_then(|x| mul_div_down(x, WAD - u(t.fee), WAD))
                .unwrap_or(U256::MAX)
        };
        let shares = m
            .position(self.fee_recipient)
            .supply_shares
            .saturating_add(fee_shares);
        MarketState {
            supplied: supply,
            debt: borrow,
            cash: supply.saturating_sub(borrow),
            liquidity_rate,
            variable_borrow_rate: borrow_apr,
            deficit: m.bad_debt,
            treasury_accrued: to_assets_down(shares, supply, u(t.total_supply_shares))
                .unwrap_or(U256::MAX),
            treasury_fees: U256::ZERO,
        }
    }

    fn market_assets(&self, market: MarketId) -> MarketAssets {
        let p = &self.markets[market].params;
        MarketAssets {
            loan: p.loan_token,
            collateral: p.collateral_token,
        }
    }

    /// `(m, m)` for every market `m` where the borrower has debt and collateral.
    fn liquidation_pairs(&self, borrower: AccountId) -> Vec<(MarketId, MarketId)> {
        (0..self.markets.len())
            .filter(|&i| {
                let p = self.markets[i].position(borrower);
                p.borrow_shares != 0 && p.collateral != 0
            })
            .map(|i| (i, i))
            .collect()
    }

    fn hash_state(&self, accounts: AccountId, put: &mut dyn FnMut(U256)) {
        for m in &self.markets {
            let t = &m.market;
            for x in [
                u(t.total_supply_assets),
                u(t.total_supply_shares),
                u(t.total_borrow_assets),
                u(t.total_borrow_shares),
                U256::from(t.last_update),
                u(t.fee),
                m.rate_at_target.into_raw(),
                m.bad_debt,
            ] {
                put(x);
            }
            for account in 0..accounts {
                let p = m.position(account);
                put(p.supply_shares);
                put(u(p.borrow_shares));
                put(u(p.collateral));
            }
        }
    }
}

#[cfg(test)]
mod tests;
