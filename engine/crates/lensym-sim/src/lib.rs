//! One simulated path of a [`Scenario`]: the [`World`] model that ties the lending protocol
//! (Aave or Morpho Blue, read and driven through [`Protocol`]) to the market (true prices,
//! oracle, bridge) and to scripted withdrawals. [`AnyWorld`] picks the protocol: Morpho when
//! `morpho_markets` is non-empty, else Aave.
//!
//! - Prices: each asset's [`PricePath`] steps on its own events. The pool reads only the
//!   on-chain oracle price, converted from wad to the 8-decimal USD base currency; Morpho
//!   turns those into each market's oracle price (`lensym_morpho::oracle_price`).
//! - Oracle: each publish is delivered on chain after its latency, over the bridge when
//!   `via_bridge` (so it may be delayed, held by a halt, or lost). One heartbeat event is
//!   scheduled per publish; a stale one does nothing.
//! - Positions are opened at t = 0, before any event, at the initial prices; after that
//!   their accounts are passive.
//! - Withdrawals are all or nothing, as in Aave; each one's outcome is kept in the state.
//!   Morpho scenarios have none yet.
//! - Morpho: the markets are created at t = 0 in scenario order (market id = index in
//!   `morpho_markets`), fees accrue to an account after the liquidators, and positions name
//!   their market.
//! - Liquidators: see [`liquidators`].
//! - Metrics: see [`metrics`].
//!
//! [`Model::apply`] has no RNG, so a price step carries a seed drawn in [`Model::react`]
//! and builds its own RNG from it: every random outcome is in the event log.

use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;

use lensym_aave::rates::InterestRateData;
use lensym_aave::{AavePool, ReserveConfig};
use lensym_engine::{Ctx, EventLog, Model, Rng, run_path};
use lensym_market::bridge::Bridge;
use lensym_market::liquidity::Depth;
use lensym_market::oracle::{OnChainPrice, OracleFeed, Published};
use lensym_market::price::{ParamError, PricePath, parse_u256};
use lensym_morpho::math_lib::WAD;
use lensym_morpho::{Irm, MAX_FEE, MarketParams, Morpho};
use lensym_proto::v1::{MarketAmount, MorphoIrm, Scenario};
use lensym_protocol::{AccountId, Error as PoolError, Protocol, U256};
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::SeedableRng;
use sha2::{Digest, Sha256};

pub mod liquidators;
pub mod metrics;

use liquidators::Liquidator;
use metrics::{MAX_SNAPSHOTS, PathMetrics, Tracker, usd};

/// Wad USD to Aave's 8-decimal base currency.
const WAD_PER_BASE: u64 = 10_000_000_000;

/// Most price ticks, and most oracle heartbeats, per asset over the horizon. A path's
/// events are held in memory, so a tiny tick or heartbeat would exhaust it.
pub const MAX_STEPS: u64 = 1_000_000;

/// An invalid scenario: bad input, not a runtime condition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScenarioError {
    pub field: &'static str,
    pub reason: String,
}

impl std::fmt::Display for ScenarioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.reason)
    }
}

impl std::error::Error for ScenarioError {}

impl From<ParamError> for ScenarioError {
    fn from(e: ParamError) -> Self {
        invalid(e.field, e.reason)
    }
}

fn invalid(field: &'static str, reason: impl ToString) -> ScenarioError {
    ScenarioError {
        field,
        reason: reason.to_string(),
    }
}

/// An event of a path, from `proto/lensym/v1/event.proto`. Its prost encoding is the
/// event-log format.
pub use lensym_proto::v1::event::Kind;
pub use lensym_proto::v1::{
    CapitalArrival, Event, Heartbeat, LiquidationAttempt, OracleArrival, PriceStep, SendCapital,
    TakeSnapshot, Withdraw,
};

fn event(kind: Kind) -> Event {
    Event { kind: Some(kind) }
}

struct Asset {
    path: PricePath,
    feed: OracleFeed,
    chain: OnChainPrice,
    via_bridge: bool,
    depth: Depth,
    /// Wad USD.
    true_price: U256,
    /// `10^decimals`.
    unit: U256,
}

