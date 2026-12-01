//! Chainlink-style push oracle: publishes the true price on a heartbeat or when it moves
//! past a deviation threshold; each update becomes visible on chain after a latency.
//!
//! Two halves, so a bridge can later sit between them:
//! - [`OracleFeed`] (off chain) sees true prices and decides what to publish;
//! - [`OnChainPrice`] (on chain) is the only price the protocol reads.
//!
//! The caller delivers each [`Published`] to [`OnChainPrice::arrive`] at
//! [`OracleFeed::arrival_at`]. Integer U256 only: no floats, no RNG.
//!
//! Rules:
//! - heartbeat: an update is due `heartbeat_ms` after the last publish, of the latest
//!   true price seen at or before then;
//! - deviation: a true price `p` with `|p - last| * 10000 >= bps * last`, `last` being the
//!   last *published* price, is published at once; `bps = 0` turns this off;
//! - any publish restarts the heartbeat;
//! - at t = 0, `initial_price` is published and visible, with no latency;
//! - no staleness rejection (Aave V3's `AaveOracle` has none): the on-chain side exposes
//!   publish and arrival times for metrics.

use lensym_proto::v1::Oracle;
use ruint::aliases::{U256, U512};

use crate::price::{ParamError, err, parse_u256};

/// One oracle update. `seq` grows by one per publish; the initial price is `seq` 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Published {
    pub seq: u64,
    pub published_at: u64,
    /// Wad USD.
    pub price: U256,
}

/// The off-chain side: decides when to publish.
#[derive(Debug, Clone)]
pub struct OracleFeed {
    heartbeat_ms: u64,
    deviation_bps: u32,
    latency_ms: u64,
    last: Published,
    /// Latest true price seen, and when.
    latest: U256,
    now: u64,
}

impl OracleFeed {
    /// Validates `cfg` and `initial_price` (a wad string, > 0), which come from untrusted
    /// scenario JSON. Returns the feed and the on-chain price, both holding the initial
    /// price as published and visible at t = 0.
    pub fn new(cfg: &Oracle, initial_price: &str) -> Result<(Self, OnChainPrice), ParamError> {
        let initial = parse_u256(initial_price, "initial_price")?;
        if initial.is_zero() {
            return err("initial_price", "must be > 0");
        }
        if cfg.heartbeat_ms == 0 {
            return err("oracle.heartbeat_ms", "must be > 0");
        }
        let first = Published {
            seq: 0,
            published_at: 0,
            price: initial,
        };
        let feed = Self {
            heartbeat_ms: cfg.heartbeat_ms,
            deviation_bps: cfg.deviation_threshold_bps,
            latency_ms: cfg.latency_ms,
            last: first,
            latest: initial,
            now: 0,
        };
        let chain = OnChainPrice {
            current: first,
            arrived_at: 0,
        };
        Ok((feed, chain))
    }

    /// Feeds a true price at `t`. Returns the update if it crosses the deviation
    /// threshold. At equal times, feed prices before calling [`Self::on_heartbeat`], so a
    /// heartbeat publishes the price at its own time.
    ///
    /// Panics if `t` is before an earlier call's time: that is a caller bug.
    pub fn observe(&mut self, t: u64, price: U256) -> Option<Published> {
        self.advance(t);
        self.latest = price;
        let last = self.last.price;
        let diff = price.abs_diff(last);
        // 512-bit products: neither side can overflow.
        let moved: U512 = diff.widening_mul(U256::from(10_000u64));
        let limit: U512 = last.widening_mul(U256::from(self.deviation_bps));
        (self.deviation_bps > 0 && moved >= limit).then(|| self.publish(t))
    }

    /// When the next heartbeat is due; `None` if that would pass `u64::MAX` ms.
    pub fn heartbeat_due(&self) -> Option<u64> {
        self.last.published_at.checked_add(self.heartbeat_ms)
    }

    /// Publishes the latest true price if a heartbeat is due exactly at `t`. Returns
    /// `None` otherwise, e.g. for a heartbeat scheduled before a deviation publish
    /// restarted the timer, so a caller can schedule one per publish and let stale ones
    /// no-op.
    ///
    /// Panics if `t` is before an earlier call's time.
    pub fn on_heartbeat(&mut self, t: u64) -> Option<Published> {
        self.advance(t);
        (self.heartbeat_due() == Some(t)).then(|| self.publish(t))
    }

    /// When `update` becomes visible on chain; saturates, so an overflowing time is
    /// past any horizon.
    pub fn arrival_at(&self, update: &Published) -> u64 {
        update.published_at.saturating_add(self.latency_ms)
    }

    pub fn last_published(&self) -> &Published {
        &self.last
    }

    fn advance(&mut self, t: u64) {
        assert!(t >= self.now, "oracle time {t} before {}", self.now);
        self.now = t;
    }

    fn publish(&mut self, t: u64) -> Published {
        self.last = Published {
            seq: self.last.seq + 1,
            published_at: t,
            price: self.latest,
        };
        self.last
    }
}

/// The on-chain side: the price the protocol reads.
#[derive(Debug, Clone)]
pub struct OnChainPrice {
    current: Published,
    arrived_at: u64,
}

impl OnChainPrice {
    /// Delivers `update` at time `at`. The highest `seq` that has arrived wins: an older
    /// update arriving late is ignored (returns `false`).
    pub fn arrive(&mut self, at: u64, update: Published) -> bool {
        let newer = update.seq > self.current.seq;
        if newer {
            self.current = update;
            self.arrived_at = at;
        }
        newer
    }

    /// Wad USD.
    pub fn price(&self) -> U256 {
        self.current.price
    }

    /// The visible update, with its publish time (staleness = `now - published_at`).
    pub fn current(&self) -> &Published {
        &self.current
    }

    pub fn arrived_at(&self) -> u64 {
        self.arrived_at
    }
}
