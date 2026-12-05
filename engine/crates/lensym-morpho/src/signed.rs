//! Solidity `int256` as a two's-complement [`U256`] (ruint has no signed type): checked
//! `+ - * /` returning `None` where Solidity 0.8 panics (0x11 overflow, 0x12 division by zero),
//! and the wrapping operations of an `unchecked` block.

use std::cmp::Ordering;

use crate::U256;

/// A Solidity `int256`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct I256(U256);

/// Bit 255, the sign bit; also the magnitude of `type(int256).min`.
const SIGN: U256 = U256::from_limbs([0, 0, 0, 1 << 63]);

impl I256 {
    pub const ZERO: Self = Self(U256::ZERO);
    pub const MIN: Self = Self(SIGN);
    pub const MAX: Self = Self(SIGN.wrapping_sub(U256::ONE));

    /// `int256(x)` for a `uint256` `x`: same bits (Solidity's explicit cast never reverts).
    pub const fn from_raw(x: U256) -> Self {
        Self(x)
    }

    /// `uint256(self)`: same bits.
    pub const fn into_raw(self) -> U256 {
        self.0
    }

    /// Sign-extends an `i128`.
    pub const fn from_i128(x: i128) -> Self {
        let ext = if x < 0 { u64::MAX } else { 0 };
        Self(U256::from_limbs([x as u64, (x >> 64) as u64, ext, ext]))
    }

    pub const fn is_negative(self) -> bool {
        self.0.bit(255)
    }

    fn unsigned_abs(self) -> U256 {
        if self.is_negative() {
            self.0.wrapping_neg()
        } else {
            self.0
        }
    }

    /// `±mag`, `None` if it is outside `int256`.
    fn from_sign_and_abs(negative: bool, mag: U256) -> Option<Self> {
        if negative {
            (mag <= SIGN).then(|| Self(mag.wrapping_neg()))
        } else {
            (mag < SIGN).then_some(Self(mag))
        }
    }

    /// `self + rhs`, `None` on overflow.
    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        let r = self.wrapping_add(rhs);
        // Overflow iff both operands have the same sign and the result has the other one.
        (self.is_negative() != rhs.is_negative() || r.is_negative() == self.is_negative())
            .then_some(r)
    }

    /// `self - rhs`, `None` on overflow.
    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        let r = self.wrapping_sub(rhs);
        (self.is_negative() == rhs.is_negative() || r.is_negative() == self.is_negative())
            .then_some(r)
    }

    /// `self * rhs`, `None` on overflow.
    pub fn checked_mul(self, rhs: Self) -> Option<Self> {
        let mag = self.unsigned_abs().checked_mul(rhs.unsigned_abs())?;
        Self::from_sign_and_abs(self.is_negative() != rhs.is_negative(), mag)
    }

    /// `self / rhs` rounded towards zero, `None` if `rhs == 0` or `MIN / -1`.
    pub fn checked_div(self, rhs: Self) -> Option<Self> {
        let mag = self.unsigned_abs().checked_div(rhs.unsigned_abs())?;
        Self::from_sign_and_abs(self.is_negative() != rhs.is_negative(), mag)
    }

    pub fn wrapping_add(self, rhs: Self) -> Self {
        Self(self.0.wrapping_add(rhs.0))
    }

    pub fn wrapping_sub(self, rhs: Self) -> Self {
        Self(self.0.wrapping_sub(rhs.0))
    }

    pub fn wrapping_mul(self, rhs: Self) -> Self {
        Self(self.0.wrapping_mul(rhs.0))
    }

    pub fn wrapping_neg(self) -> Self {
        Self(self.0.wrapping_neg())
    }

    /// Unchecked `/`: `MIN / -1` wraps to `MIN`. Panics if `rhs == 0`, as Solidity does even
    /// in `unchecked`.
    pub fn wrapping_div(self, rhs: Self) -> Self {
        assert!(rhs != Self::ZERO, "division by zero");
        self.checked_div(rhs).unwrap_or(Self::MIN)
    }

    /// `self << n`, wrapping (Solidity never checks shifts).
    pub fn wrapping_shl(self, n: usize) -> Self {
        Self(self.0 << n)
    }

    /// `self >> n`, arithmetic (rounds towards negative infinity, as Solidity's `int256 >>`).
    pub fn sar(self, n: usize) -> Self {
        Self(self.0.arithmetic_shr(n))
    }
}

impl Ord for I256 {
    fn cmp(&self, other: &Self) -> Ordering {
        // Flipping the sign bit maps int256 order onto uint256 order.
        (self.0 ^ SIGN).cmp(&(other.0 ^ SIGN))
    }
}

impl PartialOrd for I256 {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn i(x: i128) -> I256 {
        I256::from_i128(x)
    }

    #[test]
    fn matches_i128_away_from_the_edges() {
        let xs = [
            0,
            1,
            -1,
            7,
            -7,
            3,
            -3,
            i128::from(i64::MAX),
            i128::from(i64::MIN),
        ];
        for &a in &xs {
            for &b in &xs {
                assert_eq!(i(a).checked_add(i(b)), Some(i(a + b)));
                assert_eq!(i(a).checked_sub(i(b)), Some(i(a - b)));
                assert_eq!(i(a).checked_mul(i(b)), Some(i(a * b)));
                assert_eq!(i(a).checked_div(i(b)), a.checked_div(b).map(i));
                assert_eq!(i(a).cmp(&i(b)), a.cmp(&b));
            }
        }
        assert_eq!(i(-7).sar(1), i(-4));
        assert_eq!(i(-7).wrapping_shl(2), i(-28));
    }

    #[test]
    fn overflow_edges() {
        let (min, max, one) = (I256::MIN, I256::MAX, i(1));
        assert_eq!(max.checked_add(one), None);
        assert_eq!(min.checked_sub(one), None);
        assert_eq!(min.checked_add(i(-1)), None);
        assert_eq!(max.checked_sub(i(-1)), None);
        assert_eq!(min.checked_mul(i(-1)), None);
        assert_eq!(min.checked_div(i(-1)), None);
        assert_eq!(min.wrapping_div(i(-1)), min);
        assert_eq!(one.checked_div(I256::ZERO), None);
        assert_eq!(min.checked_mul(one), Some(min));
        assert_eq!(max.checked_mul(i(-1)), Some(min.checked_add(one).unwrap()));
        // 2^254 * 2 overflows, -(2^254) * 2 = MIN does not.
        let half = I256::from_raw(SIGN >> 1);
        assert_eq!(half.checked_mul(i(2)), None);
        assert_eq!(half.wrapping_neg().checked_mul(i(2)), Some(min));
        assert!(min < i(-1) && i(-1) < I256::ZERO && I256::ZERO < max);
    }
}