/// A scripted withdrawal, resolved to ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Withdrawal {
    pub at_ms: u64,
    pub account: AccountId,
    pub reserve: usize,
    pub amount: U256,
    /// `None` until it runs; then the amount withdrawn or the pool's revert reason.
    pub outcome: Option<Result<U256, PoolError>>,
}

/// What the sim needs from a protocol beyond [`Protocol`].
pub trait SimProtocol: Protocol + Clone {
    /// Markets are isolated (Morpho): collateral backs only its own market's debt. Otherwise
    /// all collateral backs all debt (Aave).
    const ISOLATED: bool;

    /// The health factor of `account` in `market` alone; only called when [`Self::ISOLATED`].
    fn market_health_factor(
        &self,
        now_ms: u64,
        account: AccountId,
        market: usize,
        prices: &[U256],
    ) -> Result<U256, PoolError>;
}

impl SimProtocol for AavePool {
    const ISOLATED: bool = false;

    /// The account's health factor: Aave's collateral is shared.
    fn market_health_factor(
        &self,
        now_ms: u64,
        account: AccountId,
        _market: usize,
        prices: &[U256],
    ) -> Result<U256, PoolError> {
        self.health_factor(now_ms, account, prices)
    }
}

impl SimProtocol for Morpho {
    const ISOLATED: bool = true;

    fn market_health_factor(
        &self,
        now_ms: u64,
        account: AccountId,
        market: usize,
        prices: &[U256],
    ) -> Result<U256, PoolError> {
        Morpho::market_health_factor(self, now_ms, account, market, prices)
    }
}

/// The state of one path, with protocol `P`.
pub struct World<P = AavePool> {
    pool: P,
    assets: Vec<Asset>,
    bridge: Option<Bridge>,
    /// Position accounts, in scenario order; the index is the [`AccountId`].
    accounts: Vec<String>,
    withdrawals: Vec<Withdrawal>,
    /// In scenario order; liquidator `i` is [`AccountId`] `accounts.len() + i`.
    liquidators: Vec<Liquidator>,
    /// Scheduled `(liquidator, borrower)` attempts: at most one per pair.
    pending: BTreeSet<(u32, u32)>,
    /// Number of markets: Aave reserves (one per asset) or Morpho markets.
    markets: usize,
    /// Oracle updates published by the event being processed, for `react` to deliver.
    published: Vec<(usize, Published)>,
    /// Liquidation attempts the event being processed opened, for `react` to schedule.
    attempts: Vec<(u64, LiquidationAttempt)>,
    horizon_ms: u64,
    tracker: Tracker,
}

/// Checks the scenario's horizon and assets: their reserve configs (empty for Morpho) and
/// assets with `unit` still 0.
fn check_assets(scenario: &Scenario) -> Result<(Vec<ReserveConfig>, Vec<Asset>), ScenarioError> {
    let interval = scenario.snapshot_interval_ms;
    if interval == 0 {
        return Err(invalid("snapshot_interval_ms", "must be > 0"));
    }
    // Before the horizon, plus the one at the horizon.
    if scenario.horizon_ms.div_ceil(interval) >= MAX_SNAPSHOTS {
        return Err(invalid(
            "snapshot_interval_ms",
            "more than 10,000 snapshots",
        ));
    }
    let morpho = !scenario.morpho_markets.is_empty();
    let mut configs = Vec::new();
    let mut assets = Vec::new();
    for (i, a) in scenario.assets.iter().enumerate() {
        if scenario.assets[..i].iter().any(|b| b.symbol == a.symbol) {
            return Err(invalid("assets.symbol", "duplicate"));
        }
        if parse_u256(&a.initial_price, "initial_price")? < U256::from(WAD_PER_BASE) {
            return Err(invalid(
                "initial_price",
                "must be >= 1e10 (one 8-decimal base unit)",
            ));
        }
        if !morpho {
            configs.push(reserve_config(a)?);
        } else if a.reserve.is_some() {
            return Err(invalid(
                "reserve",
                "not allowed with morpho_markets: a scenario has Aave reserves or Morpho markets, not both",
            ));
        }
        let process = a
            .price_process
            .as_ref()
            .ok_or(invalid("price_process", "is required"))?;
        let oracle = a.oracle.as_ref().ok_or(invalid("oracle", "is required"))?;
        let (feed, chain) = OracleFeed::new(oracle, &a.initial_price)?;
        assets.push(Asset {
            path: PricePath::new(process, &a.initial_price)?,
            feed,
            true_price: chain.price(),
            chain,
            via_bridge: oracle.via_bridge,
            depth: Depth::new(a.liquidity.as_ref())?,
            // Set from the pool, which validates the decimals.
            unit: U256::ZERO,
        });
        // Both intervals are > 0: PricePath::new and OracleFeed::new check it.
        if scenario.horizon_ms / process.tick_interval_ms > MAX_STEPS {
            return Err(invalid("tick_interval_ms", "more than 1,000,000 ticks"));
        }
        if scenario.horizon_ms / oracle.heartbeat_ms > MAX_STEPS {
            return Err(invalid(
                "oracle.heartbeat_ms",
                "more than 1,000,000 heartbeats",
            ));
        }
    }
    Ok((configs, assets))
}

