//! One simulated path of a [`Scenario`]: the [`World`] model that ties the Aave pool to the
//! market (true prices, oracle, bridge) and to scripted withdrawals.
//!
//! - Prices: each asset's [`PricePath`] steps on its own events. The pool reads only the
//!   on-chain oracle price, converted from wad to Aave's 8-decimal base currency.
//! - Oracle: each publish is delivered on chain after its latency, over the bridge when
//!   `via_bridge` (so it may be delayed, held by a halt, or lost). One heartbeat event is
//!   scheduled per publish; a stale one does nothing.
//! - Positions are opened at t = 0, before any event, at the initial prices; after that
//!   their accounts are passive.
//! - Withdrawals are all or nothing, as in Aave; each one's outcome is kept in the state.
//! - Liquidators: see [`liquidators`].
//! - Metrics: see [`metrics`].
//!
//! [`Model::apply`] has no RNG, so a price step carries a seed drawn in [`Model::react`]
//! and builds its own RNG from it: every random outcome is in the event log.

use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;

use lensym_aave::rates::InterestRateData;
use lensym_aave::{AavePool, AccountId, Error as PoolError, Protocol, ReserveConfig, U256};
use lensym_engine::{Ctx, EventLog, Model, Rng, run_path};
use lensym_market::bridge::Bridge;
use lensym_market::liquidity::Depth;
use lensym_market::oracle::{OnChainPrice, OracleFeed, Published};
use lensym_market::price::{ParamError, PricePath, parse_u256};
use lensym_proto::v1::Scenario;
use rand_chacha::ChaCha8Rng;
use rand_chacha::rand_core::SeedableRng;
use sha2::{Digest, Sha256};

pub mod liquidators;
pub mod metrics;

use liquidators::Liquidator;
use metrics::{MAX_SNAPSHOTS, Tracker, usd};

/// Wad USD to Aave's 8-decimal base currency.
const WAD_PER_BASE: u64 = 10_000_000_000;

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

/// An event of a path. Its prost encoding is the event-log format.
#[derive(Clone, PartialEq, prost::Message)]
pub struct Event {
    #[prost(oneof = "Kind", tags = "1, 2, 3, 4, 5, 6, 7, 8")]
    pub kind: Option<Kind>,
}

