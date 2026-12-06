use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use lensym_engine::result_hash;
use lensym_proto::v1::{RunSummary, Scenario};
use lensym_runner::{
    DETAIL_PATHS, FileSink, MAX_PATHS, Outcome, PathBatch, ResultSink, RunError, run,
};

const PATHS: u32 = 6;
const SEED: u64 = 42;

fn scenario() -> Scenario {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scenarios/price-crash.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lensym-runner-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn completed(o: Outcome) -> RunSummary {
    match o {
        Outcome::Completed(s) => s,
        o => panic!("{o:?}"),
    }
}

/// Lines of each table file, sorted: completion order may differ between runs.
fn tables(dir: &Path) -> Vec<Vec<String>> {
    ["events", "path_timeseries", "liquidations", "path_summary"]
        .iter()
        .map(|t| {
            let text = std::fs::read_to_string(dir.join(format!("{t}.jsonl"))).unwrap();
            let mut lines: Vec<_> = text.lines().map(String::from).collect();
            lines.sort();
            lines
        })
        .collect()
}

#[test]
fn result_does_not_depend_on_worker_count() {
    let s = scenario();
    let root = tmp("workers");
    let never = AtomicBool::new(false);
    let mut runs = Vec::new();
    for (id, workers) in [("one", 1), ("four", 4)] {
        let mut sink = FileSink::create(&root, id).unwrap();
        let mut progress = Vec::new();
        let summary = completed(
            run(&s, SEED, PATHS, workers, &mut sink, &never, |n| {
                progress.push(n)
            })
            .unwrap(),
        );
        assert_eq!(progress, (1..=PATHS).collect::<Vec<_>>());
        let rows: usize = tables(sink.dir()).iter().map(Vec::len).sum();
        assert_eq!(summary.rows_written, rows as u64);
        let t: Vec<Vec<String>> = tables(sink.dir())
            .into_iter()
            .map(|t| {
                t.into_iter()
                    .map(|l| l.replace(&format!("\"run_id\":\"{id}\""), ""))
                    .collect()
            })
            .collect();
        runs.push((summary, t));
    }
    assert_eq!(runs[0], runs[1]);

    let summary = &runs[0].0;
    let expected = result_hash((0..PATHS).map(|p| lensym_sim::run(&s, SEED, p).unwrap().1.hash()));
    assert_eq!(summary.paths_completed, PATHS);
    assert_eq!(summary.result_hash, expected);
    assert_eq!(summary.metrics.len(), lensym_runner::METRICS.len());
    assert_eq!(summary.metrics[0].name, "deficit_usd");
    let _ = std::fs::remove_dir_all(root);
}

/// A Morpho scenario runs, and its result hash is its paths' log hashes.
#[test]
fn morpho_scenario_runs_deterministically() {
    let s: Scenario = serde_json::from_str(include_str!(
        "../../lensym-proto/tests/fixtures/morpho_scenario.json"
    ))
    .unwrap();
    let root = tmp("morpho");
    let never = AtomicBool::new(false);
    let mut hashes = Vec::new();
    for (id, workers) in [("one", 1), ("three", 3)] {
        let mut sink = FileSink::create(&root, id).unwrap();
        let summary = completed(run(&s, SEED, 3, workers, &mut sink, &never, |_| {}).unwrap());
        hashes.push(summary.result_hash);
    }
    assert_eq!(hashes[0], hashes[1]);
    let expected = result_hash((0..3).map(|p| {
        let (w, initial) = lensym_sim::AnyWorld::new(&s).unwrap();
        let (_, log) = lensym_engine::run_path(w, initial, s.horizon_ms, SEED, p, &never).unwrap();
        log.hash()
    }));
    assert_eq!(hashes[0], expected);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn cancel_stops_and_keeps_written_paths() {
    let s = scenario();
    let root = tmp("cancel");
    let cancel = AtomicBool::new(false);
    let mut sink = FileSink::create(&root, "r").unwrap();
    let out = run(&s, SEED, 1_000, 2, &mut sink, &cancel, |_| {
        cancel.store(true, Ordering::Relaxed)
    })
    .unwrap();
    let Outcome::Cancelled {
        paths_completed,
        rows_written,
    } = out
    else {
        panic!("{out:?}")
    };
    // Already-finished paths still land: 1 written + channel (2) + one blocked send per worker (2).
    assert!((1..=5).contains(&paths_completed), "{paths_completed}");
    let t = tables(sink.dir());
    assert_eq!(t[3].len(), paths_completed as usize);
    assert_eq!(rows_written, t.iter().map(Vec::len).sum::<usize>() as u64);

    let cancelled = AtomicBool::new(true);
    let mut sink = FileSink::create(&root, "r2").unwrap();
    let out = run(&s, SEED, PATHS, 2, &mut sink, &cancelled, |_| {}).unwrap();
    assert_eq!(
        out,
        Outcome::Cancelled {
            paths_completed: 0,
            rows_written: 0
        }
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn only_the_first_paths_get_detail_rows() {
    let s = scenario();
    let root = tmp("detail");
    let mut sink = FileSink::create(&root, "d").unwrap();
    let mut rows = 0;
    for path in [DETAIL_PATHS - 1, DETAIL_PATHS] {
        // The same log under two indices: only the index decides.
        let (world, log) = lensym_sim::run(&s, SEED, 0).unwrap();
        let metrics = world.metrics();
        rows += sink.write_batch(&PathBatch { path, log, metrics }).unwrap();
    }
    sink.finish().unwrap();
    let t = tables(sink.dir());
    assert_eq!(rows, t.iter().map(Vec::len).sum::<usize>() as u64);
    assert_eq!(t[3].len(), 2);
    let tag = format!("\"path\":{}", DETAIL_PATHS - 1);
    for detail in &t[..3] {
        assert!(!detail.is_empty());
        assert!(detail.iter().all(|l| l.contains(&tag)));
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn api_and_web_use_the_same_detail_paths() {
    for file in ["api/src/results.ts", "web/src/results.ts"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join(file);
        let ts = std::fs::read_to_string(path).unwrap();
        assert!(
            ts.contains(&format!("export const DETAIL_PATHS = {DETAIL_PATHS};")),
            "{file}"
        );
    }
}

struct Failing(u32);

impl ResultSink for Failing {
    fn write_batch(&mut self, _: &PathBatch) -> io::Result<u64> {
        self.0 += 1;
        Err(io::Error::other("disk full"))
    }
    fn finish(&mut self) -> io::Result<()> {
        panic!("finish after a failed write")
    }
}

#[test]
fn sink_error_fails_the_run() {
    let never = AtomicBool::new(false);
    let mut sink = Failing(0);
    let err = run(&scenario(), SEED, 50, 2, &mut sink, &never, |_| {}).unwrap_err();
    assert!(matches!(err, RunError::Sink(_)));
    assert_eq!(sink.0, 1);
}

#[test]
fn bad_input_is_rejected() {
    let never = AtomicBool::new(false);
    let mut sink = Failing(0);
    assert!(matches!(
        run(&scenario(), SEED, 0, 1, &mut sink, &never, |_| {}),
        Err(RunError::NoPaths)
    ));
    assert!(matches!(
        run(
            &scenario(),
            SEED,
            MAX_PATHS + 1,
            1,
            &mut sink,
            &never,
            |_| {}
        ),
        Err(RunError::TooManyPaths)
    ));
    let mut bad = scenario();
    bad.assets.clear();
    assert!(matches!(
        run(&bad, SEED, 1, 1, &mut sink, &never, |_| {}),
        Err(RunError::Scenario(_))
    ));

    let root = tmp("ids");
    for id in ["", "../x", "a/b", "a b"] {
        assert!(FileSink::create(&root, id).is_err(), "{id:?}");
    }
    FileSink::create(&root, "ok-1_A").unwrap();
    assert!(
        FileSink::create(&root, "ok-1_A").is_err(),
        "existing run dir"
    );
    let _ = std::fs::remove_dir_all(root);
}
