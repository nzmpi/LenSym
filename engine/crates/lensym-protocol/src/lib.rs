//! The lending-protocol interface of a LenSym path: the [`Protocol`] operations and read-only
//! views the simulation uses, and the types they share. Protocol crates implement it;
//! nothing here depends on a protocol implementation.
//!
//! Prices are in the oracle base currency, USD with 8 decimals (`100_000_000` = $1).

pub use ruint::aliases::U256;
use ruint::uint;

/// An account of the simulation (borrower, lender, liquidator).
pub type AccountId = u32;
/// A protocol's unit of state, in the order the protocol was created with: an Aave reserve, a
/// Morpho market. Positions, market state and liquidations are per market.
pub type MarketId = usize;
/// An asset (token); prices are indexed by it. An Aave reserve is both a market and an asset,
/// with the same index; a Morpho market lends one asset against another (see
/// [`Protocol::market_assets`]), and several markets may share assets.
pub type AssetId = usize;

/// The health factor (wad) below which an account can be liquidated: 1.0.
pub const HEALTH_FACTOR_LIQUIDATION_THRESHOLD: U256 = uint!(1_000_000_000_000_000_000_U256);

/// The protocol operations the engine calls, and the read-only views the simulation reads.
///
/// Times are simulated ms; prices are base-currency prices indexed by [`AssetId`].
/// A failed operation returns the error Solidity would revert with and leaves the state
/// unchanged, like a reverted transaction. Views take a valid [`MarketId`] and panic
/// otherwise, like a slice index; their token amounts saturate at `U256::MAX` on overflow.
pub trait Protocol {
    /// Lends the market's loan asset (for Aave, also collateral if enabled).
    fn supply(
        &mut self,
        now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
    ) -> Result<(), Error>;

    /// `amount == U256::MAX` withdraws the whole balance. Returns the amount withdrawn.
    fn withdraw(
        &mut self,
        now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
        prices: &[U256],
    ) -> Result<U256, Error>;

    fn borrow(
        &mut self,
        now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
        prices: &[U256],
    ) -> Result<(), Error>;

    /// Repays at most the current debt (`U256::MAX` repays all). Returns the amount repaid.
    fn repay(
        &mut self,
        now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
    ) -> Result<U256, Error>;

    /// Deposits the market's collateral asset as collateral (for Aave, the same as `supply`).
    fn supply_collateral(
        &mut self,
        now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
    ) -> Result<(), Error>;

    /// `amount == U256::MAX` withdraws all the collateral (for Aave, the same as `withdraw`).
    /// Returns the amount withdrawn.
    fn withdraw_collateral(
        &mut self,
        now_ms: u64,
        account: AccountId,
        market: MarketId,
        amount: U256,
        prices: &[U256],
    ) -> Result<U256, Error>;

    /// Accrues interest on every market up to `now_ms` and refreshes the rates.
    fn accrue(&mut self, now_ms: u64) -> Result<(), Error>;

    /// The liquidator repays up to `debt_to_cover` of the borrower's debt in market `debt` and
    /// receives collateral from market `collateral` (the same market for Morpho).
    #[allow(clippy::too_many_arguments)]
    fn liquidate(
        &mut self,
        now_ms: u64,
        liquidator: AccountId,
        borrower: AccountId,
        collateral: MarketId,
        debt: MarketId,
        debt_to_cover: U256,
        prices: &[U256],
    ) -> Result<Liquidation, Error>;

    /// Wad; `U256::MAX` without debt. Liquidatable below
    /// [`HEALTH_FACTOR_LIQUIDATION_THRESHOLD`].
    fn health_factor(
        &self,
        now_ms: u64,
        account: AccountId,
        prices: &[U256],
    ) -> Result<U256, Error>;

    /// The account's balances in `market` at `now_ms`, without accruing.
    fn position(&self, now_ms: u64, account: AccountId, market: MarketId) -> Position;

    /// The market's state at `now_ms`, without accruing.
    fn market_state(&self, now_ms: u64, market: MarketId) -> MarketState;

    /// The assets `market` lends and takes as collateral.
    fn market_assets(&self, market: MarketId) -> MarketAssets;

    /// The (collateral, debt) market pairs [`Protocol::liquidate`] may be called with for
    /// `borrower`, in a fixed order.
    fn liquidation_pairs(&self, borrower: AccountId) -> Vec<(MarketId, MarketId)>;

    /// Feeds the protocol's whole state, and that of accounts `0..accounts`, to `put` in a
    /// fixed order, for the path's state hash.
    fn hash_state(&self, accounts: AccountId, put: &mut dyn FnMut(U256));
}

/// The assets of one market.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketAssets {
    /// Supplied, borrowed and repaid.
    pub loan: AssetId,
    /// Held as collateral and seized by liquidations.
    pub collateral: AssetId,
}

/// One account's balances in one market, token units: `supplied` and `debt` of the market's
/// loan asset, `collateral` of its collateral asset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    /// What the account can withdraw if liquidity allows.
    pub supplied: U256,
    /// What counts as the account's collateral.
    pub collateral: U256,
    pub debt: U256,
}

/// One market's state, loan-asset token units unless noted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarketState {
    /// Lenders' claims.
    pub supplied: U256,
    /// Borrowers' debt.
    pub debt: U256,
    /// Underlying available to withdraw and borrow.
    pub cash: U256,
    /// As stored at the last update, ray.
    pub liquidity_rate: U256,
    pub variable_borrow_rate: U256,
    /// Written-off debt not yet covered.
    pub deficit: U256,
    /// Protocol income not credited to the treasury yet.
    pub treasury_accrued: U256,
    /// Liquidation fees credited to the treasury.
    pub treasury_fees: U256,
}

/// The result of a liquidation, in token units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Liquidation {
    /// Debt the liquidator repaid.
    pub debt_repaid: U256,
    /// Collateral underlying the liquidator received.
    pub collateral_received: U256,
    /// Collateral sent to the treasury.
    pub protocol_fee: U256,
    /// The borrower has no collateral left; their remaining debt was written off.
    pub bad_debt: bool,
}

/// Revert reasons: Aave's (`Errors.sol`) and Morpho's (`ErrorsLib.sol`) for the paths the
/// models have, plus `Math` for a Solidity panic (overflow, underflow, division by zero), e.g.
/// borrowing more than an Aave reserve holds.
// The discriminants feed the path state hash: append new variants, never reorder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidReserveParams,
    InvalidReserveFactor,
    InvalidLiquidationProtocolFee,
    InvalidDecimals,
    InvalidOptimalUsageRatio,
    Slope2MustBeGteSlope1,
    InvalidMaxRate,
    /// No reserve or market with this id (the models' own check; Morpho's nearest is
    /// `MARKET_NOT_CREATED`).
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
    // Morpho `ErrorsLib`, by its constant names.
    /// `MAX_LLTV_EXCEEDED`: the LLTV is not below 1.
    MaxLltvExceeded,
    MaxFeeExceeded,
    AlreadySet,
    InconsistentInput,
    ZeroAssets,
    InsufficientCollateral,
    InsufficientLiquidity,
    /// `HEALTHY_POSITION`.
    HealthyPosition,
    MaxUint128Exceeded,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

impl std::error::Error for Error {}
