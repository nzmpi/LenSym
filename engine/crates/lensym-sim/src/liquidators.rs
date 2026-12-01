//! Rule-based liquidators.
//!
//! - Trigger: after an on-chain price change, a capital arrival, a successful withdrawal
//!   or a successful liquidation, every liquidator looks for borrowers with a health
//!   factor below 1 at on-chain prices. For each it opens one attempt per
//!   (liquidator, borrower), `reaction_delay_ms` later.
//! - Attempt: for every (collateral, debt) pair of the borrower, a dry run of the
//!   liquidation repays up to the liquidator's wallet balance of the debt asset (the pool
//!   applies the close factor). Profit, in USD at true prices, is the sale proceeds of
//!   the seized collateral after price impact, minus the debt repaid, minus gas. The most
//!   profitable pair runs if its profit is > 0; otherwise nothing happens until the next
//!   trigger. A failed or unprofitable attempt opens no new one.
//! - After a liquidation, the seized collateral (underlying, not aTokens) is sold at once
//!   for the debt asset, at the true price with impact; buying the debt asset has none.
//!   No sale when they are the same asset. Gas is not paid from the wallet: it only
//!   lowers the USD PnL.
//! - shortcut: a health factor that drops below 1 through interest alone is seen at the
//!   next trigger (normally the next oracle update, heartbeats included); add a periodic scan if
//!   scenarios need it sooner.
//! - Wallets sit outside the pool. `bridged_capital` is sent as one bridge message at
//!   t = 0 and credited on arrival, or lost if dropped.

use lensym_aave::liquidation::HEALTH_FACTOR_LIQUIDATION_THRESHOLD;
use lensym_aave::{AavePool, AccountId, Liquidation, Protocol, U256};
use lensym_market::price::parse_u256;
use lensym_proto::v1 as proto;

use crate::metrics::{LiquidationRecord, usd};
use crate::{LiquidationAttempt, ScenarioError, World, asset_id, invalid};

/// One liquidator's parameters and state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Liquidator {
    pub name: String,
    pub reaction_delay_ms: u64,
    /// Wad USD.
    pub gas_cost_usd: U256,
    /// Token units per asset.
    pub wallet: Vec<U256>,
    /// Arrives over the bridge; token units per asset.
    pub bridged: Vec<U256>,
    /// Sum of the profits of its liquidations, net of gas; wad USD.
    pub pnl_usd: U256,
    pub liquidations: u64,
}

impl Liquidator {
    pub(crate) fn new(s: &proto::Scenario, l: &proto::Liquidator) -> Result<Self, ScenarioError> {
        let amounts = |list: &[proto::TokenAmount], field| {
            let mut v = vec![U256::ZERO; s.assets.len()];
            for t in list {
                let i = asset_id(s, &t.asset, field)?;
                let x = parse_u256(&t.amount, field)?;
                v[i] = v[i].checked_add(x).ok_or(invalid(field, "overflows"))?;
            }
            Ok::<_, ScenarioError>(v)
        };
        Ok(Self {
            name: l.name.clone(),
            reaction_delay_ms: l.reaction_delay_ms,
            gas_cost_usd: parse_u256(&l.gas_cost_usd, "liquidators.gas_cost_usd")?,
            wallet: amounts(&l.capital, "liquidators.capital")?,
            bridged: amounts(&l.bridged_capital, "liquidators.bridged_capital")?,
            pnl_usd: U256::ZERO,
            liquidations: 0,
        })
    }

    pub(crate) fn credit_bridged(&mut self) {
        for (w, b) in self.wallet.iter_mut().zip(&self.bridged) {
            *w = w.saturating_add(*b);
        }
    }
}

/// A dry-run liquidation and its outcome.
struct Plan {
    pool: AavePool,
    collateral: usize,
    debt: usize,
    result: Liquidation,
    /// Wad USD.
    proceeds: U256,
    profit: U256,
}

