//! Synthetic true-price paths: geometric Brownian motion in log price, optional
//! compound-Poisson jumps, and scripted shocks.
//!
//! Floats live only inside a [`PricePath`]; transcendental functions come from the
//! pure-Rust `libm` and the rest is IEEE-754 basic arithmetic, so a path depends only
//! on its parameters and its RNG, not on the platform. Prices leave as wad `U256`.
//!
//! Model, with `X` the log return since t = 0 and `dt` in years (365 days):
//! - diffusion: `X += (drift - volatility^2 / 2) dt + volatility sqrt(dt) Z`, exact for GBM
//!   over any step, so `E[P_t] = P_0 exp(drift t)` without jumps;
//! - jumps: arrivals at rate `intensity` per year, each adding `N(mean, stddev^2)` to `X`;
//!   `drift` is not compensated for them;
//! - shocks: at `at_ms`, `X += ln(multiplier)`, i.e. the price is multiplied by it.
//!
//! The path emits a point at every tick (0, tick, 2 tick, ...) and at every shock time,
//! evolving the process exactly over the gap since the previous point.

use std::fmt;

use lensym_engine::Rng;
use lensym_proto::v1::PriceProcess;
use ruint::aliases::U256;

const MS_PER_YEAR: f64 = 365.0 * 86_400_000.0;

/// Highest accepted jump intensity, per year. The work per step grows with the
/// expected jump count, so an untrusted scenario must not set it unbounded.
pub const MAX_JUMP_INTENSITY_PER_YEAR: f64 = 1e6;

/// Highest accepted expected jump count per tick (`intensity * tick / year`). Shocks only
/// shorten steps, so this bounds the jump loop of every step.
pub const MAX_JUMPS_PER_STEP: f64 = 1e4;

/// Highest accepted `|drift|`, `volatility`, `|jumps.mean|` and `jumps.stddev`. With
/// these bounded, every step adds a finite amount to the log return, so it never
/// becomes NaN.
pub const MAX_PARAM: f64 = 1e100;

/// An invalid price-process parameter in the scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamError {
    pub field: &'static str,
    pub reason: &'static str,
}

impl fmt::Display for ParamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.reason)
    }
}

impl std::error::Error for ParamError {}

pub(crate) fn err<T>(field: &'static str, reason: &'static str) -> Result<T, ParamError> {
    Err(ParamError { field, reason })
}

#[derive(Debug, Clone, Copy)]
struct Jumps {
    intensity: f64,
    mean: f64,
    stddev: f64,
}

/// One asset's price path. Holds no RNG: each step draws from the one passed in, so
/// the caller decides which stream (normally the path's) feeds it.
#[derive(Debug, Clone)]
pub struct PricePath {
    initial: U256,
    initial_f: f64,
    /// Log return since t = 0.
    x: f64,
    /// `drift - volatility^2 / 2`, per year.
    log_drift: f64,
    volatility: f64,
    jumps: Option<Jumps>,
    tick_ms: u64,
    /// `None` once the next tick time would overflow u64.
    next_tick: Option<u64>,
    /// `(at_ms, ln(multiplier))`, by time; same-time shocks keep scenario order.
    shocks: Vec<(u64, f64)>,
    next_shock: usize,
    now: u64,
}

