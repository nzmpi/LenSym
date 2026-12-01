use lensym_engine::{Rng, path_rng};
use lensym_market::bridge::Bridge;
use lensym_proto::v1::{self as proto, Scenario, TimeWindow};

const WAD: &str = "1000000000000000000";

fn cfg(delay_ms: u64, p: &str, halts: &[(u64, u64)]) -> proto::Bridge {
    proto::Bridge {
        delay_ms,
        drop_probability: p.into(),
        halts: halts
            .iter()
            .map(|&(start_ms, end_ms)| TimeWindow { start_ms, end_ms })
            .collect(),
    }
}

fn arrival(b: &Bridge, t: u64) -> Option<u64> {
    b.send(t, &mut path_rng(1, 0))
}

#[test]
fn rejects_invalid_config() {
    for (c, field) in [
        (cfg(0, "", &[]), "bridge.drop_probability"),
        (cfg(0, "0.5", &[]), "bridge.drop_probability"),
        (
            cfg(0, "1000000000000000001", &[]),
            "bridge.drop_probability",
        ),
        (cfg(0, "0", &[(5, 5)]), "bridge.halts"),
        (cfg(0, "0", &[(6, 5)]), "bridge.halts"),
    ] {
        assert_eq!(Bridge::new(&c).unwrap_err().field, field);
    }
}

#[test]
fn delay_without_halts() {
    let b = Bridge::new(&cfg(100, "0", &[])).unwrap();
    assert_eq!(arrival(&b, 0), Some(100));
    assert_eq!(arrival(&b, u64::MAX - 1), Some(u64::MAX));
}

#[test]
fn halts_hold_sent_and_in_flight_messages() {
    let b = Bridge::new(&cfg(100, "0", &[(1000, 2000)])).unwrap();
    assert_eq!(arrival(&b, 800), Some(900)); // arrives before the halt
    assert_eq!(arrival(&b, 950), Some(2000)); // in flight, held to the halt's end
    assert_eq!(arrival(&b, 1000), Some(2100)); // sent at start: leaves at end
    assert_eq!(arrival(&b, 1999), Some(2100));
    assert_eq!(arrival(&b, 2000), Some(2100)); // end is exclusive
    assert_eq!(arrival(&b, 900), Some(2000)); // due exactly at start: held
    assert_eq!(arrival(&b, 899), Some(999));
}

#[test]
fn overlapping_and_touching_halts_merge() {
    // Unsorted, overlapping [10,30)+[20,40), touching [40,50), separate [60,70).
    let b = Bridge::new(&cfg(5, "0", &[(40, 50), (20, 40), (10, 30), (60, 70)])).unwrap();
    assert_eq!(arrival(&b, 15), Some(55));
    assert_eq!(arrival(&b, 45), Some(55));
    assert_eq!(arrival(&b, 56), Some(70)); // leaves at 56, due 61, held to 70
    assert_eq!(arrival(&b, 0), Some(5));
}

#[test]
fn drop_extremes_and_one_draw_per_message() {
    let never = Bridge::new(&cfg(0, "0", &[])).unwrap();
    let always = Bridge::new(&cfg(0, WAD, &[])).unwrap();
    let mut a = path_rng(7, 3);
    let mut b = path_rng(7, 3);
    for t in 0..1000 {
        assert_eq!(never.send(t, &mut a), Some(t));
        assert_eq!(always.send(t, &mut b), None);
    }
    // Both consumed exactly one draw per message.
    let mut fresh = path_rng(7, 3);
    for _ in 0..1000 {
        fresh.next_u64();
    }
    let next = fresh.next_u64();
    assert_eq!(a.next_u64(), next);
    assert_eq!(b.next_u64(), next);
}

#[test]
fn drop_rate_matches_probability() {
    let b = Bridge::new(&cfg(0, "250000000000000000", &[])).unwrap(); // 25%
    let mut rng = path_rng(42, 0);
    let n = 100_000;
    let lost = (0..n).filter(|&t| b.send(t, &mut rng).is_none()).count();
    // ~0.55% std error at n = 1e5; 3% is a loose, deterministic bound.
    assert!((lost as f64 / n as f64 - 0.25).abs() < 0.03, "lost {lost}");
    // Same seed, same outcomes.
    let mut r1 = path_rng(42, 0);
    let mut r2 = path_rng(42, 0);
    for t in 0..100 {
        assert_eq!(b.send(t, &mut r1), b.send(t, &mut r2));
    }
}

fn scenario(bridge: bool, via_bridge: bool, bridged: Vec<proto::TokenAmount>) -> Scenario {
    Scenario {
        assets: vec![proto::Asset {
            symbol: "USDC".into(),
            oracle: Some(proto::Oracle {
                via_bridge,
                ..Default::default()
            }),
            ..Default::default()
        }],
        liquidators: vec![proto::Liquidator {
            bridged_capital: bridged,
            ..Default::default()
        }],
        bridge: bridge.then(|| cfg(0, "0", &[])),
        ..Default::default()
    }
}

fn amount(asset: &str, amount: &str) -> proto::TokenAmount {
    proto::TokenAmount {
        asset: asset.into(),
        amount: amount.into(),
    }
}

#[test]
fn from_scenario_validates_bridge_users() {
    assert!(
        Bridge::from_scenario(&scenario(false, false, vec![]))
            .unwrap()
            .is_none()
    );
    assert!(
        Bridge::from_scenario(&scenario(true, true, vec![amount("USDC", "5")]))
            .unwrap()
            .is_some()
    );
    for (s, field) in [
        (scenario(false, true, vec![]), "oracle.via_bridge"),
        (
            scenario(false, false, vec![amount("USDC", "5")]),
            "liquidators.bridged_capital",
        ),
        (
            scenario(true, false, vec![amount("WETH", "5")]),
            "liquidators.bridged_capital.asset",
        ),
        (
            scenario(true, false, vec![amount("USDC", "-5")]),
            "liquidators.bridged_capital.amount",
        ),
    ] {
        assert_eq!(Bridge::from_scenario(&s).unwrap_err().field, field);
    }
    let mut bad = scenario(true, false, vec![]);
    bad.bridge = Some(cfg(0, "2000000000000000000", &[]));
    assert_eq!(
        Bridge::from_scenario(&bad).unwrap_err().field,
        "bridge.drop_probability"
    );
}
