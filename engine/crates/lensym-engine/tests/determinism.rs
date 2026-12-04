//! Determinism and replay tests on a toy model.
//!
//! Toy only: there is no protocol model yet (M2). `Walk` is the smallest model that
//! makes these tests meaningful: random delays (many same-time events, so the
//! sequence tiebreak matters), random payloads, and an order-sensitive state.

use lensym_engine::{Ctx, EventLog, Model, PathStop, Rng, hex, replay, result_hash, run_path};
use std::sync::atomic::AtomicBool;

use sha2::{Digest, Sha256};

#[derive(Clone, PartialEq, prost::Message)]
struct Step {
    #[prost(uint32, tag = "1")]
    lane: u32,
    #[prost(sint64, tag = "2")]
    delta: i64,
}

#[derive(Default)]
struct Walk {
    acc: u64,
    steps: u64,
}

impl Model for Walk {
    type Event = Step;

    fn apply(&mut self, _now: u64, e: &Step) {
        // Not commutative, so any reordering of events changes the state.
        self.acc = self
            .acc
            .wrapping_mul(31)
            .wrapping_add(e.delta as u64 ^ e.lane as u64);
        self.steps += 1;
    }

    fn react(&self, now: u64, e: &Step, ctx: &mut Ctx<'_, Step>) {
        let delay = ctx.rng().next_u64() % 4;
        let delta = (ctx.rng().next_u64() % 2001) as i64 - 1000;
        ctx.schedule(
            now + delay,
            Step {
                lane: e.lane,
                delta,
            },
        );
    }

    fn state_hash(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(self.acc.to_le_bytes());
        h.update(self.steps.to_le_bytes());
        h.finalize().into()
    }
}

const SEED: u64 = 0x5eed;
const HORIZON_MS: u64 = 1_000;
const PATHS: u32 = 8;

fn run(seed: u64, path: u32) -> (Walk, EventLog<Step>) {
    let initial = (0..4).map(|lane| (0, Step { lane, delta: 0 }));
    run_path(
        Walk::default(),
        initial,
        HORIZON_MS,
        seed,
        path,
        &AtomicBool::new(false),
    )
    .unwrap()
}

#[test]
fn cancelled_path_stops() {
    let initial = [(0, Step { lane: 0, delta: 0 })];
    let cancel = AtomicBool::new(true);
    let out = run_path(Walk::default(), initial, HORIZON_MS, SEED, 0, &cancel);
    assert_eq!(out.err(), Some(PathStop::Cancelled));
}

#[test]
fn endless_path_stops_at_the_event_budget() {
    // Walk always schedules a successor, so without a horizon only the budget ends it.
    let never = AtomicBool::new(false);
    let initial = [(0, Step { lane: 0, delta: 0 })];
    let out = run_path(Walk::default(), initial, u64::MAX, SEED, 0, &never);
    assert_eq!(out.err(), Some(PathStop::TooManyEvents));
}

#[test]
fn rerun_gives_identical_log() {
    let (a_model, a) = run(SEED, 3);
    let (b_model, b) = run(SEED, 3);
    assert!(a.entries().len() > 1_000);
    assert_eq!(a.encode(), b.encode());
    assert_eq!(a.hash(), b.hash());
    assert_eq!(a_model.state_hash(), b_model.state_hash());
}

#[test]
fn seed_and_path_change_the_log() {
    let base = run(SEED, 3).1.hash();
    assert_ne!(base, run(SEED, 4).1.hash());
    assert_ne!(base, run(SEED + 1, 3).1.hash());
}

#[test]
fn log_hash_is_sha256_of_its_bytes() {
    let log = run(SEED, 0).1;
    assert_eq!(log.hash(), <[u8; 32]>::from(Sha256::digest(log.encode())));
}

#[test]
fn replay_from_serialised_log_gives_same_state() {
    let (model, log) = run(SEED, 2);
    let decoded = EventLog::<Step>::decode(&log.encode()).unwrap();
    assert_eq!(decoded.hash(), log.hash());
    assert_eq!(decoded.entries(), log.entries());
    assert_eq!(
        replay(Walk::default(), &decoded).state_hash(),
        model.state_hash()
    );
}

#[test]
fn truncated_log_is_rejected() {
    use lensym_engine::DecodeError;
    let bytes = run(SEED, 0).1.encode();
    // Cut inside the last payload, inside the first time, inside the first length.
    for cut in [bytes.len() - 1, 5, 10] {
        assert!(matches!(
            EventLog::<Step>::decode(&bytes[..cut]),
            Err(DecodeError::Truncated)
        ));
    }
    // A payload prost cannot parse: length 1, byte 0xff (unterminated varint).
    let mut bad = 0u64.to_le_bytes().to_vec();
    bad.extend(1u32.to_le_bytes());
    bad.push(0xff);
    assert!(matches!(
        EventLog::<Step>::decode(&bad),
        Err(DecodeError::Event(_))
    ));
}

/// Path log hashes for all paths, computed on `threads` OS threads, each taking every
/// `threads`-th path. Results are stored by path index, never by completion order.
fn hashes_on_threads(threads: u32) -> Vec<[u8; 32]> {
    let mut out = vec![[0u8; 32]; PATHS as usize];
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                s.spawn(move || {
                    (t..PATHS)
                        .step_by(threads as usize)
                        .map(|p| (p, run(SEED, p).1.hash()))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for h in handles {
            for (p, hash) in h.join().unwrap() {
                out[p as usize] = hash;
            }
        }
    });
    out
}

#[test]
fn path_is_independent_of_batch_and_threads() {
    let alone = run(SEED, 5).1.hash();
    let batch: Vec<_> = (0..PATHS).map(|p| run(SEED, p).1.hash()).collect();
    assert_eq!(batch[5], alone);
    for threads in [1, 2, 3, 8] {
        let hashes = hashes_on_threads(threads);
        assert_eq!(hashes, batch, "{threads} threads");
        assert_eq!(result_hash(hashes), result_hash(batch.clone()));
    }
}

/// Pins the bytes across platforms, compilers and dependency bumps. If this fails,
/// results changed: that needs a deliberate engine-version change, not a new constant.
#[test]
fn golden_hashes() {
    let (model, log) = run(SEED, 1);
    assert_eq!(
        hex(&log.hash()),
        "de66998a064dbb9247d01752184df88faf8b9a409742bb1c6eb5db3c044540dd"
    );
    assert_eq!(
        hex(&model.state_hash()),
        "eafd473409c6da86d70a275248d5a585321052446c8ce3c68bb1010d3b39bfd9"
    );
    let batch = (0..PATHS).map(|p| run(SEED, p).1.hash());
    assert_eq!(
        result_hash(batch),
        "e3778123b6118ef07a82708ef1d227f4de676a0c320a823005ed01f138baca9b"
    );
}