impl World {
    /// Validates an Aave `scenario` (untrusted JSON), opens its positions at t = 0, and
    /// returns the world with the path's initial events. A Morpho scenario is refused: see
    /// [`AnyWorld::new`].
    pub fn new(scenario: &Scenario) -> Result<(Self, Vec<(u64, Event)>), ScenarioError> {
        let (configs, mut assets) = check_assets(scenario)?;
        if !scenario.morpho_markets.is_empty() {
            return Err(invalid(
                "morpho_markets",
                "a Morpho scenario: build it with World::new_morpho or AnyWorld::new",
            ));
        }
        let pool = AavePool::new(configs).map_err(|e| invalid("assets.reserve", e))?;
        for (a, r) in assets.iter_mut().zip(pool.reserves()) {
            a.unit = r.unit;
        }
        let markets = assets.len();
        Self::assemble(scenario, pool, assets, markets)
    }
}

impl World<Morpho> {
    /// [`World::new`] for a Morpho `scenario`: one market per `morpho_markets` entry.
    pub fn new_morpho(scenario: &Scenario) -> Result<(Self, Vec<(u64, Event)>), ScenarioError> {
        let (_, mut assets) = check_assets(scenario)?;
        if scenario.morpho_markets.is_empty() {
            return Err(invalid("morpho_markets", "is required"));
        }
        check_morpho(scenario)?;
        let decimals: Vec<u8> = scenario.assets.iter().map(|a| a.decimals as u8).collect();
        for (a, &d) in assets.iter_mut().zip(&decimals) {
            a.unit = U256::from(10).pow(U256::from(d));
        }
        let fee_recipient = (scenario.positions.len() + scenario.liquidators.len()) as AccountId;
        let mut pool = Morpho::new(fee_recipient);
        for m in &scenario.morpho_markets {
            // check_morpho validated every field.
            let loan_token = asset_id(scenario, &m.loan_asset, "morpho_markets.loan_asset")?;
            let collateral_token = asset_id(
                scenario,
                &m.collateral_asset,
                "morpho_markets.collateral_asset",
            )?;
            let params = MarketParams {
                loan_token,
                collateral_token,
                irm: match m.irm() {
                    MorphoIrm::AdaptiveCurve => Irm::AdaptiveCurve,
                    _ => Irm::None,
                },
                lltv: parse_u256(&m.lltv, "morpho_markets.lltv")?,
                loan_decimals: decimals[loan_token],
                collateral_decimals: decimals[collateral_token],
            };
            let id = pool
                .create_market(0, params)
                .map_err(|e| invalid("morpho_markets", e))?;
            let fee = parse_u256(&m.fee, "morpho_markets.fee")?;
            if !fee.is_zero() {
                pool.set_fee(0, id, fee)
                    .map_err(|e| invalid("morpho_markets.fee", e))?;
            }
        }
        let markets = scenario.morpho_markets.len();
        Self::assemble(scenario, pool, assets, markets)
    }
}

