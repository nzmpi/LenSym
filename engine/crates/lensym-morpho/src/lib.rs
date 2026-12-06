//! [`Morpho`], isolated Morpho Blue markets implementing `lensym_protocol::Protocol`, on Morpho
//! Blue maths matching morpho-org/morpho-blue at commit
//! `e9df9fba6288dec1323ad10d57e915f9089098ec` bit-for-bit, on ruint's `U256` and the [`I256`]
//! here. No floats.
//!
//! Every maths function that can revert in Solidity returns an `Option`: `None` exactly where
//! the Solidity version reverts (Panic 0x11 / 0x12, or a `require`), never a wrapped or
//! saturated value. [`Morpho`]'s calls return the revert reason as a `lensym_protocol::Error`.
//!
//! GPL-2.0-or-later (see `LICENSE`). The market model ports Morpho Blue's GPL-2.0-or-later
//! `Morpho.sol`; the maths modules are based on MIT-licensed Morpho Blue files, Copyright (c)
//! 2023-2026 Morpho Association; each keeps that notice in its header.

pub mod adaptive_curve_irm;
pub mod exp_lib;
pub mod math_lib;
mod morpho;
pub mod shares_math_lib;
mod signed;
pub mod utils_lib;

pub use lensym_protocol::Error;
pub use morpho::{
    Irm, Liquidated, MAX_FEE, Market, MarketParams, Morpho, ORACLE_PRICE_SCALE, Position,
    oracle_price,
};
pub use ruint::aliases::U256;
pub use signed::I256;
