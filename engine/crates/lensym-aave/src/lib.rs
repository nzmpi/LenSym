//! [`AavePool`], a port of Aave v3.7.0's pool logic on U256 fixed point, implementing
//! [`Protocol`] (from the MIT `lensym-protocol` crate, re-exported here with its types).
//!
//! The pure calculation modules ([`rates`], [`reserve`], [`generic`], [`liquidation`],
//! [`token_math`]) take raw integers so they can be checked against Solidity vectors
//! directly. Prices are in the oracle base currency, USD with 8 decimals as in Aave v3
//! (`100_000_000` = $1): the liquidation constants assume that unit.

pub mod generic;
pub mod liquidation;
mod pool;
pub mod rates;
pub mod reserve;
pub mod token_math;

pub use lensym_math::U256;
pub use lensym_protocol::{
    AccountId, AssetId, Error, Liquidation, MarketAssets, MarketId, MarketState, Position, Protocol,
};
/// Index of a reserve, in the order the pool was created with: both its [`MarketId`] and its
/// [`AssetId`].
pub type ReserveId = usize;

pub use pool::{AavePool, Reserve, ReserveConfig, UserReserve};

/// `IPool.getUserAccountData`, plus whether any collateral has zero LTV.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountData {
    /// Base currency.
    pub total_collateral_base: U256,
    /// Base currency.
    pub total_debt_base: U256,
    /// Base currency.
    pub available_borrows_base: U256,
    /// Collateral-weighted average, bps.
    pub current_liquidation_threshold: U256,
    /// Collateral-weighted average, bps.
    pub ltv: U256,
    /// Wad.
    pub health_factor: U256,
    pub has_zero_ltv_collateral: bool,
}