impl<P: SimProtocol> World<P> {
    /// The protocol-independent rest of the constructors.
    fn assemble(
        scenario: &Scenario,
        pool: P,
        assets: Vec<Asset>,
        markets: usize,
    ) -> Result<(Self, Vec<(u64, Event)>), ScenarioError> {
        let interval = scenario.snapshot_interval_ms;
        let n_assets = assets.len();
        let bridge = Bridge::from_scenario(scenario)?;

        let mut accounts: Vec<String> = Vec::new();
        for p in &scenario.positions {
            if accounts.contains(&p.account) {
                return Err(invalid("positions.account", "duplicate"));
            }
            if scenario.morpho_markets.is_empty()
                && !(p.morpho_supplies.is_empty()
                    && p.morpho_collateral.is_empty()
                    && p.morpho_borrows.is_empty())
            {
                return Err(invalid(
                    "positions",
                    "morpho_supplies, morpho_collateral and morpho_borrows need morpho_markets",
                ));
            }
            accounts.push(p.account.clone());
        }

        let mut world = Self {
            pool,
            assets,
            bridge,
            accounts,
            withdrawals: Vec::new(),
            liquidators: Vec::new(),
            pending: BTreeSet::new(),
            markets,
            published: Vec::new(),
            attempts: Vec::new(),
            horizon_ms: scenario.horizon_ms,
            tracker: Tracker {
                max_error_bps: vec![0; n_assets],
                max_staleness_ms: vec![0; n_assets],
                ..Tracker::default()
            },
        };
        world.open_positions(scenario)?;
        for l in &scenario.liquidators {
            if world.account(&l.name).is_some() {
                return Err(invalid("liquidators.name", "duplicate account"));
            }
            let liquidator = Liquidator::new(scenario, l)?;
            world.liquidators.push(liquidator);
        }

        for w in &scenario.withdrawals {
            let account = world
                .account(&w.account)
                .filter(|&a| (a as usize) < world.accounts.len())
                .ok_or(invalid("withdrawals.account", "not a position account"))?;
            let reserve = asset_id(scenario, &w.asset, "withdrawals.asset")?;
            let amount = parse_u256(&w.amount, "withdrawals.amount")?;
            if amount.is_zero() {
                return Err(invalid("withdrawals.amount", "must be > 0"));
            }
            world.withdrawals.push(Withdrawal {
                at_ms: w.at_ms,
                account,
                reserve,
                amount,
                outcome: None,
            });
        }

        // Snapshots first, so each pops before every other event at its time: the state at
        // the start of the instant. The one at the horizon is taken by `World::metrics`,
        // after the last event.
        let snapshots = (0..scenario.horizon_ms).step_by(interval as usize);
        let mut initial: Vec<_> = snapshots
            .map(|t| (t, event(Kind::TakeSnapshot(TakeSnapshot {}))))
            .collect();
        for (i, a) in world.assets.iter().enumerate() {
            let asset = i as u32;
            // The first point is at t = 0 and draws nothing, so its seed is unused.
            initial.push((0, event(Kind::PriceStep(PriceStep { asset, seed: 0 }))));
            if let Some(t) = a.feed.heartbeat_due() {
                initial.push((t, event(Kind::Heartbeat(Heartbeat { asset }))));
            }
        }
        for (i, l) in world.liquidators.iter().enumerate() {
            if l.bridged.iter().any(|x| !x.is_zero()) {
                let liquidator = i as u32;
                initial.push((0, event(Kind::SendCapital(SendCapital { liquidator }))));
            }
        }
        for (index, w) in world.withdrawals.iter().enumerate() {
            let index = index as u32;
            initial.push((w.at_ms, event(Kind::Withdraw(Withdraw { index }))));
        }
        Ok((world, initial))
    }