#[derive(Clone, PartialEq, prost::Oneof)]
pub enum Kind {
    /// The asset's next true-price point; `seed` feeds its RNG.
    #[prost(message, tag = "1")]
    PriceStep(PriceStep),
    #[prost(message, tag = "2")]
    Heartbeat(Heartbeat),
    #[prost(message, tag = "3")]
    OracleArrival(OracleArrival),
    #[prost(message, tag = "4")]
    Withdraw(Withdraw),
    #[prost(message, tag = "5")]
    LiquidationAttempt(LiquidationAttempt),
    /// A liquidator's `bridged_capital` leaving over the bridge (t = 0).
    #[prost(message, tag = "6")]
    SendCapital(SendCapital),
    #[prost(message, tag = "7")]
    CapitalArrival(CapitalArrival),
    #[prost(message, tag = "8")]
    TakeSnapshot(TakeSnapshot),
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct PriceStep {
    #[prost(uint32, tag = "1")]
    pub asset: u32,
    #[prost(uint64, tag = "2")]
    pub seed: u64,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Heartbeat {
    #[prost(uint32, tag = "1")]
    pub asset: u32,
}

/// An oracle update becoming visible on chain.
#[derive(Clone, PartialEq, prost::Message)]
pub struct OracleArrival {
    #[prost(uint32, tag = "1")]
    pub asset: u32,
    #[prost(uint64, tag = "2")]
    pub seq: u64,
    #[prost(uint64, tag = "3")]
    pub published_at: u64,
    /// Wad USD, 32 bytes big-endian.
    #[prost(bytes = "vec", tag = "4")]
    pub price: Vec<u8>,
}

/// `Scenario.withdrawals[index]`.
#[derive(Clone, PartialEq, prost::Message)]
pub struct Withdraw {
    #[prost(uint32, tag = "1")]
    pub index: u32,
}

/// `liquidator` (index in `Scenario.liquidators`) tries to liquidate `borrower`.
#[derive(Clone, PartialEq, prost::Message)]
pub struct LiquidationAttempt {
    #[prost(uint32, tag = "1")]
    pub liquidator: u32,
    #[prost(uint32, tag = "2")]
    pub borrower: u32,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct SendCapital {
    #[prost(uint32, tag = "1")]
    pub liquidator: u32,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct CapitalArrival {
    #[prost(uint32, tag = "1")]
    pub liquidator: u32,
}

/// A metrics snapshot; read only.
#[derive(Clone, PartialEq, prost::Message)]
pub struct TakeSnapshot {}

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

/// The state of one path.
pub struct World {
    pool: AavePool,
    assets: Vec<Asset>,
    bridge: Option<Bridge>,
    /// Position accounts, in scenario order; the index is the [`AccountId`].
    accounts: Vec<String>,
    withdrawals: Vec<Withdrawal>,
    /// In scenario order; liquidator `i` is [`AccountId`] `accounts.len() + i`.
    liquidators: Vec<Liquidator>,
    /// Scheduled `(liquidator, borrower)` attempts: at most one per pair.
    pending: BTreeSet<(u32, u32)>,
    /// Oracle updates published by the event being processed, for `react` to deliver.
    published: Vec<(usize, Published)>,
    /// Liquidation attempts the event being processed opened, for `react` to schedule.
    attempts: Vec<(u64, LiquidationAttempt)>,
    horizon_ms: u64,
    tracker: Tracker,
}

impl World {
    /// Validates `scenario` (untrusted JSON), opens its positions at t = 0, and returns the
    /// world with the path's initial events.
    pub fn new(scenario: &Scenario) -> Result<(Self, Vec<(u64, Event)>), ScenarioError> {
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
            configs.push(reserve_config(a)?);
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
            });
        }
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
        let n_assets = assets.len();
        let pool = AavePool::new(configs).map_err(|e| invalid("assets.reserve", e))?;
        let bridge = Bridge::from_scenario(scenario)?;

        let mut accounts: Vec<String> = Vec::new();
        for p in &scenario.positions {
            if accounts.contains(&p.account) {
                return Err(invalid("positions.account", "duplicate"));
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

    /// All supplies, then all borrows, in scenario order, at t = 0. Any failure rejects
    /// the scenario.
    fn open_positions(&mut self, scenario: &Scenario) -> Result<(), ScenarioError> {
        let prices = self.pool_prices();
        for (account, p) in scenario.positions.iter().enumerate() {
            for s in &p.supplies {
                let reserve = asset_id(scenario, &s.asset, "positions.supplies.asset")?;
                let amount = parse_u256(&s.amount, "positions.supplies.amount")?;
                self.pool
                    .supply(0, account as AccountId, reserve, amount)
                    .map_err(|e| invalid("positions.supplies", e))?;
            }
        }
        for (account, p) in scenario.positions.iter().enumerate() {
            for b in &p.borrows {
                let reserve = asset_id(scenario, &b.asset, "positions.borrows.asset")?;
                let amount = parse_u256(&b.amount, "positions.borrows.amount")?;
                self.pool
                    .borrow(0, account as AccountId, reserve, amount, &prices)
                    .map_err(|e| invalid("positions.borrows", e))?;
            }
        }
        Ok(())
    }

    /// Token units `w` asks for at `now_ms`: its amount, or the balance for `U256::MAX`.
    fn withdrawal_amount(&self, now_ms: u64, w: &Withdrawal) -> U256 {
        if w.amount != U256::MAX {
            return w.amount;
        }
        let r = &self.pool.reserves()[w.reserve];
        let scaled = self
            .pool
            .user(w.account)
            .map_or(U256::ZERO, |u| u[w.reserve].scaled_a_token);
        let income = r.data.normalized_income(now_ms / 1000).unwrap_or(U256::MAX);
        lensym_aave::token_math::a_token_balance(scaled, income).unwrap_or(U256::MAX)
    }

    pub fn pool(&self) -> &AavePool {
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

impl Model for World {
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
                let unit = self.pool.reserves()[w.reserve].unit;
                if outcome.is_ok() {
                    self.scan(now);
                } else {
                    let lost = usd(asked, self.assets[w.reserve].true_price, unit);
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
            ctx.schedule(*at, event(Kind::LiquidationAttempt(a.clone())));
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
        for r in self.pool.reserves() {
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
        for account in 0..self.accounts.len() {
            for u in self.pool.user(account as AccountId).unwrap_or_default() {
                put(u.scaled_a_token);
                put(u.scaled_debt);
                put(U256::from(u.collateral as u8));
            }
        }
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

/// Runs path `path` of `scenario` to its horizon.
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
    .unwrap())
}
