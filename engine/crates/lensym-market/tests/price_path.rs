use lensym_engine::path_rng;
use lensym_market::price::{MAX_JUMP_INTENSITY_PER_YEAR, MAX_JUMPS_PER_STEP, PricePath};
use lensym_proto::v1::{Gbm, Jumps, PriceProcess, PriceShock, Scenario};
use ruint::aliases::U256;

const WAD: u128 = 1_000_000_000_000_000_000;
const DAY_MS: u64 = 86_400_000;
const P0: &str = "2000000000000000000000"; // 2000 USD

fn wad(x: f64) -> String {
    format!("{}", (x * 1e18).round() as i128)
}

fn process(tick_ms: u64, drift: f64, vol: f64) -> PriceProcess {
    PriceProcess {
        tick_interval_ms: tick_ms,
        gbm: Some(Gbm {
            drift: wad(drift),
            volatility: wad(vol),
        }),
        jumps: None,
        shocks: vec![],
    }
}

fn jumps(intensity: f64, mean: f64, stddev: f64) -> Option<Jumps> {
    Some(Jumps {
        intensity: wad(intensity),
        mean: wad(mean),
        stddev: wad(stddev),
    })
}

fn shock(at_ms: u64, multiplier: f64) -> PriceShock {
    PriceShock {
        at_ms,
        multiplier: wad(multiplier),
    }
}

fn points(p: &PriceProcess, initial: &str, seed: u64, path: u32, n: usize) -> Vec<(u64, U256)> {
    let mut pp = PricePath::new(p, initial).unwrap();
    let mut rng = path_rng(seed, path);
    (0..n).map(|_| pp.next_point(&mut rng).unwrap()).collect()
}

fn f(p: U256) -> f64 {
    f64::from(p)
}

fn p0() -> U256 {
    U256::from(2000 * WAD)
}

#[test]
fn same_seed_same_path_and_paths_are_independent() {
    let mut p = process(12_000, -0.05, 0.8);
    p.jumps = jumps(200.0, -0.1, 0.05);
    let a = points(&p, P0, 7, 3, 2000);
    assert_eq!(a, points(&p, P0, 7, 3, 2000));
    assert_ne!(a, points(&p, P0, 7, 4, 2000));
    assert_ne!(a, points(&p, P0, 8, 3, 2000));

    // Stepping another path in lockstep does not change path 3.
    let (mut x, mut y) = (
        PricePath::new(&p, P0).unwrap(),
        PricePath::new(&p, P0).unwrap(),
    );
    let (mut rx, mut ry) = (path_rng(7, 3), path_rng(7, 0));
    let interleaved: Vec<_> = (0..2000)
        .map(|_| {
            y.next_point(&mut ry).unwrap();
            x.next_point(&mut rx).unwrap()
        })
        .collect();
    assert_eq!(a, interleaved);
}

/// Pins the generator's output, so any change to the maths or the RNG use shows up.
#[test]
fn golden_points() {
    let mut p = process(12_000, -0.05, 0.8);
    p.jumps = jumps(2.0, -0.1, 0.05);
    let got: Vec<_> = points(&p, P0, 0x5eed, 0, 4)
        .into_iter()
        .map(|(t, p)| (t, p.to_string()))
        .collect();
    let want = [
        (0, P0),
        (12_000, "1999549427141674795008"),
        (24_000, "2000096561390446182400"),
        (36_000, "2000755527962611679232"),
    ];
    assert_eq!(got, want.map(|(t, p)| (t, p.to_string())));
}

#[test]
fn ticks_start_at_initial_price() {
    let pts = points(&process(5_000, 0.1, 0.5), P0, 1, 0, 4);
    assert_eq!(pts[0], (0, p0()));
    let times: Vec<_> = pts.iter().map(|p| p.0).collect();
    assert_eq!(times, [0, 5_000, 10_000, 15_000]);
}

