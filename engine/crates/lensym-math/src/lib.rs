//! Integer fixed-point maths matching Aave v3 bit-for-bit: wad (1e18), ray (1e27),
//! percentages in basis points (1e4) and interest accrual. No floats.
//!
//! Every function that can revert in Solidity returns `Option<U256>`: `None` exactly where the
//! Solidity version reverts, never a wrapped or saturated value.

pub mod math_utils;
pub mod percentage;
pub mod wad_ray;

pub use ruint::aliases::U256;

// Aave guards each operation with a pre-check such as `a > (MAX - half) / b`. For unsigned
// integers that check is true exactly when `a * b + half` exceeds U256::MAX, so checked
// arithmetic gives the same revert set; the tests pin it against the literal Solidity guards.

/// `(a * b + half) / unit`, `None` if `a * b + half` overflows.
fn mul_half_up(a: U256, b: U256, half: U256, unit: U256) -> Option<U256> {
    Some(a.checked_mul(b)?.checked_add(half)? / unit)
}

/// `(a * unit + b / 2) / b`, `None` if `b == 0` or `a * unit + b / 2` overflows.
fn div_half_up(a: U256, b: U256, unit: U256) -> Option<U256> {
    a.checked_mul(unit)?.checked_add(b >> 1)?.checked_div(b)
}

/// `floor(a * b / d)`, `None` if `d == 0` or `a * b` overflows.
fn mul_div_floor(a: U256, b: U256, d: U256) -> Option<U256> {
    a.checked_mul(b)?.checked_div(d)
}

/// `ceil(a * b / d)`, `None` if `d == 0` or `a * b` overflows.
fn mul_div_ceil(a: U256, b: U256, d: U256) -> Option<U256> {
    let p = a.checked_mul(b)?;
    if d.is_zero() {
        return None;
    }
    let (q, r) = p.div_rem(d);
    // Cannot overflow: a non-zero remainder means d >= 2, so q <= MAX / 2.
    Some(if r.is_zero() { q } else { q + U256::ONE })
}
