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

Every file has the same shape:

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

Not covered yet: the close factor, the dust (`MIN_LEFTOVER_BASE`) check and the health factor,
which live inline in `executeLiquidationCall` / `GenericLogic.calculateUserAccountData` and need
full Pool state.