#[test]
fn flat_process_is_exact_until_shocked() {
    let mut p = process(1_000, 0.0, 0.0);
    // Unsorted, one between ticks, two at the same tick time.
    p.shocks = vec![shock(3_000, 0.5), shock(1_500, 0.6), shock(3_000, 4.0)];
    let pts = points(&p, P0, 1, 0, 6);
    let times: Vec<_> = pts.iter().map(|p| p.0).collect();
    assert_eq!(times, [0, 1_000, 1_500, 2_000, 3_000, 4_000]);
    assert_eq!(pts[1].1, p0());
    let close = |got: U256, want: f64| (f(got) / want - 1.0).abs() < 1e-12;
    assert!(close(pts[2].1, 1200e18), "{}", pts[2].1);
    assert_eq!(pts[3].1, pts[2].1);
    assert!(close(pts[4].1, 2400e18), "{}", pts[4].1);
    assert_eq!(pts[5].1, pts[4].1);

    // next_time announces each point's time before it is drawn.
    let mut pp = PricePath::new(&p, P0).unwrap();
    let mut rng = path_rng(1, 0);
    for want in times {
        assert_eq!(pp.next_time(), Some(want));
        assert_eq!(pp.next_point(&mut rng).unwrap().0, want);
    }
}

#[test]
fn shock_at_zero_applies_to_first_point() {
    let mut p = process(1_000, 0.0, 0.0);
    p.shocks = vec![shock(0, 0.6)];
    let pts = points(&p, P0, 1, 0, 2);
    assert_eq!(pts[0].0, 0);
    assert!((f(pts[0].1) / 1200e18 - 1.0).abs() < 1e-12);
}

#[test]
fn gbm_matches_log_normal_moments() {
    let (mu, sigma, n) = (0.3, 0.8, 4000);
    let p = process(DAY_MS, mu, sigma);
    let mut rets = Vec::with_capacity(n);
    let mut growth = 0.0;
    for path in 0..n as u32 {
        let last = points(&p, P0, 42, path, 366)[365].1;
        rets.push((f(last) / 2000e18).ln());
        growth += f(last) / 2000e18;
    }
    let mean = rets.iter().sum::<f64>() / n as f64;
    let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1) as f64;
    // T = 1 year. Tolerances are ~4 standard errors.
    assert!(
        (mean - (mu - sigma * sigma / 2.0)).abs() < 0.05,
        "mean {mean}"
    );
    assert!((var - sigma * sigma).abs() < 0.07, "var {var}");
    assert!(
        (growth / n as f64 / f64::exp(mu) - 1.0).abs() < 0.08,
        "growth {growth}"
    );
}

#[test]
fn jumps_off_vs_on() {
    let flat = process(DAY_MS, 0.0, 0.0);
    let mut jumpy = flat.clone();
    // Fixed-size jumps of -0.1 in log price, so each path's count is exact.
    jumpy.jumps = jumps(50.0, -0.1, 0.0);
    let n = 2000;
    let mut total = 0.0;
    for path in 0..n {
        assert!(points(&flat, P0, 9, path, 366).iter().all(|p| p.1 == p0()));
        let last = points(&jumpy, P0, 9, path, 366)[365].1;
        let k = (f(last) / 2000e18).ln() / -0.1;
        assert!((k - k.round()).abs() < 1e-6, "not a whole jump count: {k}");
        total += k;
    }
    // Poisson(50): mean 50, stddev of the sample mean 50^0.5 / 2000^0.5 = 0.16.
    let mean = total / n as f64;
    assert!((mean - 50.0).abs() < 0.7, "mean jump count {mean}");

    // Zero intensity is the same as no jumps.
    let mut zero = flat.clone();
    zero.jumps = jumps(0.0, -0.1, 0.0);
    assert_eq!(points(&zero, P0, 9, 0, 50), points(&flat, P0, 9, 0, 50));
}

#[test]
fn prices_saturate_instead_of_reaching_zero_or_overflowing() {
    // Huge drift up: hits U256::MAX and stays there, never wraps.
    let big = format!("1{}", "0".repeat(48)); // 1e30 as wad
    let mut p = process(DAY_MS, 0.0, 0.0);
    p.gbm.as_mut().unwrap().drift = big.clone();
    let up = points(&p, P0, 1, 0, 3);
    assert_eq!(up[1].1, U256::MAX);
    assert_eq!(up[2].1, U256::MAX);
    // Huge drift down: floors at 1 wei.
    p.gbm.as_mut().unwrap().drift = format!("-{big}");
    let down = points(&p, P0, 1, 0, 3);
    assert_eq!(down[2].1, U256::ONE);
    // Smallest multiplier on the smallest price; largest on the largest.
    let mut p = process(1_000, 0.0, 0.0);
    p.shocks = vec![shock(0, 1e-18)];
    assert_eq!(points(&p, "1", 1, 0, 1)[0].1, U256::ONE);
    p.shocks[0].multiplier = format!("1{}", "0".repeat(58)); // 1e40 as wad
    assert_eq!(points(&p, &U256::MAX.to_string(), 1, 0, 1)[0].1, U256::MAX);
    // Largest accepted parameters over 10-year ticks: the -volatility^2/2 term dominates,
    // so every later price floors at 1 wei. A NaN log return would show as U256::MAX.
    let max_param = format!("1{}", "0".repeat(118)); // 1e100 as wad
    let mut wild = process(10 * 365 * DAY_MS, 0.0, 0.0);
    let gbm = wild.gbm.as_mut().unwrap();
    gbm.volatility = max_param.clone();
    gbm.drift = max_param.clone();
    wild.jumps = jumps(0.1, 0.0, 0.0);
    let j = wild.jumps.as_mut().unwrap();
    j.mean = max_param.clone();
    j.stddev = max_param;
    let pts = points(&wild, P0, 1, 0, 50);
    assert!(pts[1..].iter().all(|p| p.1 == U256::ONE), "{pts:?}");
}

