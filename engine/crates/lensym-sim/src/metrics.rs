//! Per-path metrics: snapshots over time, the liquidations, and an end-of-path summary.
//!
//! - Snapshots are read-only (no interest accrual), so taking them never changes the
//!   simulation. One at time `t` shows the state before the other events at `t`; the
//!   last one, at the horizon, shows the final state.
//! - USD values are wad USD at true prices; health factors use on-chain prices, as the
//!   protocol does. Token amounts are token units; rates and utilisation are ray.
//! - Per-market values are one entry per market: an Aave reserve (asset order) or a Morpho
//!   market (scenario order), in the existing reserve columns. For Morpho, see
//!   [`ReserveSnapshot`]; its health factor is LenSym's derived one (see
//!   `lensym_morpho::Morpho`'s `health_factor`): the lowest over the account's borrowing
//!   markets of `maxBorrow * 1e18 / borrowed`, rounded down.
//! - The maximum oracle error and staleness are exact: the error changes only at price
//!   steps and oracle arrivals, and staleness peaks just before an arrival or at the
//!   horizon, which is where they are tracked.

use lensym_protocol::{AccountId, HEALTH_FACTOR_LIQUIDATION_THRESHOLD, U256};
use ruint::uint;

use crate::{SimProtocol, World};

/// At most this many snapshots per path.
pub const MAX_SNAPSHOTS: u64 = 10_000;

/// Upper edges (wad, exclusive) of the health-factor buckets; the last bucket is `>= 2`.
pub const HF_BUCKET_EDGES: [U256; 6] = [
    uint!(1_000_000_000_000_000_000_U256),
    uint!(1_050_000_000_000_000_000_U256),
    uint!(1_100_000_000_000_000_000_U256),
    uint!(1_250_000_000_000_000_000_U256),
    uint!(1_500_000_000_000_000_000_U256),
    uint!(2_000_000_000_000_000_000_U256),
];

const RAY: U256 = uint!(1_000_000_000_000_000_000_000_000_000_U256);

/// What a path's metrics are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathMetrics {
    pub snapshots: Vec<Snapshot>,
    pub liquidations: Vec<LiquidationRecord>,
    pub summary: Summary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub time_ms: u64,
    /// One per market: Aave reserves in asset order, Morpho markets in scenario order.
    pub reserves: Vec<ReserveSnapshot>,
    /// One per asset.
    pub prices: Vec<PriceSnapshot>,
    /// Accounts with debt, by [`HF_BUCKET_EDGES`]; 7 buckets.
    pub hf_buckets: Vec<HfBucket>,
    /// Debt of accounts with HF < 1 (Morpho: of their markets with HF < 1), wad USD.
    pub liquidatable_debt_usd: U256,
    /// Lowest HF of an account with debt; `U256::MAX` if none.
    pub min_hf: U256,
}

