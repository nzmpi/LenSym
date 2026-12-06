//! Monte Carlo runner: N paths of a scenario on worker threads, every row written
//! through a [`ResultSink`], and a [`RunSummary`] whose hash and quantiles are computed
//! in path-index order, so nothing depends on thread scheduling.
//!
//! Workers send finished paths over a bounded channel to the calling thread, the only
//! owner of the sink; a path's log and snapshots are dropped once written, so at most
//! about two paths per worker are in memory.

pub mod sink;

use std::io;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;

use lensym_engine::{MAX_EVENTS, PathStop, result_hash, run_path};
use lensym_proto::v1::{MetricQuantiles, RunSummary, Scenario};
use lensym_sim::metrics::Summary;
use lensym_sim::{AnyWorld, ScenarioError};
use ruint::aliases::U256;

pub use sink::{DETAIL_PATHS, FileSink, PathBatch, ResultSink};

/// Per-path state is allocated up front (about 290 B per path), so `num_paths` is capped.
pub const MAX_PATHS: u32 = 1_000_000;

/// The metrics in [`RunSummary::metrics`], in order.
pub const METRICS: [&str; 8] = [
    "deficit_usd",
    "insolvent_debt_usd",
    "liquidations",
    "debt_repaid_usd",
    "collateral_seized_usd",
    "min_hf",
    "withdrawals_failed",
    "withdrawals_unserved_usd",
];

fn metric_values(s: &Summary) -> [U256; 8] {
    [
        s.deficit_usd,
        s.insolvent_debt_usd,
        U256::from(s.liquidations),
        s.debt_repaid_usd,
        s.collateral_seized_usd,
        s.min_hf,
        U256::from(s.withdrawals_failed),
        s.withdrawals_unserved_usd,
    ]
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Completed(RunSummary),
    /// Paths interrupted mid-way are dropped, not written.
    Cancelled {
        paths_completed: u32,
        rows_written: u64,
    },
}

#[derive(Debug)]
pub enum RunError {
    NoPaths,
    TooManyPaths,
    Scenario(ScenarioError),
    /// A path scheduled more than [`MAX_EVENTS`] events.
    TooManyEvents {
        path: u32,
    },
    /// The sink failed; rows written before it may exist.
    Sink(io::Error),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoPaths => write!(f, "num_paths must be at least 1"),
            Self::TooManyPaths => write!(f, "num_paths must be at most {MAX_PATHS}"),
            Self::Scenario(e) => write!(f, "invalid scenario: {e}"),
            Self::TooManyEvents { path } => {
                write!(f, "path {path} exceeded {MAX_EVENTS} events")
            }
            Self::Sink(e) => write!(f, "result sink: {e}"),
        }
    }
}

impl std::error::Error for RunError {}

/// Runs paths `0..num_paths` on `workers` threads (0 = available parallelism).
/// `cancel` is checked before each path and each event, and a panicking worker sets it,
/// so the other workers stop and the panic comes out of `run` quickly; `on_progress` gets
/// the number of paths written so far.
pub fn run(
    scenario: &Scenario,
    master_seed: u64,
    num_paths: u32,
    workers: usize,
    sink: &mut impl ResultSink,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u32),
) -> Result<Outcome, RunError> {
    if num_paths == 0 {
        return Err(RunError::NoPaths);
    }
    if num_paths > MAX_PATHS {
        return Err(RunError::TooManyPaths);
    }
    AnyWorld::new(scenario).map_err(RunError::Scenario)?;
    let workers = match workers {
        0 => thread::available_parallelism().map_or(1, NonZeroUsize::get),
        w => w,
    }
    .min(num_paths as usize);

    let mut hashes = vec![[0u8; 32]; num_paths as usize];
    let mut values = vec![[U256::ZERO; 8]; num_paths as usize];
    let mut completed = 0u32;
    let mut rows = 0u64;
    let next = AtomicU32::new(0);

    thread::scope(|s| -> Result<(), RunError> {
        // Err(path): that path exceeded MAX_EVENTS.
        let (tx, rx) = mpsc::sync_channel::<Result<PathBatch, u32>>(workers);
        for _ in 0..workers {
            let tx = tx.clone();
            let next = &next;
            s.spawn(move || {
                let _guard = CancelOnPanic(cancel);
                while !cancel.load(Ordering::Relaxed) {
                    let path = next.fetch_add(1, Ordering::Relaxed);
                    if path >= num_paths {
                        break;
                    }
                    #[cfg(test)]
                    assert_ne!(
                        path,
                        tests::PANIC_PATH.load(Ordering::Relaxed),
                        "test panic"
                    );
                    let (world, initial) = AnyWorld::new(scenario).expect("validated above");
                    let msg = match run_path(
                        world,
                        initial,
                        scenario.horizon_ms,
                        master_seed,
                        path,
                        cancel,
                    ) {
                        Ok((world, log)) => {
                            let metrics = world.metrics();
                            Ok(PathBatch { path, log, metrics })
                        }
                        Err(PathStop::Cancelled) => break,
                        Err(PathStop::TooManyEvents) => Err(path),
                    };
                    // A closed channel means the run failed: stop.
                    if tx.send(msg).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        // Returning early drops `rx`, which stops the workers.
        for msg in rx {
            let batch = msg.map_err(|path| RunError::TooManyEvents { path })?;
            rows += sink.write_batch(&batch).map_err(RunError::Sink)?;
            let i = batch.path as usize;
            hashes[i] = batch.log.hash();
            values[i] = metric_values(&batch.metrics.summary);
            completed += 1;
            on_progress(completed);
        }
        Ok(())
    })?;
    sink.finish().map_err(RunError::Sink)?;

    if completed < num_paths {
        return Ok(Outcome::Cancelled {
            paths_completed: completed,
            rows_written: rows,
        });
    }
    Ok(Outcome::Completed(RunSummary {
        paths_completed: completed,
        result_hash: result_hash(hashes),
        rows_written: rows,
        metrics: quantiles(&values),
    }))
}

/// Sets the flag if dropped while its thread panics.
struct CancelOnPanic<'a>(&'a AtomicBool);

impl Drop for CancelOnPanic<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.store(true, Ordering::Relaxed);
        }
    }
}