#[test]
fn rejects_invalid_params() {
    let ok = process(1_000, 0.0, 0.1);
    let reject = |p: &PriceProcess, initial: &str, field: &str| {
        let e = PricePath::new(p, initial).unwrap_err();
        assert_eq!(e.field, field, "{e}");
    };
    assert!(PricePath::new(&ok, P0).is_ok());
    reject(&ok, "0", "initial_price");
    reject(&ok, "-1", "initial_price");
    reject(&ok, "1.5", "initial_price");
    reject(&ok, &format!("{}0", U256::MAX), "initial_price");

    let mut p = ok.clone();
    p.tick_interval_ms = 0;
    reject(&p, P0, "tick_interval_ms");

    let mut p = ok.clone();
    p.gbm = None;
    reject(&p, P0, "gbm");

    let mut p = ok.clone();
    p.gbm.as_mut().unwrap().volatility = "-1".into();
    reject(&p, P0, "gbm.volatility");

    let mut p = ok.clone();
    p.gbm.as_mut().unwrap().drift = "".into();
    reject(&p, P0, "gbm.drift");

    let mut p = ok.clone();
    p.jumps = jumps(MAX_JUMP_INTENSITY_PER_YEAR * 2.0, 0.0, 0.0);
    reject(&p, P0, "jumps.intensity");

    let mut p = ok.clone();
    p.jumps = jumps(1.0, 0.0, 0.0);
    p.jumps.as_mut().unwrap().stddev = "-5".into();
    reject(&p, P0, "jumps.stddev");

    // Each just over MAX_PARAM (1e100), as a wad string.
    let over = format!("2{}", "0".repeat(118));
    let mut p = ok.clone();
    p.gbm.as_mut().unwrap().drift = format!("-{over}");
    reject(&p, P0, "gbm.drift");
    let mut p = ok.clone();
    p.gbm.as_mut().unwrap().volatility = over.clone();
    reject(&p, P0, "gbm.volatility");
    let mut p = ok.clone();
    p.jumps = jumps(1.0, 0.0, 0.0);
    p.jumps.as_mut().unwrap().mean = format!("-{over}");
    reject(&p, P0, "jumps.mean");
    p.jumps = jumps(1.0, 0.0, 0.0);
    p.jumps.as_mut().unwrap().stddev = over;
    reject(&p, P0, "jumps.stddev");

    // Allowed intensity, but a tick long enough to expect twice MAX_JUMPS_PER_STEP.
    let mut p = ok.clone();
    p.jumps = jumps(MAX_JUMP_INTENSITY_PER_YEAR, 0.0, 0.0);
    p.tick_interval_ms =
        (2.0 * MAX_JUMPS_PER_STEP / MAX_JUMP_INTENSITY_PER_YEAR * 365.0 * DAY_MS as f64) as u64;
    reject(&p, P0, "jumps.intensity");

    let mut p = ok.clone();
    p.shocks = vec![shock(0, 0.0)];
    reject(&p, P0, "shocks.multiplier");
}

#[test]
fn fixture_scenario_price_processes_are_valid() {
    let json = include_str!("../../lensym-proto/tests/fixtures/scenario.json");
    let scenario: Scenario = serde_json::from_str(json).unwrap();
    assert!(!scenario.assets.is_empty());
    for a in &scenario.assets {
        let p = a.price_process.as_ref().unwrap();
        let pts = points(p, &a.initial_price, 1, 0, 400);
        assert_eq!(pts[0].1.to_string(), a.initial_price);
    }
}
