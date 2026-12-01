use lensym_market::oracle::{OnChainPrice, OracleFeed, Published};
use lensym_proto::v1::Oracle;
use ruint::aliases::U256;

const P0: &str = "1000000000000000000000"; // 1000 USD

fn p(x: u64) -> U256 {
    U256::from(x) * U256::from(10u64).pow(U256::from(18))
}

fn cfg(heartbeat_ms: u64, bps: u32, latency_ms: u64) -> Oracle {
    Oracle {
        heartbeat_ms,
        deviation_threshold_bps: bps,
        latency_ms,
        via_bridge: false,
    }
}

fn feed(heartbeat_ms: u64, bps: u32, latency_ms: u64) -> (OracleFeed, OnChainPrice) {
    OracleFeed::new(&cfg(heartbeat_ms, bps, latency_ms), P0).unwrap()
}

#[test]
fn rejects_invalid_config() {
    for (c, price, field) in [
        (cfg(0, 50, 0), P0, "oracle.heartbeat_ms"),
        (cfg(1, 50, 0), "0", "initial_price"),
        (cfg(1, 50, 0), "1.5", "initial_price"),
        (cfg(1, 50, 0), "-1", "initial_price"),
    ] {
        assert_eq!(OracleFeed::new(&c, price).unwrap_err().field, field);
    }
}

#[test]
fn initial_price_visible_at_zero() {
    let (f, chain) = feed(1000, 50, 300);
    let first = Published {
        seq: 0,
        published_at: 0,
        price: p(1000),
    };
    assert_eq!(*chain.current(), first);
    assert_eq!(chain.arrived_at(), 0);
    assert_eq!(*f.last_published(), first);
    assert_eq!(f.heartbeat_due(), Some(1000));
}

#[test]
fn deviation_threshold_is_inclusive_and_against_last_published() {
    let (mut f, _) = feed(u64::MAX, 50, 0); // 0.5%
    assert_eq!(f.observe(1, p(1000) + p(5) - U256::ONE), None);
    assert_eq!(f.observe(2, p(1000) - p(5) + U256::ONE), None);
    let up = f.observe(3, p(1005)).unwrap();
    assert_eq!((up.seq, up.published_at, up.price), (1, 3, p(1005)));
    // Now relative to 1005: 1000 is a 0.4975% move, below 0.5%.
    assert_eq!(f.observe(4, p(1000)), None);
    let down = f.observe(5, p(999)).unwrap();
    assert_eq!((down.seq, down.price), (2, p(999)));
}

#[test]
fn zero_bps_means_heartbeat_only() {
    let (mut f, _) = feed(100, 0, 0);
    assert_eq!(f.observe(10, p(1)), None);
    assert_eq!(f.observe(20, p(1_000_000)), None);
    assert_eq!(f.on_heartbeat(100).unwrap().price, p(1_000_000));
}

#[test]
fn heartbeat_publishes_latest_and_any_publish_restarts_it() {
    let (mut f, _) = feed(100, 50, 0);
    f.observe(40, p(1001)); // below threshold
    assert_eq!(f.on_heartbeat(99), None);
    let hb = f.on_heartbeat(100).unwrap();
    assert_eq!((hb.seq, hb.published_at, hb.price), (1, 100, p(1001)));
    assert_eq!(f.heartbeat_due(), Some(200));
    // A deviation publish at 150 makes the heartbeat at 200 stale.
    assert!(f.observe(150, p(2000)).is_some());
    assert_eq!(f.heartbeat_due(), Some(250));
    assert_eq!(f.on_heartbeat(200), None);
    assert_eq!(f.on_heartbeat(250).unwrap().seq, 3);
}

#[test]
fn heartbeat_due_none_on_overflow() {
    let (f, _) = feed(u64::MAX, 50, 0);
    assert_eq!(f.heartbeat_due(), Some(u64::MAX));
    let (mut f, _) = feed(u64::MAX, 50, u64::MAX);
    let u = f.observe(5, p(2000)).unwrap();
    assert_eq!(f.heartbeat_due(), None);
    assert_eq!(f.arrival_at(&u), u64::MAX);
}

#[test]
fn extreme_prices_do_not_overflow() {
    let (mut f, _) = OracleFeed::new(&cfg(1, u32::MAX, 0), &U256::MAX.to_string()).unwrap();
    assert_eq!(f.observe(1, U256::ONE), None); // < 100% move vs u32::MAX bps
    let (mut f, _) = OracleFeed::new(&cfg(1, 10_000, 0), "1").unwrap();
    assert!(f.observe(1, U256::MAX).is_some());
}

#[test]
#[should_panic(expected = "before")]
fn time_going_back_panics() {
    let (mut f, _) = feed(100, 50, 0);
    f.observe(10, p(1000));
    f.observe(9, p(1000));
}

#[test]
fn latency_and_highest_seq_wins() {
    let (mut f, mut chain) = feed(1000, 50, 300);
    let a = f.observe(10, p(1100)).unwrap();
    let b = f.observe(20, p(1200)).unwrap();
    assert_eq!((f.arrival_at(&a), f.arrival_at(&b)), (310, 320));
    // Out-of-order delivery, as a bridge could cause: the older update is ignored.
    assert!(chain.arrive(320, b));
    assert!(!chain.arrive(330, a));
    assert_eq!(chain.price(), p(1200));
    assert_eq!(chain.current().published_at, 20);
    assert_eq!(chain.arrived_at(), 320);
}
