//! Price impact of liquidators' sales of seized collateral.
//!
//! Selling `q` USD of an asset (valued at the true price `P` before the sale) walks the
//! marginal price down to `P * 0.99^(q / depth)`: a sale of `depth` USD leaves it 1%
//! lower. The proceeds are the integral of that price over the sale,
//! `depth / k * (1 - 0.99^(q / depth))` with `k = -ln(0.99)`, so they rise with `q`, stay
//! below `q`, and never exceed `depth / k` (about 99.5 depth). Each sale is priced on its
//! own: impact neither moves the price path nor carries over to later sales.
//!
//! As in [`crate::price`], floats are only `libm` and IEEE-754 basic arithmetic, so
//! results are platform-independent; amounts enter and leave as wad `U256`.

use lensym_proto::v1::Liquidity;
use ruint::aliases::U256;

use crate::price::{ParamError, parse_u256};

/// One asset's market depth.
#[derive(Debug, Clone, Copy)]
pub struct Depth {
    depth: f64,
}

impl Depth {
    /// Validates the asset's `liquidity` (untrusted scenario JSON): required, and
    /// `depth_usd` is a wad string > 0.
    pub fn new(liquidity: Option<&Liquidity>) -> Result<Self, ParamError> {
        let Some(l) = liquidity else {
            return Err(ParamError {
                field: "liquidity",
                reason: "is required",
            });
        };
        if parse_u256(&l.depth_usd, "liquidity.depth_usd")?.is_zero() {
            return Err(ParamError {
                field: "liquidity.depth_usd",
                reason: "must be > 0",
            });
        }
        // Digits only, <= U256::MAX, so this is one correctly rounded, finite conversion.
        let depth = l.depth_usd.parse().expect("validated digits");
        Ok(Self { depth })
    }

    /// USD proceeds (wad) of selling `notional_usd` (wad, at the true pre-sale price).
    /// Always `<= notional_usd`; floored to the wei.
    pub fn proceeds(&self, notional_usd: U256) -> U256 {
        if notional_usd.is_zero() {
            return U256::ZERO;
        }
        let k = -libm::log1p(-0.01);
        // q and depth are finite and depth >= 1, so x is finite and >= 0.
        let x = k * f64::from(notional_usd) / self.depth;
        // Floored so proceeds are never overstated.
        let p = libm::floor(-libm::expm1(-x) * self.depth / k);
        // f64 rounding may land a hair above q, or past U256::MAX for a huge depth.
        U256::try_from(p).unwrap_or(U256::MAX).min(notional_usd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAD: u128 = 1_000_000_000_000_000_000;

    fn depth(s: &str) -> Result<Depth, ParamError> {
        Depth::new(Some(&Liquidity {
            depth_usd: s.into(),
        }))
    }

    fn usd(x: u128) -> U256 {
        U256::from(x * WAD)
    }

    #[test]
    fn validation() {
        assert_eq!(Depth::new(None).unwrap_err().field, "liquidity");
        for s in ["", "0", "-1", "1.5", "1e18", " 1"] {
            assert_eq!(depth(s).unwrap_err().field, "liquidity.depth_usd", "{s:?}");
        }
        assert!(depth(&format!("{}0", U256::MAX)).is_err());
        assert!(depth("1").is_ok());
        assert!(depth(&U256::MAX.to_string()).is_ok());
    }

    #[test]
    fn sale_of_depth_ends_one_percent_lower() {
        let d = depth(&usd(1_000_000).to_string()).unwrap();
        // Proceeds of D = D * 0.01 / k: average price ~0.4992% below P.
        let p = f64::from(d.proceeds(usd(1_000_000))) / 1e18;
        assert!((p - 1e6 * 0.01 / -libm::log(0.99)).abs() < 1e-6, "{p}");
        // Marginal price after D, from the proceeds of one extra USD: 0.99 P.
        let m = f64::from(d.proceeds(usd(1_000_001)) - d.proceeds(usd(1_000_000))) / 1e18;
        assert!((m - 0.99).abs() < 1e-6, "{m}");
    }

    #[test]
    fn proceeds_monotonic_below_q_and_capped() {
        let d = depth(&usd(1_000).to_string()).unwrap();
        assert_eq!(d.proceeds(U256::ZERO), U256::ZERO);
        let mut last = U256::ZERO;
        for q in [1u128, 10, 1_000, 10_000, 100_000, 1_000_000, 1_000_000_000] {
            let p = d.proceeds(usd(q));
            assert!(p > last && p <= usd(q), "{q}");
            last = p;
        }
        // Cap: depth / k ~= 99.4992 depth.
        let cap = 1_000.0 / -libm::log(0.99);
        assert!((f64::from(d.proceeds(U256::MAX)) / 1e18 - cap).abs() < 1e-6);
    }

    #[test]
    fn tiny_sales_and_extremes_do_not_panic() {
        let d = depth("1").unwrap();
        assert_eq!(d.proceeds(U256::ONE), U256::ZERO);
        assert!(d.proceeds(U256::MAX) <= U256::from(100));
        let deep = depth(&U256::MAX.to_string()).unwrap();
        assert!(deep.proceeds(U256::ONE) <= U256::ONE);
        assert!(deep.proceeds(U256::MAX) < U256::MAX);
    }

    #[test]
    fn pinned_value() {
        // Guards platform independence: an exact result, not a tolerance.
        let d = depth(&usd(5_000_000).to_string()).unwrap();
        assert_eq!(
            d.proceeds(usd(2_000_000)).to_string(),
            "1995985247408713581461504"
        );
    }
}
