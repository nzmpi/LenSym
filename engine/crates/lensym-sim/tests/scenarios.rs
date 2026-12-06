//! The bundled scenarios in `scenarios/`: each is canonical ProtoJSON, validates, runs, and
//! shows the stress it is named after (one path, fixed seed; exact hashes are M4's).

use std::path::Path;
use std::sync::atomic::AtomicBool;

use lensym_engine::run_path;

use lensym_proto::v1::Scenario;
use lensym_sim::metrics::PathMetrics;
use lensym_sim::{AnyWorld, run};

const HOUR: u64 = 3_600_000;
const WETH: usize = 0;
const SHOCK: u64 = 6 * HOUR;

fn load(name: &str) -> Scenario {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../../scenarios/{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap();
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let s: Scenario = serde_json::from_value(json.clone()).unwrap();
    // Canonical: no default values, nothing the schema drops.
    assert_eq!(serde_json::to_value(&s).unwrap(), json, "{name}");
    assert_eq!(s.name, name);
    s
}

fn metrics(name: &str) -> PathMetrics {
    run(&load(name), 1, 0).unwrap().0.metrics()
}

fn first_liquidation(m: &PathMetrics) -> u64 {
    m.liquidations.first().expect("liquidations").time_ms
}

#[test]
fn exactly_the_bundled_scenarios() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scenarios");
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".json"))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "bridge-outage.json",
            "delayed-oracle.json",
            "morpho-price-crash.json",
            "price-crash.json"
        ]
    );
}

#[test]
fn morpho_price_crash_liquidates() {
    let s = load("morpho-price-crash");
    let (w, initial) = AnyWorld::new(&s).unwrap();
    assert!(matches!(w, AnyWorld::Morpho(_)));
    let never = AtomicBool::new(false);
    let (w, _) = run_path(w, initial, s.horizon_ms, 1, 0, &never).unwrap();
    assert!(w.metrics().summary.liquidations > 0);
}

/// Index of `slow-bot` in `liquidators`.
const SLOW: usize = 1;

#[test]
fn price_crash_liquidates_during_the_fall() {
    let m = metrics("price-crash");
    let first = first_liquidation(&m);
    // The 12-step fall runs from 6 h to 7 h 50 min; the oracle keeps up (12 s latency).
    assert!((SHOCK..SHOCK + 2 * HOUR).contains(&first), "{first}");
}

#[test]
fn delayed_oracle_liquidates_late_and_is_stale() {
    let m = metrics("delayed-oracle");
    assert!(first_liquidation(&m) >= SHOCK + HOUR / 2);
    assert!(m.summary.max_staleness_ms[WETH] >= HOUR / 2);
    let crash = metrics("price-crash");
    assert!(
        m.summary.max_abs_oracle_error_bps[WETH] > crash.summary.max_abs_oracle_error_bps[WETH]
    );
}

#[test]
fn bridge_outage_freezes_the_weth_oracle_during_the_halt() {
    let m = metrics("bridge-outage");
    let halted: Vec<_> = m
        .snapshots
        .iter()
        .filter(|s| (5 * HOUR..=11 * HOUR).contains(&s.time_ms))
        .map(|s| s.prices[WETH].on_chain_price)
        .collect();
    assert_eq!(halted.len(), 6 * 12 + 1);
    assert!(halted.iter().all(|&p| p == halted[0]));
    // Updates sent during the halt, the whole fall included, leave at 11 h and land at
    // 11 h 20 min (20 min bridge delay); liquidations wait for them.
    assert!(first_liquidation(&m) >= 11 * HOUR + 20 * 60_000);
    assert!(m.summary.max_staleness_ms[WETH] >= 6 * HOUR);
}

#[test]
fn oracle_delay_changes_bad_debt_and_both_liquidators_act() {
    let [crash, delayed, bridge] = ["price-crash", "delayed-oracle", "bridge-outage"].map(metrics);
    let deficit = |m: &PathMetrics| m.summary.deficit_usd;
    // A timely oracle liquidates during the fall; a late one lets positions sink further.
    assert!(deficit(&crash) < deficit(&delayed));
    assert!(deficit(&crash) < deficit(&bridge));
    assert_ne!(deficit(&delayed), deficit(&bridge));
    for m in [&crash, &delayed, &bridge] {
        assert!(m.summary.liquidators[SLOW].liquidations > 0);
    }
}