    /// All supplies (Morpho: then collateral), then all borrows, in scenario order, at
    /// t = 0. Any failure rejects the scenario.
    fn open_positions(&mut self, scenario: &Scenario) -> Result<(), ScenarioError> {
        let prices = self.pool_prices();
        let market = |name: &str, field| {
            let markets = &scenario.morpho_markets;
            markets
                .iter()
                .position(|m| m.name == name)
                .ok_or(invalid(field, "unknown market"))
        };
        for (account, p) in scenario.positions.iter().enumerate() {
            let account = account as AccountId;
            for s in &p.supplies {
                let reserve = asset_id(scenario, &s.asset, "positions.supplies.asset")?;
                let amount = parse_u256(&s.amount, "positions.supplies.amount")?;
                self.pool
                    .supply(0, account, reserve, amount)
                    .map_err(|e| invalid("positions.supplies", e))?;
            }
            for s in &p.morpho_supplies {
                let m = market(&s.market, "positions.morpho_supplies.market")?;
                let amount = parse_u256(&s.amount, "positions.morpho_supplies.amount")?;
                self.pool
                    .supply(0, account, m, amount)
                    .map_err(|e| invalid("positions.morpho_supplies", e))?;
            }
            for c in &p.morpho_collateral {
                let m = market(&c.market, "positions.morpho_collateral.market")?;
                let amount = parse_u256(&c.amount, "positions.morpho_collateral.amount")?;
                self.pool
                    .supply_collateral(0, account, m, amount)
                    .map_err(|e| invalid("positions.morpho_collateral", e))?;
            }
        }
        for (account, p) in scenario.positions.iter().enumerate() {
            let account = account as AccountId;
            for b in &p.borrows {
                let reserve = asset_id(scenario, &b.asset, "positions.borrows.asset")?;
                let amount = parse_u256(&b.amount, "positions.borrows.amount")?;
                self.pool
                    .borrow(0, account, reserve, amount, &prices)
                    .map_err(|e| invalid("positions.borrows", e))?;
            }
            for b in &p.morpho_borrows {
                let m = market(&b.market, "positions.morpho_borrows.market")?;
                let amount = parse_u256(&b.amount, "positions.morpho_borrows.amount")?;
                self.pool
                    .borrow(0, account, m, amount, &prices)
                    .map_err(|e| invalid("positions.morpho_borrows", e))?;
            }
        }
        Ok(())
    }

    /// Token units `w` asks for at `now_ms`: its amount, or the balance for `U256::MAX`.
    fn withdrawal_amount(&self, now_ms: u64, w: &Withdrawal) -> U256 {
        if w.amount != U256::MAX {
            return w.amount;
        }
        self.pool.position(now_ms, w.account, w.reserve).supplied
    }

    pub fn pool(&self) -> &P {
        &self.pool
    }

    /// The [`AccountId`] of a position account or a liquidator.
    pub fn account(&self, name: &str) -> Option<AccountId> {
        let liquidators = self.liquidators.iter().map(|l| &l.name);
        self.accounts
            .iter()
            .chain(liquidators)
            .position(|a| a == name)
            .map(|i| i as AccountId)
    }

    /// The liquidators, in scenario order.
    pub fn liquidators(&self) -> &[Liquidator] {
        &self.liquidators
    }

    pub fn withdrawals(&self) -> &[Withdrawal] {
        &self.withdrawals
    }

    /// Wad USD.
    pub fn true_price(&self, asset: usize) -> U256 {
        self.assets[asset].true_price
    }

    pub fn on_chain(&self, asset: usize) -> &OnChainPrice {
        &self.assets[asset].chain
    }

    /// The on-chain prices as the pool reads them.
    pub fn pool_prices(&self) -> Vec<U256> {
        self.assets
            .iter()
            .map(|a| to_base(a.chain.price()))
            .collect()
    }
}

/// Wad USD to 8-decimal base units, at least 1: a 0 price would let Aave value collateral
/// or debt at nothing.
pub fn to_base(wad: U256) -> U256 {
    (wad / U256::from(WAD_PER_BASE)).max(U256::ONE)
}

fn asset_id(
    scenario: &Scenario,
    symbol: &str,
    field: &'static str,
) -> Result<usize, ScenarioError> {
    scenario
        .assets
        .iter()
        .position(|a| a.symbol == symbol)
        .ok_or(invalid(field, "unknown asset"))
}