impl World {
    /// Opens an attempt for every (liquidator, borrower) with HF < 1 and none pending.
    pub(crate) fn scan(&mut self, now: u64) {
        if self.liquidators.is_empty() {
            return;
        }
        let prices = self.pool_prices();
        for borrower in 0..self.accounts.len() as u32 {
            // A borrower whose HF cannot be computed (math error) is left alone.
            let liquidatable = self
                .pool
                .health_factor(now, borrower, &prices)
                .is_ok_and(|hf| hf < HEALTH_FACTOR_LIQUIDATION_THRESHOLD);
            if !liquidatable {
                continue;
            }
            for (l, liq) in self.liquidators.iter().enumerate() {
                let l = l as u32;
                if self.pending.insert((l, borrower)) {
                    let at = now.saturating_add(liq.reaction_delay_ms);
                    let a = LiquidationAttempt {
                        liquidator: l,
                        borrower,
                    };
                    self.attempts.push((at, a));
                }
            }
        }
    }

    /// Runs the most profitable liquidation, if any is profitable. Returns whether one ran.
    pub(crate) fn attempt(&mut self, now: u64, a: &LiquidationAttempt) -> bool {
        self.pending.remove(&(a.liquidator, a.borrower));
        let Some(plan) = self.best_plan(now, a) else {
            return false;
        };
        let reserves = plan.pool.reserves();
        let (c, d) = (plan.collateral, plan.debt);
        let bought = if c == d {
            plan.result.collateral_received
        } else {
            plan.proceeds.saturating_mul(reserves[d].unit) / self.assets[d].true_price
        };
        let l = &mut self.liquidators[a.liquidator as usize];
        // The dry run repaid at most the wallet balance.
        l.wallet[d] = (l.wallet[d] - plan.result.debt_repaid).saturating_add(bought);
        l.pnl_usd = l.pnl_usd.saturating_add(plan.profit);
        l.liquidations += 1;
        let (tc, td) = (self.assets[c].true_price, self.assets[d].true_price);
        let r = plan.result;
        self.tracker.liquidations.push(LiquidationRecord {
            time_ms: now,
            liquidator: a.liquidator,
            borrower: a.borrower,
            collateral: c,
            debt: d,
            debt_repaid: r.debt_repaid,
            collateral_seized: r.collateral_received,
            protocol_fee: r.protocol_fee,
            bad_debt: r.bad_debt,
            debt_repaid_usd: usd(r.debt_repaid, td, reserves[d].unit),
            collateral_seized_usd: usd(r.collateral_received, tc, reserves[c].unit),
        });
        self.pool = plan.pool;
        true
    }

    fn best_plan(&self, now: u64, a: &LiquidationAttempt) -> Option<Plan> {
        let l = &self.liquidators[a.liquidator as usize];
        let id = (self.accounts.len() + a.liquidator as usize) as AccountId;
        let prices = self.pool_prices();
        let user = self.pool.user(a.borrower)?;
        let reserves = self.pool.reserves();
        let mut best: Option<Plan> = None;
        for c in (0..user.len()).filter(|&c| user[c].collateral) {
            for d in (0..user.len()).filter(|&d| !user[d].scaled_debt.is_zero()) {
                if l.wallet[d].is_zero() {
                    continue;
                }
                // shortcut: clones the whole pool per pair and attempt; fine at M3 sizes,
                // revisit for Monte Carlo runs with many accounts (M4).
                let mut pool = self.pool.clone();
                let Ok(result) = pool.liquidate(now, id, a.borrower, c, d, l.wallet[d], &prices)
                else {
                    continue;
                };
                let seized = usd(
                    result.collateral_received,
                    self.assets[c].true_price,
                    reserves[c].unit,
                );
                let proceeds = if c == d {
                    seized
                } else {
                    self.assets[c].depth.proceeds(seized)
                };
                let repaid = usd(
                    result.debt_repaid,
                    self.assets[d].true_price,
                    reserves[d].unit,
                );
                let Some(profit) = proceeds
                    .checked_sub(repaid)
                    .and_then(|x| x.checked_sub(l.gas_cost_usd))
                    .filter(|p| !p.is_zero())
                else {
                    continue;
                };
                if best.as_ref().is_none_or(|b| profit > b.profit) {
                    best = Some(Plan {
                        pool,
                        collateral: c,
                        debt: d,
                        result,
                        proceeds,
                        profit,
                    });
                }
            }
        }
        best
    }
}
