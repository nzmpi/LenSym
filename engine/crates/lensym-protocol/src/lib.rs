//! The lending-protocol interface of a LenSym path: the [`Protocol`] operations and read-only
//! views the simulation uses, and the types they share. Protocol crates implement it;
//! nothing here depends on a protocol implementation.
//!
//! Prices are in the oracle base currency, USD with 8 decimals (`100_000_000` = $1).

pub use ruint::aliases::U256;
use ruint::uint;

/// An account of the simulation (borrower, lender, liquidator).
pub type AccountId = u32;
/// Index of a reserve, in the order the protocol was created with. Prices are indexed by it.
pub type ReserveId = usize;

/// The health factor (wad) below which an account can be liquidated: 1.0.
pub const HEALTH_FACTOR_LIQUIDATION_THRESHOLD: U256 = uint!(1_000_000_000_000_000_000_U256);

/// The protocol operations the engine calls, and the read-only views the simulation reads.
///
/// Times are simulated ms; prices are base-currency prices indexed by [`ReserveId`].
/// A failed operation returns the error Solidity would revert with and leaves the state
/// unchanged, like a reverted transaction. Views take a valid [`ReserveId`] and panic
/// otherwise, like a slice index; their token amounts saturate at `U256::MAX` on overflow.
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

    /// Wad; `U256::MAX` without debt. Liquidatable below
    /// [`HEALTH_FACTOR_LIQUIDATION_THRESHOLD`].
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

    /// The account's balances in `reserve` at `now_ms`, without accruing.
    fn position(&self, now_ms: u64, account: AccountId, reserve: ReserveId) -> Position;

    /// The reserve's state at `now_ms`, without accruing.
    fn reserve_state(&self, now_ms: u64, reserve: ReserveId) -> ReserveState;

    /// The (collateral, debt) reserve pairs [`Protocol::liquidate`] may be called with for
    /// `borrower`, in a fixed order.
    fn liquidation_pairs(&self, borrower: AccountId) -> Vec<(ReserveId, ReserveId)>;

    /// Feeds the protocol's whole state, and that of accounts `0..accounts`, to `put` in a
    /// fixed order, for the path's state hash.
    fn hash_state(&self, accounts: AccountId, put: &mut dyn FnMut(U256));
}

/// One account's balances in one reserve, token units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    /// What the account can withdraw if liquidity allows.
    pub supplied: U256,
    /// What counts as the account's collateral.
    pub collateral: U256,
    pub debt: U256,
}

/// One reserve's state, token units unless noted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReserveState {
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
    /// Collateral sent to the treasury.
    pub protocol_fee: U256,
    /// The borrower has no collateral left; all their remaining debt became reserve deficit.
    pub bad_debt: bool,
}

/// Revert reasons: Aave's (`Errors.sol`) for the paths the model has, plus `Math` for a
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