/// Checks the Morpho parts of a scenario whose assets passed the shared checks.
fn check_morpho(scenario: &Scenario) -> Result<(), ScenarioError> {
    // Aave's rule (reserve_config, AavePool), which the Morpho path skips.
    for a in &scenario.assets {
        let d = u8::try_from(a.decimals).map_err(|_| invalid("decimals", "must be <= 255"))?;
        if U256::from(10).checked_pow(U256::from(d)).is_none() {
            return Err(invalid("decimals", "10^decimals overflows U256"));
        }
    }
    let markets = &scenario.morpho_markets;
    for (i, m) in markets.iter().enumerate() {
        if m.name.is_empty() {
            return Err(invalid("morpho_markets.name", "is required"));
        }
        if markets[..i].iter().any(|n| n.name == m.name) {
            return Err(invalid("morpho_markets.name", "duplicate"));
        }
        asset_id(scenario, &m.loan_asset, "morpho_markets.loan_asset")?;
        asset_id(
            scenario,
            &m.collateral_asset,
            "morpho_markets.collateral_asset",
        )?;
        if m.loan_asset == m.collateral_asset {
            return Err(invalid(
                "morpho_markets.collateral_asset",
                "must differ from loan_asset",
            ));
        }
        if parse_u256(&m.lltv, "morpho_markets.lltv")? >= WAD {
            return Err(invalid("morpho_markets.lltv", "must be < 1e18"));
        }
        if parse_u256(&m.fee, "morpho_markets.fee")? > MAX_FEE {
            return Err(invalid("morpho_markets.fee", "must be <= 0.25e18"));
        }
        if m.irm() == MorphoIrm::Unspecified {
            return Err(invalid(
                "morpho_markets.irm",
                "must be MORPHO_IRM_ADAPTIVE_CURVE or MORPHO_IRM_NONE",
            ));
        }
    }
    let amounts = |list: &[MarketAmount], market: &'static str, amount: &'static str| {
        for a in list {
            if !markets.iter().any(|m| m.name == a.market) {
                return Err(invalid(market, "unknown market"));
            }
            if parse_u256(&a.amount, amount)?.is_zero() {
                return Err(invalid(amount, "must be > 0"));
            }
        }
        Ok(())
    };
    let mut accounts: Vec<&str> = Vec::new();
    for p in &scenario.positions {
        if accounts.contains(&p.account.as_str()) {
            return Err(invalid("positions.account", "duplicate"));
        }
        accounts.push(&p.account);
        if !(p.supplies.is_empty() && p.borrows.is_empty()) {
            return Err(invalid(
                "positions",
                "supplies and borrows are Aave's; a Morpho position uses morpho_supplies, morpho_collateral and morpho_borrows",
            ));
        }
        amounts(
            &p.morpho_supplies,
            "positions.morpho_supplies.market",
            "positions.morpho_supplies.amount",
        )?;
        amounts(
            &p.morpho_collateral,
            "positions.morpho_collateral.market",
            "positions.morpho_collateral.amount",
        )?;
        amounts(
            &p.morpho_borrows,
            "positions.morpho_borrows.market",
            "positions.morpho_borrows.amount",
        )?;
    }
    if !scenario.withdrawals.is_empty() {
        return Err(invalid(
            "withdrawals",
            "not supported in a Morpho scenario yet",
        ));
    }
    Bridge::from_scenario(scenario)?;
    for l in &scenario.liquidators {
        if accounts.contains(&l.name.as_str()) {
            return Err(invalid("liquidators.name", "duplicate account"));
        }
        accounts.push(&l.name);
        Liquidator::new(scenario, l)?;
    }
    Ok(())
}

fn reserve_config(a: &lensym_proto::v1::Asset) -> Result<ReserveConfig, ScenarioError> {
    let r = a
        .reserve
        .as_ref()
        .ok_or(invalid("reserve", "is required"))?;
    let s = r
        .rate_strategy
        .as_ref()
        .ok_or(invalid("reserve.rate_strategy", "is required"))?;
    Ok(ReserveConfig {
        decimals: u8::try_from(a.decimals).map_err(|_| invalid("decimals", "must be <= 255"))?,
        ltv: r.ltv_bps,
        liquidation_threshold: r.liquidation_threshold_bps,
        liquidation_bonus: r.liquidation_bonus_bps,
        reserve_factor: r.reserve_factor_bps,
        liquidation_protocol_fee: r.liquidation_protocol_fee_bps,
        rate_strategy: InterestRateData {
            optimal_usage_ratio: s.optimal_usage_ratio_bps,
            base_variable_borrow_rate: s.base_variable_borrow_rate_bps,
            variable_rate_slope1: s.variable_rate_slope1_bps,
            variable_rate_slope2: s.variable_rate_slope2_bps,
        },
    })
}

