//! The lending protocol of a LenSym path: the [`Protocol`] operations the engine calls and
//! [`AavePool`], a port of Aave v3.7.0's pool logic on U256 fixed point.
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
pub use pool::{AavePool, Reserve, ReserveConfig, UserReserve};

/// An account of the simulation (borrower, lender, liquidator).
pub type AccountId = u32;
/// Index of a reserve, in the order the pool was created with.
pub type ReserveId = usize;

/// The protocol operations the engine calls. Aave v3 ([`AavePool`]) is the only
/// implementation for now.
///
/// Times are simulated ms; prices are base-currency prices indexed by [`ReserveId`].
/// A failed operation returns the error Solidity would revert with and leaves the state
/// unchanged, like a reverted transaction.
pub trait Protocol {
    fn supply(
        &mut self,
        now_ms: u64,
        account: AccountId,
        reserve: ReserveId,
        amount: U256,
    ) -> Result<(), Error>;

    /// `amount == U256::MAX` withdraws the whole balance. Returns the amount withdrawn.
    fn withdraw(
        &mut self,
        now_ms: u64,
        account: AccountId,
        reserve: ReserveId,
        amount: U256,
        prices: &[U256],
    ) -> Result<U256, Error>;

    fn borrow(
        &mut self,
        now_ms: u64,
        account: AccountId,
        reserve: ReserveId,
        amount: U256,
        prices: &[U256],
    ) -> Result<(), Error>;

    /// Repays at most the current debt (`U256::MAX` repays all). Returns the amount repaid.
    fn repay(
        &mut self,
        now_ms: u64,
        account: AccountId,
        reserve: ReserveId,
        amount: U256,
    ) -> Result<U256, Error>;

    /// Accrues interest on every reserve up to `now_ms` and refreshes the rates.
    fn accrue(&mut self, now_ms: u64) -> Result<(), Error>;

    /// The liquidator repays up to `debt_to_cover` of the borrower's `debt` reserve and
    /// receives `collateral` reserve underlying.
    #[allow(clippy::too_many_arguments)]
    fn liquidate(
        &mut self,
        now_ms: u64,
        liquidator: AccountId,
        borrower: AccountId,
        collateral: ReserveId,
        debt: ReserveId,
        debt_to_cover: U256,
        prices: &[U256],
    ) -> Result<Liquidation, Error>;

    /// Wad; `U256::MAX` without debt.
    fn health_factor(
        &self,
        now_ms: u64,
        account: AccountId,
        prices: &[U256],
    ) -> Result<U256, Error>;

    fn account_data(
        &self,
        now_ms: u64,
        account: AccountId,
        prices: &[U256],
    ) -> Result<AccountData, Error>;
}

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

/// The result of a liquidation, in token units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Liquidation {
    /// Debt the liquidator repaid.
    pub debt_repaid: U256,
    /// Collateral underlying the liquidator received.
    pub collateral_received: U256,
    /// Collateral aTokens sent to the treasury.
    pub protocol_fee: U256,
    /// The borrower has no collateral left; all their remaining debt became reserve deficit.
    pub bad_debt: bool,
}

/// Aave's revert reasons (`Errors.sol`) for the paths the model has, plus `Math` for a
/// Solidity panic (overflow, underflow, division by zero), e.g. borrowing more than the
/// reserve holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidReserveParams,
    InvalidReserveFactor,
    InvalidLiquidationProtocolFee,
    InvalidDecimals,
    InvalidOptimalUsageRatio,
    Slope2MustBeGteSlope1,
    InvalidMaxRate,
    /// No reserve with this id (the model's own check, not an Aave error).
    UnknownReserve,
    InvalidAmount,
    InvalidBurnAmount,
    NotEnoughAvailableUserBalance,
    NoDebtOfSelectedType,
    LtvValidationFailed,
    HealthFactorLowerThanLiquidationThreshold,
    CollateralCannotCoverNewBorrow,
    SelfLiquidation,
    HealthFactorNotBelowThreshold,
    CollateralCannotBeLiquidated,
    SpecifiedCurrencyNotBorrowedByUser,
    MustNotLeaveDust,
    Math,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

impl std::error::Error for Error {}
