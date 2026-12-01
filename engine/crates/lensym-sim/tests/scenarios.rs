//! The bundled scenarios in `scenarios/`: each is canonical ProtoJSON, validates, runs, and
//! shows the stress it is named after (one path, fixed seed; exact hashes are M4's).

use std::path::Path;

use lensym_aave::U256;
use lensym_proto::v1::Scenario;
use lensym_sim::metrics::PathMetrics;
use lensym_sim::run;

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
fn exactly_the_three_bundled_scenarios() {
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
            "price-crash.json"
        ]
    );
}

#[test]
fn price_crash_liquidates_right_after_the_shock() {
    let m = metrics("price-crash");
    let first = first_liquidation(&m);
    // 12 s oracle latency + 12 s reaction (fast bot), with slack for the tick.
    assert!((SHOCK..SHOCK + 60_000).contains(&first), "{first}");
    assert!(m.summary.deficit_usd > U256::ZERO);
}

#[test]
fn delayed_oracle_liquidates_late_and_is_stale() {
    let m = metrics("delayed-oracle");
    assert!(first_liquidation(&m) >= SHOCK + HOUR / 2);
    assert!(m.summary.max_staleness_ms[WETH] >= HOUR / 2);
    // While the crash is in flight, the chain still shows the pre-crash price.
    let snap = m
        .snapshots
        .iter()
        .find(|s| s.time_ms == SHOCK + 15 * 60_000)
        .unwrap();
    assert!(
        snap.prices[WETH].error_bps > 5_000,
        "{}",
        snap.prices[WETH].error_bps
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
    // Held updates land at 11 h; liquidations wait for them.
    assert!(first_liquidation(&m) >= 11 * HOUR);
    assert!(m.summary.max_staleness_ms[WETH] >= 6 * HOUR);
}