impl<P: SimProtocol> Model for World<P> {
    type Event = Event;

    fn apply(&mut self, now: u64, e: &Event) {
        self.published.clear();
        self.attempts.clear();
        match e.kind.as_ref().expect("events always have a kind") {
            Kind::PriceStep(s) => {
                let i = s.asset as usize;
                let a = &mut self.assets[i];
                let mut rng = ChaCha8Rng::seed_from_u64(s.seed);
                let (t, p) = a.path.next_point(&mut rng).expect("scheduled at next_time");
                assert_eq!(t, now, "price step off its point time");
                a.true_price = p;
                // Observe first, so a heartbeat due now publishes this price.
                let deviation = a.feed.observe(now, p);
                let heartbeat = a.feed.on_heartbeat(now);
                self.published
                    .extend(deviation.into_iter().chain(heartbeat).map(|u| (i, u)));
                self.track_error(i);
            }
            Kind::Heartbeat(h) => {
                let i = h.asset as usize;
                let a = &mut self.assets[i];
                // A price step due now has not run yet: it publishes the heartbeat itself.
                if a.path.next_time() != Some(now)
                    && let Some(u) = a.feed.on_heartbeat(now)
                {
                    self.published.push((i, u));
                }
            }
            Kind::OracleArrival(o) => {
                let update = Published {
                    seq: o.seq,
                    published_at: o.published_at,
                    price: U256::try_from_be_slice(&o.price).expect("32-byte price"),
                };
                let i = o.asset as usize;
                self.track_staleness(i, now);
                if self.assets[i].chain.arrive(now, update) {
                    self.track_error(i);
                    self.scan(now);
                }
            }
            Kind::Withdraw(w) => {
                let prices = self.pool_prices();
                let i = w.index as usize;
                let w = &self.withdrawals[i];
                // Before the attempt: a failed "withdraw all" is the whole balance.
                let asked = self.withdrawal_amount(now, w);
                let outcome = self
                    .pool
                    .withdraw(now, w.account, w.reserve, w.amount, &prices);
                if outcome.is_ok() {
                    self.scan(now);
                } else {
                    let a = &self.assets[w.reserve];
                    let lost = usd(asked, a.true_price, a.unit);
                    self.tracker.unserved_usd = self.tracker.unserved_usd.saturating_add(lost);
                }
                self.withdrawals[i].outcome = Some(outcome);
            }
            Kind::LiquidationAttempt(a) => {
                if self.attempt(now, a) {
                    self.scan(now);
                }
            }
            Kind::SendCapital(_) => {}
            Kind::CapitalArrival(c) => {
                self.liquidators[c.liquidator as usize].credit_bridged();
                self.scan(now);
            }
            Kind::TakeSnapshot(_) => {
                let s = self.snapshot(now);
                self.tracker.snapshots.push(s);
            }
        }
    }

    fn react(&self, now: u64, e: &Event, ctx: &mut Ctx<'_, Event>) {
        if let Some(Kind::PriceStep(s)) = &e.kind
            && let Some(t) = self.assets[s.asset as usize].path.next_time()
        {
            let seed = ctx.rng().next_u64();
            let asset = s.asset;
            ctx.schedule(t, event(Kind::PriceStep(PriceStep { asset, seed })));
        }
        for &(i, u) in &self.published {
            let a = &self.assets[i];
            let asset = i as u32;
            if let Some(t) = a.feed.heartbeat_due() {
                ctx.schedule(t, event(Kind::Heartbeat(Heartbeat { asset })));
            }
            let mut at = a.feed.arrival_at(&u);
            if a.via_bridge {
                let bridge = self
                    .bridge
                    .as_ref()
                    .expect("validated: via_bridge has a bridge");
                match bridge.send(at, ctx.rng()) {
                    Some(t) => at = t,
                    None => continue,
                }
            }
            let arrival = OracleArrival {
                asset,
                seq: u.seq,
                published_at: u.published_at,
                price: u.price.to_be_bytes::<32>().to_vec(),
            };
            ctx.schedule(at, event(Kind::OracleArrival(arrival)));
        }
        for (at, a) in &self.attempts {
            ctx.schedule(*at, event(Kind::LiquidationAttempt(*a)));
        }
        if let Some(Kind::SendCapital(c)) = &e.kind {
            let bridge = self
                .bridge
                .as_ref()
                .expect("validated: bridged_capital has a bridge");
            if let Some(at) = bridge.send(now, ctx.rng()) {
                let liquidator = c.liquidator;
                ctx.schedule(
                    at,
                    event(Kind::CapitalArrival(CapitalArrival { liquidator })),
                );
            }
        }
    }