/// One market, in the loan asset's token units. For Morpho: `cash` is supply minus borrow,
/// the rates are APRs derived from the IRM's current per-second borrow rate (supply rate =
/// borrow rate × utilisation × (1 − fee)), `deficit` is the bad debt socialised so far,
/// `treasury_accrued` is the fee recipient's supply, and `treasury_fees` is 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReserveSnapshot {
    /// Token units.
    pub supplied: U256,
    pub debt: U256,
    /// Virtual underlying balance.
    pub cash: U256,
    /// debt / (cash + debt), ray.
    pub utilisation: U256,
    /// As stored (last update), ray.
    pub liquidity_rate: U256,
    pub variable_borrow_rate: U256,
    /// Written-off debt, token units.
    pub deficit: U256,
    /// Reserve-factor income not minted yet, token units.
    pub treasury_accrued: U256,
    /// Liquidation protocol fees received, token units.
    pub treasury_fees: U256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceSnapshot {
    /// Wad USD.
    pub true_price: U256,
    pub on_chain_price: U256,
    /// (on-chain - true) / true, bps, saturating.
    pub error_bps: i64,
    /// now - publish time of the on-chain price.
    pub staleness_ms: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HfBucket {
    pub accounts: u32,
    /// Wad USD.
    pub debt_usd: U256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiquidationRecord {
    pub time_ms: u64,
    /// Index in `Scenario.liquidators`.
    pub liquidator: u32,
    pub borrower: AccountId,
    /// Market ids (for Aave, reserve = asset index; for Morpho, both are the market).
    pub collateral: usize,
    pub debt: usize,
    /// Token units.
    pub debt_repaid: U256,
    /// To the liquidator, net of the protocol fee.
    pub collateral_seized: U256,
    pub protocol_fee: U256,
    /// The borrower's remaining debt was written off.
    pub bad_debt: bool,
    /// Wad USD at the true prices of that time.
    pub debt_repaid_usd: U256,
    pub collateral_seized_usd: U256,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// Deficit per market at the horizon, loan token units.
    pub deficit: Vec<U256>,
    /// The same, wad USD at the horizon's true prices.
    pub deficit_usd: U256,
    /// Sum over accounts (Morpho: over each account's markets) of debt minus collateral where
    /// collateral is worth less, wad USD at the horizon's true prices. Separate from (never added to) the deficit.
    pub insolvent_debt_usd: U256,
    pub liquidations: u64,
    pub debt_repaid_usd: U256,
    pub collateral_seized_usd: U256,
    /// In scenario order.
    pub liquidators: Vec<LiquidatorSummary>,
    /// Lowest [`Snapshot::min_hf`].
    pub min_hf: U256,
    /// Per asset.
    pub max_abs_oracle_error_bps: Vec<u64>,
    pub max_staleness_ms: Vec<u64>,
    pub withdrawals_served: u32,
    pub withdrawals_failed: u32,
    /// Failed withdrawals at the true price of their time, wad USD.
    pub withdrawals_unserved_usd: U256,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiquidatorSummary {
    pub liquidations: u64,
    /// Wad USD.
    pub pnl_usd: U256,
    /// Token units per asset.
    pub wallet: Vec<U256>,
}

/// What the world accumulates for the metrics while a path runs.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tracker {
    pub snapshots: Vec<Snapshot>,
    pub liquidations: Vec<LiquidationRecord>,
    pub max_error_bps: Vec<u64>,
    pub max_staleness_ms: Vec<u64>,
    pub unserved_usd: U256,
}

/// `amount` token units at `price` (wad USD per whole token), wad USD.
pub(crate) fn usd(amount: U256, price: U256, unit: U256) -> U256 {
    amount.saturating_mul(price) / unit
}

fn error_bps(on_chain: U256, truth: U256) -> i64 {
    let bps = on_chain.abs_diff(truth).saturating_mul(U256::from(10_000)) / truth;
    let bps = i64::try_from(bps).unwrap_or(i64::MAX);
    if on_chain < truth { -bps } else { bps }
}

/// One account's collateral and debt, wad USD at true prices.
struct AccountValue {
    collateral_usd: U256,
    debt_usd: U256,
    /// Debt not covered by the collateral backing it: over all markets for Aave, summed
    /// per market for isolated markets (Morpho).
    shortfall_usd: U256,
}

impl<P: SimProtocol> World<P> {
    /// The account's collateral and debt at `now_ms`, wad USD at true prices.
    fn account_value(&self, now_ms: u64, account: AccountId) -> AccountValue {
        let mut v = AccountValue {
            collateral_usd: U256::ZERO,
            debt_usd: U256::ZERO,
            shortfall_usd: U256::ZERO,
        };
        for m in 0..self.markets {
            let (collateral, debt) = self.market_value(now_ms, account, m);
            v.collateral_usd = v.collateral_usd.saturating_add(collateral);
            v.debt_usd = v.debt_usd.saturating_add(debt);
            if P::ISOLATED {
                let short = debt.saturating_sub(collateral);
                v.shortfall_usd = v.shortfall_usd.saturating_add(short);
            }
        }
        if !P::ISOLATED {
            v.shortfall_usd = v.debt_usd.saturating_sub(v.collateral_usd);
        }
        v
    }

    /// The account's (collateral, debt) in market `m` at `now_ms`, wad USD at true prices.
    fn market_value(&self, now_ms: u64, account: AccountId, m: usize) -> (U256, U256) {
        let p = self.pool.position(now_ms, account, m);
        let assets = self.pool.market_assets(m);
        let value = |x, a: usize| usd(x, self.assets[a].true_price, self.assets[a].unit);
        (
            value(p.collateral, assets.collateral),
            value(p.debt, assets.loan),
        )
    }

    /// The liquidatable part of the debt of an account with HF < 1: all of it for Aave, the
    /// debt of its markets with HF < 1 for isolated markets.
    fn liquidatable_debt(
        &self,
        now_ms: u64,
        account: AccountId,
        v: &AccountValue,
        prices: &[U256],
    ) -> U256 {
        if !P::ISOLATED {
            return v.debt_usd;
        }
        (0..self.markets)
            .filter(|&m| {
                // As for the account's HF, a market whose HF cannot be computed counts.
                self.pool
                    .market_health_factor(now_ms, account, m, prices)
                    .unwrap_or(U256::ZERO)
                    < HEALTH_FACTOR_LIQUIDATION_THRESHOLD
            })
            .fold(U256::ZERO, |s, m| {
                s.saturating_add(self.market_value(now_ms, account, m).1)
            })
    }

    /// The state at `now_ms`, read only.
    pub(crate) fn snapshot(&self, now_ms: u64) -> Snapshot {
        let reserves = (0..self.markets)
            .map(|i| {
                let r = self.pool.market_state(now_ms, i);
                let total = r.cash.saturating_add(r.debt);
                ReserveSnapshot {
                    supplied: r.supplied,
                    debt: r.debt,
                    cash: r.cash,
                    utilisation: if total.is_zero() {
                        U256::ZERO
                    } else {
                        r.debt.saturating_mul(RAY) / total
                    },
                    liquidity_rate: r.liquidity_rate,
                    variable_borrow_rate: r.variable_borrow_rate,
                    deficit: r.deficit,
                    treasury_accrued: r.treasury_accrued,
                    treasury_fees: r.treasury_fees,
                }
            })
            .collect();
        let prices = self
            .assets
            .iter()
            .map(|a| PriceSnapshot {
                true_price: a.true_price,
                on_chain_price: a.chain.price(),
                error_bps: error_bps(a.chain.price(), a.true_price),
                staleness_ms: now_ms.saturating_sub(a.chain.current().published_at),
            })
            .collect();
        let mut hf_buckets = vec![HfBucket::default(); HF_BUCKET_EDGES.len() + 1];
        let mut liquidatable_debt_usd = U256::ZERO;
        let mut min_hf = U256::MAX;
        let pool_prices = self.pool_prices();
        for account in 0..self.accounts.len() as AccountId {
            let v = self.account_value(now_ms, account);
            if v.debt_usd.is_zero() {
                continue;
            }
            let hf = self
                .pool
                .health_factor(now_ms, account, &pool_prices)
                .unwrap_or(U256::ZERO);
            min_hf = min_hf.min(hf);
            let b = &mut hf_buckets[HF_BUCKET_EDGES.partition_point(|&e| e <= hf)];
            b.accounts += 1;
            b.debt_usd = b.debt_usd.saturating_add(v.debt_usd);
            if hf < HEALTH_FACTOR_LIQUIDATION_THRESHOLD {
                let debt = self.liquidatable_debt(now_ms, account, &v, &pool_prices);
                liquidatable_debt_usd = liquidatable_debt_usd.saturating_add(debt);
            }
        }
        Snapshot {
            time_ms: now_ms,
            reserves,
            prices,
            hf_buckets,
            liquidatable_debt_usd,
            min_hf,
        }
    }

    /// Updates the oracle error maximum of `asset`; call after its true or on-chain price
    /// changes.
    pub(crate) fn track_error(&mut self, asset: usize) {
        let a = &self.assets[asset];
        let e = error_bps(a.chain.price(), a.true_price).unsigned_abs();
        let m = &mut self.tracker.max_error_bps[asset];
        *m = (*m).max(e);
    }

    /// Updates the staleness maximum of `asset`; call just before an on-chain arrival.
    pub(crate) fn track_staleness(&mut self, asset: usize, now_ms: u64) {
        let s = now_ms.saturating_sub(self.assets[asset].chain.current().published_at);
        let m = &mut self.tracker.max_staleness_ms[asset];
        *m = (*m).max(s);
    }

    /// The path's metrics, with the final snapshot at the horizon. Call after the run.
    pub fn metrics(&self) -> PathMetrics {
        let end = self.horizon_ms;
        let mut snapshots = self.tracker.snapshots.clone();
        snapshots.push(self.snapshot(end));
        let deficit: Vec<U256> = (0..self.markets)
            .map(|i| self.pool.market_state(end, i).deficit)
            .collect();
        let deficit_usd = deficit.iter().enumerate().fold(U256::ZERO, |s, (m, &d)| {
            let a = &self.assets[self.pool.market_assets(m).loan];
            s.saturating_add(usd(d, a.true_price, a.unit))
        });
        let insolvent_debt_usd = (0..self.accounts.len() as AccountId)
            .map(|a| self.account_value(end, a))
            .fold(U256::ZERO, |s, v| s.saturating_add(v.shortfall_usd));

        let liq = &self.tracker.liquidations;
        let sum = |f: fn(&LiquidationRecord) -> U256| {
            liq.iter().fold(U256::ZERO, |s, l| s.saturating_add(f(l)))
        };
        let mut max_staleness_ms = self.tracker.max_staleness_ms.clone();
        for (m, p) in max_staleness_ms
            .iter_mut()
            .zip(&snapshots.last().unwrap().prices)
        {
            *m = (*m).max(p.staleness_ms);
        }
        let outcomes = self.withdrawals.iter().filter_map(|w| w.outcome.as_ref());
        let summary = Summary {
            deficit,
            deficit_usd,
            insolvent_debt_usd,
            liquidations: liq.len() as u64,
            debt_repaid_usd: sum(|l| l.debt_repaid_usd),
            collateral_seized_usd: sum(|l| l.collateral_seized_usd),
            liquidators: self
                .liquidators
                .iter()
                .map(|l| LiquidatorSummary {
                    liquidations: l.liquidations,
                    pnl_usd: l.pnl_usd,
                    wallet: l.wallet.clone(),
                })
                .collect(),
            min_hf: snapshots
                .iter()
                .map(|s| s.min_hf)
                .min()
                .unwrap_or(U256::MAX),
            max_abs_oracle_error_bps: self.tracker.max_error_bps.clone(),
            max_staleness_ms,
            withdrawals_served: outcomes.clone().filter(|o| o.is_ok()).count() as u32,
            withdrawals_failed: outcomes.filter(|o| o.is_err()).count() as u32,
            withdrawals_unserved_usd: self.tracker.unserved_usd,
        };
        PathMetrics {
            snapshots,
            liquidations: liq.clone(),
            summary,
        }
    }
}
