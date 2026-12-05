//! Morpho Blue maths matching morpho-org/morpho-blue at commit
//! `e9df9fba6288dec1323ad10d57e915f9089098ec` bit-for-bit, on ruint's `U256` and the [`I256`]
//! here. No floats.
//!
//! Every function that can revert in Solidity returns an `Option`: `None` exactly where the
//! Solidity version reverts (Panic 0x11 / 0x12, or a `require`), never a wrapped or saturated
//! value.
//!
//! GPL-2.0-or-later (see `LICENSE`). The ported modules are based on MIT-licensed Morpho Blue
//! files, Copyright (c) 2023-2026 Morpho Association; each keeps that notice in its header.

pub mod adaptive_curve_irm;
pub mod exp_lib;
pub mod math_lib;
pub mod shares_math_lib;
mod signed;
pub mod utils_lib;

pub use ruint::aliases::U256;
pub use signed::I256;