    fn state_hash(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        let mut put = |x: U256| h.update(x.to_be_bytes::<32>());
        self.pool
            .hash_state(self.accounts.len() as AccountId, &mut put);
        for a in &self.assets {
            let c = a.chain.current();
            for x in [
                a.true_price,
                c.price,
                U256::from(c.seq),
                U256::from(c.published_at),
                U256::from(a.chain.arrived_at()),
                U256::from(a.feed.last_published().seq),
            ] {
                put(x);
            }
        }
        for w in &self.withdrawals {
            match w.outcome {
                None => put(U256::ZERO),
                Some(Ok(x)) => {
                    put(U256::ONE);
                    put(x);
                }
                // Error discriminants are stable within one engine build.
                Some(Err(e)) => put(U256::from(2 + e as u64)),
            }
        }
        for l in &self.liquidators {
            l.wallet.iter().copied().for_each(&mut put);
            put(l.pnl_usd);
            put(U256::from(l.liquidations));
        }
        for &(l, b) in &self.pending {
            put(U256::from(l));
            put(U256::from(b));
        }
        h.finalize().into()
    }
}

/// A path's [`World`] with the scenario's protocol: Morpho when `morpho_markets` is
/// non-empty, else Aave. Runs as a [`Model`] like either.
pub enum AnyWorld {
    Aave(World<AavePool>),
    Morpho(World<Morpho>),
}

macro_rules! each {
    ($world:expr, $w:ident => $e:expr) => {
        match $world {
            AnyWorld::Aave($w) => $e,
            AnyWorld::Morpho($w) => $e,
        }
    };
}

impl AnyWorld {
    /// [`World::new`] or [`World::new_morpho`], by the scenario.
    pub fn new(scenario: &Scenario) -> Result<(Self, Vec<(u64, Event)>), ScenarioError> {
        Ok(if scenario.morpho_markets.is_empty() {
            let (w, initial) = World::new(scenario)?;
            (Self::Aave(w), initial)
        } else {
            let (w, initial) = World::new_morpho(scenario)?;
            (Self::Morpho(w), initial)
        })
    }

    /// See [`World::metrics`].
    pub fn metrics(&self) -> PathMetrics {
        each!(self, w => w.metrics())
    }
}

impl Model for AnyWorld {
    type Event = Event;

    fn apply(&mut self, now: u64, e: &Event) {
        each!(self, w => w.apply(now, e))
    }

    fn react(&self, now: u64, e: &Event, ctx: &mut Ctx<'_, Event>) {
        each!(self, w => w.react(now, e, ctx))
    }

    fn state_hash(&self) -> [u8; 32] {
        each!(self, w => w.state_hash())
    }
}

/// Runs path `path` of `scenario` to its horizon. Panics if the path schedules more than
/// [`lensym_engine::MAX_EVENTS`] events.
pub fn run(
    scenario: &Scenario,
    master_seed: u64,
    path: u32,
) -> Result<(World, EventLog<Event>), ScenarioError> {
    let (world, initial) = World::new(scenario)?;
    let never = AtomicBool::new(false);
    Ok(run_path(
        world,
        initial,
        scenario.horizon_ms,
        master_seed,
        path,
        &never,
    )
    .expect("path within MAX_EVENTS"))
}