/// Exact nearest-rank quantiles of each metric over the paths.
fn quantiles(values: &[[U256; 8]]) -> Vec<MetricQuantiles> {
    METRICS
        .iter()
        .enumerate()
        .map(|(m, name)| {
            let mut v: Vec<U256> = values.iter().map(|p| p[m]).collect();
            v.sort_unstable();
            let q = |pct: usize| v[nearest_rank(pct, v.len()) - 1].to_string();
            MetricQuantiles {
                name: (*name).into(),
                min: q(0),
                p50: q(50),
                p90: q(90),
                p95: q(95),
                p99: q(99),
                max: q(100),
            }
        })
        .collect()
}

/// 1-based rank: ceil(pct * n / 100), at least 1.
fn nearest_rank(pct: usize, n: usize) -> usize {
    (pct * n).div_ceil(100).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A worker panics on this path (none by default).
    pub(super) static PANIC_PATH: AtomicU32 = AtomicU32::new(u32::MAX);

    struct Count(u32);

    impl ResultSink for Count {
        fn write_batch(&mut self, _: &PathBatch) -> io::Result<u64> {
            self.0 += 1;
            Ok(0)
        }
        fn finish(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn worker_panic_stops_the_run() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../scenarios/price-crash.json"
        );
        let s: Scenario = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let cancel = AtomicBool::new(false);
        let mut sink = Count(0);
        PANIC_PATH.store(3, Ordering::Relaxed);
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(&s, 42, 10_000, 2, &mut sink, &cancel, |_| {})
        }));
        PANIC_PATH.store(u32::MAX, Ordering::Relaxed);
        assert!(out.is_err());
        assert!(cancel.load(Ordering::Relaxed));
        // The other worker stops within its current path, far from all 10,000.
        assert!(sink.0 < 20, "{}", sink.0);
    }

    #[test]
    fn nearest_rank_matches_definition() {
        assert_eq!(nearest_rank(0, 10), 1);
        assert_eq!(nearest_rank(50, 10), 5);
        assert_eq!(nearest_rank(90, 10), 9);
        assert_eq!(nearest_rank(95, 10), 10);
        assert_eq!(nearest_rank(100, 10), 10);
        assert_eq!(nearest_rank(99, 1), 1);
        assert_eq!(nearest_rank(50, 3), 2);
    }

    #[test]
    fn quantiles_are_order_independent() {
        let path = |x: u64| [U256::from(x); 8];
        let a: Vec<_> = (1..=100).map(path).collect();
        let b: Vec<_> = (1..=100).rev().map(path).collect();
        let q = quantiles(&a);
        assert_eq!(q, quantiles(&b));
        let first = &q[0];
        assert_eq!(
            [
                &first.min, &first.p50, &first.p90, &first.p95, &first.p99, &first.max
            ],
            ["1", "50", "90", "95", "99", "100"]
        );
    }
}