impl PricePath {
    /// Validates `process` and `initial_price` (a wad string, > 0), which come from
    /// untrusted scenario JSON.
    pub fn new(process: &PriceProcess, initial_price: &str) -> Result<Self, ParamError> {
        let initial = parse_u256(initial_price, "initial_price")?;
        if initial.is_zero() {
            return err("initial_price", "must be > 0");
        }
        if process.tick_interval_ms == 0 {
            return err("tick_interval_ms", "must be > 0");
        }
        let Some(gbm) = &process.gbm else {
            return err("gbm", "is required");
        };
        let drift = parse_param(&gbm.drift, true, "gbm.drift")?;
        let volatility = parse_param(&gbm.volatility, false, "gbm.volatility")?;
        let jumps = match &process.jumps {
            None => None,
            Some(j) => {
                let intensity = parse_wad(&j.intensity, false, "jumps.intensity")?;
                if intensity > MAX_JUMP_INTENSITY_PER_YEAR {
                    return err("jumps.intensity", "exceeds MAX_JUMP_INTENSITY_PER_YEAR");
                }
                if intensity * process.tick_interval_ms as f64 / MS_PER_YEAR > MAX_JUMPS_PER_STEP {
                    return err("jumps.intensity", "exceeds MAX_JUMPS_PER_STEP per tick");
                }
                let mean = parse_param(&j.mean, true, "jumps.mean")?;
                let stddev = parse_param(&j.stddev, false, "jumps.stddev")?;
                (intensity > 0.0).then_some(Jumps {
                    intensity,
                    mean,
                    stddev,
                })
            }
        };
        let mut shocks = process
            .shocks
            .iter()
            .map(|s| {
                let m = parse_wad(&s.multiplier, false, "shocks.multiplier")?;
                if m == 0.0 {
                    return err("shocks.multiplier", "must be > 0");
                }
                Ok((s.at_ms, libm::log(m)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        shocks.sort_by_key(|s| s.0);
        Ok(Self {
            initial,
            // Digits only, so this is one correctly rounded conversion.
            initial_f: initial_price.parse().expect("validated digits"),
            x: 0.0,
            log_drift: drift - volatility * volatility / 2.0,
            volatility,
            jumps,
            tick_ms: process.tick_interval_ms,
            next_tick: Some(0),
            shocks,
            next_shock: 0,
            now: 0,
        })
    }

    /// The next point `(time_ms, wad price)`: the earlier of the next tick and the next
    /// shock, with every shock at that time applied. `None` only when ticks have run
    /// past `u64::MAX` ms and no shock is left. Prices are always in `1..=U256::MAX`.
    pub fn next_point<R: Rng + ?Sized>(&mut self, rng: &mut R) -> Option<(u64, U256)> {
        let t = self.next_time()?;
        if t > self.now {
            self.evolve((t - self.now) as f64 / MS_PER_YEAR, rng);
            self.now = t;
        }
        while let Some(&(at, ln_m)) = self.shocks.get(self.next_shock)
            && at == t
        {
            self.x += ln_m;
            self.next_shock += 1;
        }
        if self.next_tick == Some(t) {
            self.next_tick = t.checked_add(self.tick_ms);
        }
        Some((t, self.price()))
    }

    /// The time of the point [`Self::next_point`] returns next; `None` when it returns `None`.
    pub fn next_time(&self) -> Option<u64> {
        let shock_at = self.shocks.get(self.next_shock).map(|s| s.0);
        match (self.next_tick, shock_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn evolve<R: Rng + ?Sized>(&mut self, dt: f64, rng: &mut R) {
        self.x += self.log_drift * dt + self.volatility * libm::sqrt(dt) * normal(rng);
        if let Some(j) = self.jumps {
            // Exponential waits are memoryless, so the overshoot past this step can be
            // dropped and redrawn next step without changing the arrival law.
            let mut left = dt;
            loop {
                let wait = -libm::log(unit_open0(rng)) / j.intensity;
                if wait > left {
                    break;
                }
                left -= wait;
                self.x += j.mean + j.stddev * normal(rng);
            }
        }
    }

    /// Quantises to wad, saturating to `1..=U256::MAX` so no consumer sees 0 or a wrap.
    fn price(&self) -> U256 {
        if self.x == 0.0 {
            return self.initial;
        }
        // `x` stays finite (see MAX_PARAM) and `initial_f` is finite and > 0, so `p` is
        // never NaN; it may be 0 or +inf.
        let p = self.initial_f * libm::exp(self.x);
        U256::try_from(p).unwrap_or(U256::MAX).max(U256::ONE)
    }
}

/// Uniform in (0, 1], 53 bits, so `ln` of it is finite.
fn unit_open0<R: Rng + ?Sized>(rng: &mut R) -> f64 {
    to_unit_open0(rng.next_u64())
}

fn to_unit_open0(u: u64) -> f64 {
    ((u >> 11) + 1) as f64 * (1.0 / (1u64 << 53) as f64)
}

/// Standard normal by Box-Muller (one of the pair; two draws per sample).
fn normal<R: Rng + ?Sized>(rng: &mut R) -> f64 {
    let r = libm::sqrt(-2.0 * libm::log(unit_open0(rng)));
    r * libm::cos(2.0 * std::f64::consts::PI * unit_open0(rng))
}

/// A base-10 integer string: digits only, plus one leading '-' when `signed`.
fn is_int(s: &str, signed: bool) -> bool {
    let digits = if signed {
        s.strip_prefix('-').unwrap_or(s)
    } else {
        s
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// A base-10 integer string (digits only) as a U256.
pub fn parse_u256(s: &str, field: &'static str) -> Result<U256, ParamError> {
    if !is_int(s, false) {
        return err(field, "must be a base-10 integer string");
    }
    U256::from_str_radix(s, 10).or(err(field, "exceeds uint256"))
}

/// [`parse_wad`] with `|value| <= MAX_PARAM`.
fn parse_param(s: &str, signed: bool, field: &'static str) -> Result<f64, ParamError> {
    let v = parse_wad(s, signed, field)?;
    if v.abs() > MAX_PARAM {
        return err(field, "exceeds MAX_PARAM (1e100)");
    }
    Ok(v)
}

/// A wad string as an f64 (1e18 -> 1.0), correctly rounded.
fn parse_wad(s: &str, signed: bool, field: &'static str) -> Result<f64, ParamError> {
    if !is_int(s, signed) {
        return err(
            field,
            if signed {
                "must be a signed base-10 integer string"
            } else {
                "must be a base-10 integer string"
            },
        );
    }
    // Rust's float parsing is correctly rounded on every platform.
    let v: f64 = format!("{s}e-18").parse().expect("validated digits");
    if !v.is_finite() {
        return err(field, "too large");
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_wad_rejects_non_integers() {
        for s in [
            "", "-", "+1", "1.5", "1e5", "inf", "NaN", " 1", "1_000", "0x10",
        ] {
            assert!(parse_wad(s, true, "f").is_err(), "{s:?}");
        }
        assert!(parse_wad("-1", false, "f").is_err());
        assert!(parse_wad(&"9".repeat(400), false, "f").is_err());
        assert_eq!(parse_wad("600000000000000000", false, "f"), Ok(0.6));
        assert_eq!(parse_wad("-50000000000000000", true, "f"), Ok(-0.05));
        assert_eq!(parse_wad("0", false, "f"), Ok(0.0));
    }

    #[test]
    fn parse_u256_bounds() {
        let max = U256::MAX.to_string();
        assert_eq!(parse_u256(&max, "f"), Ok(U256::MAX));
        assert!(parse_u256(&format!("{max}0"), "f").is_err());
        assert!(parse_u256("-1", "f").is_err());
    }

    #[test]
    fn unit_open0_excludes_zero_includes_one() {
        assert_eq!(to_unit_open0(0), 1.0 / (1u64 << 53) as f64);
        assert_eq!(to_unit_open0(u64::MAX), 1.0);
    }
}
