//! Cross-chain bridge: a message channel with a delay, a drop probability and halt
//! windows. It carries oracle updates (`Oracle.via_bridge`) and liquidator capital
//! (`Liquidator.bridged_capital`, one message at t = 0).
//!
//! Rules:
//! - halts are half-open `[start, end)`; overlapping or touching ones merge;
//! - a message sent inside a halt leaves when it ends; one due to arrive inside a halt is
//!   held until it ends: `arrival = unhalted(unhalted(t) + delay_ms)`;
//! - each message takes exactly one `next_u64` from the RNG passed in, at send time, and is
//!   lost when `draw * 1e18 < drop_probability * 2^64` (exact integers, no floats).
//!
//! Stateless: no queue and no RNG of its own; the caller schedules each arrival.

use lensym_engine::Rng;
use lensym_proto::v1::{self as proto, Scenario};
use ruint::aliases::U256;

use crate::price::{ParamError, err, parse_u256};

const WAD: u128 = 1_000_000_000_000_000_000;

#[derive(Debug, Clone)]
pub struct Bridge {
    delay_ms: u64,
    /// Wad, <= 1e18.
    drop_probability: u128,
    /// Merged, sorted, disjoint and non-touching `[start, end)`.
    halts: Vec<(u64, u64)>,
}

impl Bridge {
    /// Validates `cfg`, which comes from untrusted scenario JSON.
    pub fn new(cfg: &proto::Bridge) -> Result<Self, ParamError> {
        let p = parse_u256(&cfg.drop_probability, "bridge.drop_probability")?;
        if p > U256::from(WAD) {
            return err("bridge.drop_probability", "must be <= 1e18");
        }
        let mut windows = Vec::with_capacity(cfg.halts.len());
        for h in &cfg.halts {
            if h.start_ms >= h.end_ms {
                return err("bridge.halts", "start_ms must be < end_ms");
            }
            windows.push((h.start_ms, h.end_ms));
        }
        windows.sort_unstable();
        let mut halts: Vec<(u64, u64)> = Vec::with_capacity(windows.len());
        for (s, e) in windows {
            match halts.last_mut() {
                Some(last) if s <= last.1 => last.1 = last.1.max(e),
                _ => halts.push((s, e)),
            }
        }
        Ok(Self {
            delay_ms: cfg.delay_ms,
            drop_probability: p.to::<u128>(),
            halts,
        })
    }

    /// The scenario's bridge, validated along with everything that uses it: an oracle
    /// with `via_bridge` or a liquidator with `bridged_capital` needs a bridge, and every
    /// bridged amount must name a scenario asset and be a base-10 integer.
    pub fn from_scenario(scenario: &Scenario) -> Result<Option<Self>, ParamError> {
        let bridge = scenario.bridge.as_ref().map(Self::new).transpose()?;
        if bridge.is_none() {
            if scenario
                .assets
                .iter()
                .any(|a| a.oracle.as_ref().is_some_and(|o| o.via_bridge))
            {
                return err("oracle.via_bridge", "requires a bridge");
            }
            if scenario
                .liquidators
                .iter()
                .any(|l| !l.bridged_capital.is_empty())
            {
                return err("liquidators.bridged_capital", "requires a bridge");
            }
        }
        for amount in scenario.liquidators.iter().flat_map(|l| &l.bridged_capital) {
            if !scenario.assets.iter().any(|a| a.symbol == amount.asset) {
                return err("liquidators.bridged_capital.asset", "unknown asset");
            }
            parse_u256(&amount.amount, "liquidators.bridged_capital.amount")?;
        }
        Ok(bridge)
    }

    /// Sends a message at `t`. Returns its arrival time, or `None` if it is lost. Times
    /// saturate, so an overflowing arrival is past any horizon.
    pub fn send<R: Rng + ?Sized>(&self, t: u64, rng: &mut R) -> Option<u64> {
        let draw = rng.next_u64() as u128;
        // Both sides fit u128: draw * 1e18 < 2^124, p * 2^64 <= 1e18 * 2^64 < 2^124.
        if draw * WAD < self.drop_probability << 64 {
            return None;
        }
        Some(self.unhalted(self.unhalted(t).saturating_add(self.delay_ms)))
    }

    /// The first time >= `t` outside every halt.
    fn unhalted(&self, t: u64) -> u64 {
        // Merged halts never touch, so an end is never inside another halt.
        let i = self.halts.partition_point(|&(_, e)| e <= t);
        match self.halts.get(i) {
            Some(&(s, e)) if s <= t => e,
            _ => t,
        }
    }
}
