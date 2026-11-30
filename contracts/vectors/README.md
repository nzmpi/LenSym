# Aave parity vectors

Test vectors produced by the real Solidity libraries of
[aave-dao/aave-v3-origin](https://github.com/aave-dao/aave-v3-origin) at tag `v3.7.0`
(commit `cff15de6d1271b0c800fc001f4aea4c263e8a597`, pinned as the `lib/aave-v3-origin` submodule).
That code is BUSL-1.1, Licensor Aave DAO. Any port of the protocol maths must reproduce every
case here with exact integer equality.

Regenerate (from `contracts/`): `forge script script/GenerateVectors.s.sol`. The run is
deterministic (fixed grids plus a keccak-seeded pseudo-random set), and CI fails if a fresh run
differs from the committed files. `forge test` replays the files against the libraries.

## Format

Every pure-function file (all except `pool_scenarios.json`) has the same shape:

```json
{
  "source": "aave-dao/aave-v3-origin v3.7.0 <path of the Aave file>",
  "count": 2,
  "cases": [
    {"fn": "wadMul", "inputs": ["1", "500000000000000000"], "outputs": ["1"], "reverts": false},
    {"fn": "wadMul", "inputs": ["<max uint256>", "2"], "outputs": [], "reverts": true}
  ]
}
```

- `fn`: the Aave function name.
- `inputs`, `outputs`: unsigned 256-bit integers as base-10 strings (no floats, no hex), in the
  order listed below for that `fn`.
- `reverts`: `true` when the Aave call reverted (overflow, underflow, division by zero, ...);
  `outputs` is then `[]`. A Rust port returning `Option`/`Result` should return `None`/`Err`.
- `count`: number of entries in `cases`.

Units: wad = 1e18, ray = 1e27, bps/percentage = 1e4 (`10000` = 100%).

## Files

How each function is reached: library `internal` functions and `LiquidationLogic`'s internal
helper are called directly from the harness `src/AaveHarness.sol`; the rate strategy is the real
deployed `DefaultReserveInterestRateStrategyV2` contract, with the harness acting as its
`PoolAddressesProvider`/pool configurator so it can set rate params.

### `wad_ray_math.json`

`src/contracts/protocol/libraries/math/WadRayMath.sol`

| fn | inputs | outputs |
|---|---|---|
| `wadMul`, `wadDiv` | `a` (wad), `b` (wad) | wad, half-up |
| `rayMul`, `rayDiv` | `a` (ray), `b` (ray) | ray, half-up |
| `rayMulFloor`, `rayMulCeil`, `rayDivFloor`, `rayDivCeil` | `a` (ray), `b` (ray) | ray, floor/ceil |
| `rayToWad` | `a` (ray) | wad, half-up |
| `wadToRay` | `a` (wad) | ray |

### `percentage_math.json`

`src/contracts/protocol/libraries/math/PercentageMath.sol`

| fn | inputs | outputs |
|---|---|---|
| `percentMul`, `percentMulFloor`, `percentMulCeil` | `value`, `percentage` (bps) | value, half-up/floor/ceil |
| `percentDiv`, `percentDivFloor`, `percentDivCeil` | `value`, `percentage` (bps) | value, half-up/floor/ceil |

### `math_utils.json`

`src/contracts/protocol/libraries/math/MathUtils.sol`

| fn | inputs | outputs |
|---|---|---|
| `calculateLinearInterest` | `rate` (ray, per year), `lastUpdateTimestamp` (s), `currentTimestamp` (s) | interest factor (ray) |
| `calculateCompoundedInterest` | `rate` (ray, per year), `lastUpdateTimestamp` (s), `currentTimestamp` (s) | interest factor (ray) |
| `mulDivCeil` | `a`, `b`, `c` | `ceil(a * b / c)` |

`calculateLinearInterest` reads `block.timestamp`; the harness warps to `currentTimestamp` first.
The 3-argument overload of `calculateCompoundedInterest` is called. `lastUpdateTimestamp` is a
`uint40` in Aave; all vectors fit.

### `interest_rate_strategy.json`

`src/contracts/misc/DefaultReserveInterestRateStrategyV2.sol`, `calculateInterestRates`

inputs (10):

| # | name | unit |
|---|---|---|
| 0 | `optimalUsageRatio` | bps (`InterestRateData`, uint16) |
| 1 | `baseVariableBorrowRate` | bps (uint32) |
| 2 | `variableRateSlope1` | bps (uint32) |
| 3 | `variableRateSlope2` | bps (uint32) |
| 4 | `unbacked` | token units |
| 5 | `liquidityAdded` | token units |
| 6 | `liquidityTaken` | token units |
| 7 | `totalDebt` | token units |
| 8 | `reserveFactor` | bps |
| 9 | `virtualUnderlyingBalance` | token units |

Inputs 0-3 are set with `setInterestRateParams` before the call (all vectors pass its
validation); 4-9 are the `CalculateInterestRatesParams` fields.

outputs (2): `liquidityRate` (ray), `variableBorrowRate` (ray).

### `liquidation.json`

`src/contracts/protocol/libraries/logic/LiquidationLogic.sol`,
`_calculateAvailableCollateralToLiquidate`

inputs (8):

| # | name | unit |
|---|---|---|
| 0 | `liquidationProtocolFee` | bps, set in the collateral `ReserveConfigurationMap` |
| 1 | `collateralAssetPrice` | base currency (8 decimals for USD oracles) |
| 2 | `collateralAssetUnit` | `10^decimals` |
| 3 | `debtAssetPrice` | base currency |
| 4 | `debtAssetUnit` | `10^decimals` |
| 5 | `debtToCover` | debt token units |
| 6 | `borrowerCollateralBalance` | collateral token units |
| 7 | `liquidationBonus` | bps (`10500` = 5% bonus) |

outputs (3): `collateralAmount` to the liquidator (collateral units, fee already removed),
`debtAmountNeeded` (debt units), `liquidationProtocolFee` amount (collateral units).

The close factor, the dust check, the health factor and TokenMath rounding need full Pool state;
they are covered by `pool_scenarios.json` below.

## `pool_scenarios.json`

Scenarios run on a full aave-v3-origin v3.7.0 testnet market: the Pool, PoolConfigurator,
AaveOracle, aTokens and variable debt tokens deployed by aave's own
`AaveV3BatchOrchestration.deployAaveV3` and listed by its `tests/mocks/AaveV3TestListing.sol`.
This is the same setup as `tests/utils/TestnetProcedures.sol`, without its
`detectFoundryLibrariesAndDelete()` check, which needs ffi (src/PoolRunner.sol). Each
scenario starts from that fresh market, so a replay starts from empty reserves.

Regenerate (from `contracts/`): `forge script script/GeneratePoolVectors.s.sol`.
`test/PoolScenarios.t.sol` replays the configs and actions from the file on a fresh market. Every
step's recorded object must match exactly.

Only the features the LenSym Rust model supports are used. There is no e-mode, isolation, caps,
flash loans, `receiveAToken` (always `false`) or on-behalf-of: every user acts for themselves.
Wallets are not modelled. Before each `supply`, `repay` and `liquidationCall`, the acting user's
underlying balance is set to 1e36, and every user has approved the Pool.

```json
{
  "source": "aave-dao/aave-v3-origin v3.7.0 Pool (testnet market)",
  "scenarios": [
    {"name": "...", "reserves": [{"symbol": "USDX", "config": ["6", "100000000", ...]}, ...], "steps": [
      {"timestamp": "1700000000", "action": "supply", "args": ["1", "2", "10000000000000000000"],
       "reverts": false, "error": "", "outputs": [],
       "reserves": [{...}, {...}, {...}], "users": [{..., "positions": [{...}, {...}, {...}]}, ...]}
    ]}
  ]
}
```

All integers are base-10 strings.

**Reserves.** The index is the Aave reserve id: `0` USDX (6 decimals), `1` WBTC (8), `2` WETH
(18). `config` is set before the first step:

| # | field | unit |
|---|---|---|
| 0 | `decimals` | fixed by the token |
| 1 | `price` | base currency, USD with 8 decimals |
| 2 | `ltv` | bps |
| 3 | `liquidationThreshold` | bps |
| 4 | `liquidationBonus` | bps, includes the 100% (`10500` = 5% bonus) |
| 5 | `reserveFactor` | bps |
| 6 | `liquidationProtocolFee` | bps of the bonus |
| 7 | `optimalUsageRatio` | bps |
| 8 | `baseVariableBorrowRate` | bps |
| 9 | `variableRateSlope1` | bps |
| 10 | `variableRateSlope2` | bps |

**Users.** Index `0` is the liquidity provider, `1` the borrower, `2` the liquidator.

**Steps** run in order. `timestamp` is the block time in seconds; time only moves between steps.
Interest accrues lazily, as in Aave, when a step touches a reserve.

| action | args | outputs |
|---|---|---|
| `supply` | user, reserve, amount | none |
| `withdraw` | user, reserve, amount (`2^256-1` = all) | amount withdrawn |
| `borrow` | user, reserve, amount (variable rate) | none |
| `repay` | user, reserve, amount (`2^256-1` = all debt) | amount repaid |
| `setPrice` | reserve, price | none |
| `liquidationCall` | liquidator, borrower, collateral reserve, debt reserve, `debtToCover` (`2^256-1` = max) | debt repaid, collateral received by the liquidator, protocol fee (collateral units) |

`reverts` is `true` when the Pool call reverted. `outputs` is then `[]` and `error` holds the
Aave error name, e.g. `MustNotLeaveDust`, `HealthFactorNotBelowThreshold`, `InvalidBurnAmount`.
The generator accepts only the 12 Pool errors from `Errors.sol` that the lensym-aave `Error` enum
has (`InvalidAmount`, `InvalidBurnAmount`, `NotEnoughAvailableUserBalance`, `NoDebtOfSelectedType`,
`LtvValidationFailed`, `HealthFactorLowerThanLiquidationThreshold`,
`CollateralCannotCoverNewBorrow`, `SelfLiquidation`, `HealthFactorNotBelowThreshold`,
`CollateralCannotBeLiquidated`, `SpecifiedCurrencyNotBorrowedByUser`, `MustNotLeaveDust`),
`Panic(0x11)`, `Panic(0x12)` and `EmptyRevert`; anything else aborts it. The liquidation outputs come from the
`LiquidationCall` event and from the collateral aToken `Transfer` from the borrower to the
treasury.

After every step, including reverted ones, the Pool state is recorded:

- `reserves[r]`: `liquidityIndex`, `variableBorrowIndex` (ray, as stored), `currentLiquidityRate`,
  `currentVariableBorrowRate` (ray), `lastUpdateTimestamp`, `accruedToTreasury` (scaled),
  `virtualUnderlyingBalance`, `deficit`, `scaledATokenSupply`, `scaledDebtSupply`,
  `treasuryScaledAToken` (the treasury's scaled aToken balance, i.e. minted liquidation fees).
- `users[u]`: `getUserAccountData`, i.e. `totalCollateralBase`, `totalDebtBase`,
  `availableBorrowsBase` (base currency), `currentLiquidationThreshold`, `ltv` (bps),
  `healthFactor` (wad, `2^256-1` with no debt). `positions[r]` holds `scaledAToken`, `scaledDebt`
  and `collateral` (the user's use-as-collateral flag).

**Scenarios.**

| name | covers |
|---|---|
| `close_factor_hf_between_095_and_1` | HF in (0.95, 1), positions above $2000: capped at 50% of total debt; then HF back above 1 |
| `close_factor_hf_below_095` | HF < 0.95: whole reserve debt |
| `close_factor_debt_below_base_threshold` | HF > 0.95 but reserve debt < $2000: whole debt |
| `close_factor_collateral_below_base_threshold` | HF > 0.95 but reserve collateral < $2000: no cap, limited by collateral |
| `close_factor_reserve_debt_below_half_of_total` | HF > 0.95, reserve debt <= 50% of total: whole reserve debt |
| `health_factor_exactly_1` | HF == 1e18 is not liquidatable; one hour of interest later it is |
| `dust_revert_then_full_cover` | `MustNotLeaveDust`, then the whole-debt exemption |
| `dust_exempt_collateral_consumed` | all of one collateral seized with < $1000 debt left |
| `bad_debt_two_debt_reserves` | all collateral seized: remaining debt in two reserves becomes deficit |
| `same_asset_liquidation` | collateral and debt in the same reserve |
| `rounding_non_1_ray_indexes` | slope-2 rates, long warps, 1-wei repay (`InvalidBurnAmount`), 1-wei borrow/supply/withdraw, repay and withdraw of everything |
| `protocol_fee_full_seizure_non_1_index` | protocol fee on a full seizure with a grown liquidity index |
| `protocol_fee_cap_full_seizure` | ceil-rounded scaled fee exceeds the remaining balance: fee capped (1 wei lower) |
| `partial_cover_custom_bonus_and_fee` | explicit `debtToCover`, 8% bonus with no fee, 100% fee on another reserve |
| `validation_reverts` | `InvalidAmount`, `LtvValidationFailed`, `NoDebtOfSelectedType`, `CollateralCannotCoverNewBorrow`, `NotEnoughAvailableUserBalance`, `HealthFactorLowerThanLiquidationThreshold`, `HealthFactorNotBelowThreshold`, `SelfLiquidation`, `CollateralCannotBeLiquidated`, `SpecifiedCurrencyNotBorrowedByUser` |
| `close_factor_hf_exactly_095` | HF exactly 0.95e18 (`CLOSE_FACTOR_HF_THRESHOLD` is exclusive): whole reserve debt. All reserves have a 1% base rate, so the T0 rate sync is visible |
| `close_factor_collateral_exactly_2000` | reserve collateral exactly $2000 (threshold inclusive): 50% cap applies, which leaves dust: `MustNotLeaveDust` |
| `close_factor_reserve_debt_exactly_half` | reserve debt base exactly 50% of total debt (cap only when strictly above): whole reserve debt |
| `close_factor_debt_base_ceil_at_2000` | reserve debt base reaches $2000 only through `mulDivCeil` rounding: 50% cap applies |
| `borrow_ltv_cover_ceil_rounding` | `percentDivCeil` in the borrow collateral check: 1 base unit short reverts `CollateralCannotCoverNewBorrow`, 1 base unit inside the LTV passes |

All steps of the last five scenarios run at T0, so indexes stay at 1 ray and every boundary is exact.
