//! Deterministic discrete-event core of the LenSym engine.
//!
//! One path = one [`Model`] driven by an event queue ordered by
//! (time, insertion sequence number), with its own ChaCha stream derived from the
//! master seed and the path index. Every processed event goes to the path's
//! [`EventLog`]. Same model + initial events + seed + path gives a byte-identical log,
//! whatever else runs alongside it: a path shares no state with other paths.

mod log;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use rand_chacha::rand_core::SeedableRng;
use sha2::{Digest, Sha256};

pub use log::{DecodeError, EventLog, LogEntry};
pub use rand_chacha::ChaCha8Rng;
pub use rand_chacha::rand_core::Rng;

/// The simulated system of one path. Times are simulated ms from the start of the run.
pub trait Model {
    /// Event messages must have no maps and no floats, so their encoding is canonical.
    type Event: prost::Message + Default;

    /// The state transition. It has no RNG and cannot schedule, so replaying a log
    /// needs only this.
    fn apply(&mut self, now: u64, event: &Self::Event);

    /// Runs after [`Model::apply`] and schedules follow-up events. All randomness lives
    /// here and must reach the state only through event payloads, or replay diverges.
    /// Do not change the model here, including through `Cell`/`RefCell`: replay calls
    /// only `apply`.
    fn react(&self, now: u64, event: &Self::Event, ctx: &mut Ctx<'_, Self::Event>);

    fn state_hash(&self) -> [u8; 32];
}

/// What [`Model::react`] may touch: the path's RNG and the queue.
pub struct Ctx<'a, E> {
    now: u64,
    queue: &'a mut Queue<E>,
    rng: &'a mut ChaCha8Rng,
}

impl<E> Ctx<'_, E> {
    pub fn rng(&mut self) -> &mut ChaCha8Rng {
        self.rng
    }

    /// Panics if `at` is in the past: that is a model bug, not a runtime condition.
    pub fn schedule(&mut self, at: u64, event: E) {
        assert!(
            at >= self.now,
            "event scheduled at {at} before now {}",
            self.now
        );
        self.queue.push(at, event);
    }
}

/// Pending events keyed by (time, insertion sequence): the sequence number makes
/// same-time events pop in scheduling order, so the order never depends on the event.
struct Queue<E> {
    events: BTreeMap<(u64, u64), E>,
    next_seq: u64,
}

impl<E> Queue<E> {
    fn new() -> Self {
        Self {
            events: BTreeMap::new(),
            next_seq: 0,
        }
    }

    fn push(&mut self, at: u64, event: E) {
        self.events.insert((at, self.next_seq), event);
        self.next_seq += 1;
    }

    fn pop(&mut self) -> Option<(u64, E)> {
        self.events.pop_first().map(|((at, _), e)| (at, e))
    }
}

/// The RNG of path `path`: ChaCha8 keyed by the master seed (little-endian, zero
/// padded to 32 bytes), with the path index as the stream (nonce). Distinct streams
/// of one key never overlap.
pub fn path_rng(master_seed: u64, path: u32) -> ChaCha8Rng {
    let mut key = [0u8; 32];
    key[..8].copy_from_slice(&master_seed.to_le_bytes());
    let mut rng = ChaCha8Rng::from_seed(key);
    rng.set_stream(path.into());
    rng
}

/// Most events one path may schedule (initial ones included). The log and queue are in
/// memory (about 55 B per event), and model fan-out (e.g. liquidation attempts per
/// liquidator and borrower) is otherwise unbounded.
pub const MAX_EVENTS: u64 = 2_000_000;

/// Why [`run_path`] stopped before the horizon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathStop {
    /// `cancel` was set (checked before each event).
    Cancelled,
    /// More than [`MAX_EVENTS`] were scheduled. Deterministic, like the path itself.
    TooManyEvents,
}

/// Runs one path until the queue is empty or the next event is after `horizon_ms`.
/// Returns the final model and the path's event log.
pub fn run_path<M: Model>(
    mut model: M,
    initial: impl IntoIterator<Item = (u64, M::Event)>,
    horizon_ms: u64,
    master_seed: u64,
    path: u32,
    cancel: &AtomicBool,
) -> Result<(M, EventLog<M::Event>), PathStop> {
    let mut rng = path_rng(master_seed, path);
    let mut queue = Queue::new();
    for (at, event) in initial {
        queue.push(at, event);
    }
    let mut log = EventLog::default();
    while let Some((now, event)) = queue.pop() {
        if cancel.load(Ordering::Relaxed) {
            return Err(PathStop::Cancelled);
        }
        if queue.next_seq > MAX_EVENTS {
            return Err(PathStop::TooManyEvents);
        }
        if now > horizon_ms {
            break;
        }
        model.apply(now, &event);
        let mut ctx = Ctx {
            now,
            queue: &mut queue,
            rng: &mut rng,
        };
        model.react(now, &event, &mut ctx);
        log.append(now, event);
    }
    Ok((model, log))
}

/// Rebuilds a path's final state from its log, without RNG or queue.
pub fn replay<M: Model>(mut model: M, log: &EventLog<M::Event>) -> M {
    for e in log.entries() {
        model.apply(e.time_ms, &e.event);
    }
    model
}

/// `RunSummary.result_hash`: lowercase hex SHA-256 of the concatenated 32-byte
/// per-path log hashes, in path-index order.
pub fn result_hash(path_log_hashes: impl IntoIterator<Item = [u8; 32]>) -> String {
    let mut h = Sha256::new();
    for path_hash in path_log_hashes {
        h.update(path_hash);
    }
    hex(&h.finalize())
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_orders_by_time_then_insertion() {
        let mut q = Queue::new();
        for (at, e) in [(5, 'a'), (1, 'b'), (5, 'c'), (1, 'd'), (0, 'e')] {
            q.push(at, e);
        }
        let order: Vec<_> = std::iter::from_fn(|| q.pop()).collect();
        assert_eq!(order, [(0, 'e'), (1, 'b'), (1, 'd'), (5, 'a'), (5, 'c')]);
    }

    #[test]
    fn paths_get_distinct_streams() {
        let draws = |seed, path| -> Vec<u64> {
            let mut r = path_rng(seed, path);
            (0..4).map(|_| r.next_u64()).collect()
        };
        assert_eq!(draws(7, 3), draws(7, 3));
        assert_ne!(draws(7, 3), draws(7, 4));
        assert_ne!(draws(7, 3), draws(8, 3));
    }
}
