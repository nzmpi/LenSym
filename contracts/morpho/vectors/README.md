# Morpho Blue parity vectors

Test vectors produced by the real Solidity libraries of
[morpho-org/morpho-blue](https://github.com/morpho-org/morpho-blue) at commit
`e9df9fba6288dec1323ad10d57e915f9089098ec` (pinned as the `lib/morpho-blue` submodule): the
pure-function files below, and the market scenarios run on the real `Morpho` contract (see
"Licence" below). Any port of the protocol maths must reproduce every case here with exact integer
equality.

Regenerate (from `contracts/morpho/`): `forge script script/GenerateVectors.s.sol`. The run is
deterministic (fixed grids, bisected overflow and clamp edges, plus a keccak-seeded pseudo-random
set), and CI fails if a fresh run differs from the committed files. `forge test` replays the files
against the libraries.

## Format

Same shape as `contracts/vectors/`:

```json
{
  "source": "morpho-org/morpho-blue e9df9fba6288dec1323ad10d57e915f9089098ec <path of the Morpho file>",
  "count": 2,
  "cases": [
    {"fn": "wMulDown", "inputs": ["3", "500000000000000000"], "outputs": ["1"], "reverts": false},
    {"fn": "wExp", "inputs": ["-1000000000000000000"], "outputs": ["370113253479550356"], "reverts": false}
  ]
}
```

- `fn`: the Morpho function name.
- `inputs`, `outputs`: base-10 strings (no floats, no hex), in the order listed below for that
  `fn`. They are unsigned 256-bit integers, except for the **signed** functions `_curve`,
  `_newRateAtTarget`, `_borrowRate` and `wExp`, where every input and output is an `int256`
  (a leading `-` for negatives).
- `reverts`: `true` when the Morpho call reverted (Panic `0x11` over/underflow or `0x12` division
  by zero; the generator aborts on any other revert); `outputs` is then `[]`.
- `count`: number of entries in `cases`.

Units: wad = 1e18. Rates are per second, in wad.

## Files

All functions are `internal` and are called directly from the harness `src/MorphoHarness.sol`.

### `math_lib.json`

`src/libraries/MathLib.sol`

| fn | inputs | outputs |
|---|---|---|
| `mulDivDown`, `mulDivUp` | `x`, `y`, `d` | `x * y / d`, floor/ceil |
| `wMulDown` | `x`, `y` (wad) | floor |
| `wDivDown`, `wDivUp` | `x`, `y` (wad) | floor/ceil |
| `wTaylorCompounded` | `x` (rate per second, wad), `n` (seconds) | `e^(x*n) - 1`, first three Taylor terms (wad) |

### `shares_math_lib.json`

`src/libraries/SharesMathLib.sol` (`VIRTUAL_SHARES` = 1e6, `VIRTUAL_ASSETS` = 1)

| fn | inputs | outputs |
|---|---|---|
| `toSharesDown`, `toSharesUp` | `assets`, `totalAssets`, `totalShares` | shares, floor/ceil |
| `toAssetsDown`, `toAssetsUp` | `shares`, `totalAssets`, `totalShares` | assets, floor/ceil |

Inputs are `uint256`, as in the library; Morpho stores the totals as `uint128`.

### `adaptive_curve_irm_lib.json`

`src/periphery/adaptive-curve-irm/libraries/AdaptiveCurveIrmLib.sol`. Its `_curve`,
`_newRateAtTarget` and `_borrowRate` are the same code as the `private` functions of
`AdaptiveCurveIrm.sol`, with the IRM's fixed constants from `libraries/ConstantsLib.sol`
(target utilisation 90%, curve steepness 4, adjustment speed 50/year, initial rate at target 4%/year,
rate at target clamped to 0.1%-200%/year).

| fn | inputs | outputs |
|---|---|---|
| `_curve` | `rateAtTarget`, `err` (wad, -1e18..1e18 in use) | rate |
| `_newRateAtTarget` | `startRateAtTarget`, `linearAdaptation` (wad) | rate at target, clamped |
| `_borrowRate` | `startRateAtTarget`, `totalSupplyAssets`, `totalBorrowAssets`, `lastUpdate` (s), `timestamp` (s) | `avgRate`, `endRateAtTarget` |

`_borrowRate` reads `startRateAtTarget` from the IRM's `rateAtTarget(id)` (`0` = first
interaction) and `block.timestamp`: the harness is that IRM, returns the given value, and warps to
`timestamp` first. The other `Market` fields are unused and left at zero.

### `exp_lib.json`

`src/periphery/adaptive-curve-irm/libraries/ExpLib.sol`

| fn | inputs | outputs |
|---|---|---|
| `wExp` | `x` (wad) | `e^x` (wad): `0` below `ln(1e-18)`, clipped at `WEXP_UPPER_BOUND` |

## Market scenarios: `market_scenarios.json`

Regenerate: `forge script script/GenerateScenarios.s.sol`. Each scenario deploys a fresh real
`Morpho` (`src/Morpho.sol`) and `AdaptiveCurveIrm` (`src/periphery/adaptive-curve-irm/AdaptiveCurveIrm.sol`,
fixed constants as above), with morpho-blue's `test/mocks/ERC20Mock.sol` tokens and
`test/mocks/OracleMock.sol` oracles, runs its steps, and records the state after every step.
`forge test` (`test/Scenarios.t.sol`) replays the file from its inputs alone (the setup and each
step's `action`, `sender`, `args`) and checks that every recorded value comes out the same.

```json
{
  "source": "morpho-org/morpho-blue e9df9fba6288dec1323ad10d57e915f9089098ec src/Morpho.sol, ...",
  "count": 5,
  "scenarios": [
    {
      "name": "two_markets_same_tokens",
      "start": "1700000000",
      "feeRecipient": "feeRecipient",
      "accounts": ["alice", "bob", "borrower", "liquidator", "feeRecipient"],
      "tokens": ["loan", "coll"],
      "oracles": [{"name": "oracle", "price": "1000000000000000000000000000000000000"}],
      "markets": [{"name": "m86", "loanToken": "loan", "collateralToken": "coll", "oracle": "oracle", "irm": "adaptiveCurve", "lltv": "860000000000000000"}],
      "balances": [{"account": "liquidator", "token": "loan", "amount": "150000000000000000000"}],
      "steps": [
        {"name": "borrow-86", "action": "borrow", "sender": "borrower", "args": ["m86", "700000000000000000000", "0", "borrower", "borrower"],
         "returns": ["700000000000000000000", "700000000000000000000000000"], "revert": "",
         "state": {"timestamp": "1700000000",
                   "markets": [{"market": "m86", "totalSupplyAssets": "...", "totalSupplyShares": "...", "totalBorrowAssets": "...", "totalBorrowShares": "...", "lastUpdate": "...", "fee": "...", "rateAtTarget": "..."}],
                   "positions": [{"market": "m86", "account": "alice", "supplyShares": "...", "borrowShares": "...", "collateral": "..."}],
                   "balances": [{"account": "alice", "token": "loan", "amount": "..."}]}}
      ]
    }
  ]
}
```

All numbers are base-10 strings. Accounts, tokens, oracles and markets are referred to by name;
no address or market id is recorded (the market id is `keccak256` of the params' addresses, which
are not part of the model). Markets are isolated even when, as in `two_markets_same_tokens`, they
share loan token, collateral token and oracle: key them by name.

### Setup (before step 0, not recorded as steps)

1. `block.timestamp = start`. The account `owner` deploys Morpho, enables the IRMs
   `adaptiveCurve` and `none` (`irm = address(0)`, no interest is ever accrued), every `lltv` used
   by `markets`, and sets `feeRecipient`.
2. Each oracle's price is set (`price` is scaled by `ORACLE_PRICE_SCALE` = 1e36).
3. Each `balances` entry sets that account's token balance (all others are 0). Every account in
   `accounts` approves Morpho for every token without limit.

Markets are not created in the setup: `createMarket` is a step.

`createMarket` sets `lastUpdate = timestamp` and, for `adaptiveCurve`, calls the IRM once with 0
elapsed, setting `rateAtTarget` to 4%/year (1268391679). Amounts are raw token units (the mocks have
no decimals); `price` is loan units per collateral unit times 1e36.

### Steps

`sender` is the account that calls Morpho. `args` by `action` (account/market/oracle args are
names; the empty `data` callback argument is never used):

| action | args | returns |
|---|---|---|
| `createMarket` | `market` | `[]` |
| `supply` | `market`, `assets`, `shares`, `onBehalf` | `assets`, `shares` |
| `withdraw` | `market`, `assets`, `shares`, `onBehalf`, `receiver` | `assets`, `shares` |
| `borrow` | `market`, `assets`, `shares`, `onBehalf`, `receiver` | `assets`, `shares` |
| `repay` | `market`, `assets`, `shares`, `onBehalf` | `assets`, `shares` |
| `supplyCollateral` | `market`, `assets`, `onBehalf` | `[]` |
| `withdrawCollateral` | `market`, `assets`, `onBehalf`, `receiver` | `[]` |
| `liquidate` | `market`, `borrower`, `seizedAssets`, `repaidShares` | `seizedAssets`, `repaidAssets` |
| `setFee` | `market`, `fee` (wad; sender `owner`, except one `NOT_OWNER` case) | `[]` |
| `accrueInterest` | `market` | `[]` |
| `setPrice` | `oracle`, `price` (sender `""`, not a Morpho call) | `[]` |
| `warp` | `seconds` added to `block.timestamp` (sender `""`) | `[]` |

- `revert`: `""` on success; otherwise the revert string: an `ErrorsLib` message (e.g.
  `"insufficient liquidity"`, `"position is healthy"`, `"transferFrom reverted"` when the
  ERC20Mock transfer fails), or `"Panic(<code in decimal>)"` (`"Panic(17)"` = arithmetic
  over/underflow). On a revert `returns` is `[]` and the state is unchanged.

  The messages used, by `ErrorsLib` name (`src/libraries/ErrorsLib.sol`):

  | `revert` | `ErrorsLib` |
  |---|---|
  | `inconsistent input` | `INCONSISTENT_INPUT` |
  | `insufficient liquidity` | `INSUFFICIENT_LIQUIDITY` |
  | `insufficient collateral` | `INSUFFICIENT_COLLATERAL` |
  | `already set` | `ALREADY_SET` |
  | `max fee exceeded` | `MAX_FEE_EXCEEDED` |
  | `not owner` | `NOT_OWNER` |
  | `position is healthy` | `HEALTHY_POSITION` |
  | `transferFrom reverted` | `TRANSFER_FROM_REVERTED` |

- `state`, after the step: `timestamp`; for every market, the full `Market` struct plus the IRM's
  `rateAtTarget(id)` (an `int256`, `"0"` for an `irm: none` market and before `createMarket`);
  `Position` for every (market, account in `accounts`); the token balance of every
  (token, account in `accounts`, then `morpho`, the Morpho contract).

Accrual is lazy, as in Morpho: a `warp` changes only `timestamp`; interest accrues on the next
`accrueInterest`, `withdraw`, `borrow`, `repay`, `withdrawCollateral`, `liquidate`, `setFee` or
`supply` of that market (`supplyCollateral` does not accrue).

### Coverage

| Case | Scenario: step(s) |
|---|---|
| Health exactly at `maxBorrow == borrowed` | `health_boundary_no_irm`: `borrow-exactly-max` (`borrow-max-plus-one` reverts `insufficient collateral`, `liquidate-at-boundary-healthy` reverts `position is healthy`), then `set-price-first-unhealthy` (largest price at which it is unhealthy) |
| LIF capped at 1.15 (LLTV 38.5%) | `capped_lif_bad_debt`: `liquidate-capped-lif`, `liquidate-all-collateral-bad-debt` |
| LIF uncapped | `health_boundary_no_irm` (86%): `liquidate-repaid-shares-uncapped-lif`, `liquidate-seized-assets-uncapped-lif`; `two_markets_same_tokens` (62.5%, 86%); `rate_at_target_bounds` (94.5%) |
| Liquidation, `seizedAssets` mode | `liquidate-seized-assets-uncapped-lif`, `liquidate-capped-lif`, `liquidate-86-seized-assets` |
| Liquidation, `repaidShares` mode | `liquidate-repaid-shares-uncapped-lif`, `liquidate-625-repaid-shares` |
| Bad debt when collateral reaches 0 | `capped_lif_bad_debt`: `liquidate-all-collateral-bad-debt`; `rate_at_target_bounds`: `liquidate-all-collateral-bad-debt` (leaves `totalBorrowAssets` = 234730 with `totalBorrowShares` = 0, from the `toAssetsUp` rounding of the bad-debt shares; `warp-1-year-after-bad-debt` and `accrue-full-orphan-borrow` then accrue interest on those leftover assets) |
| Fee shares | `lifecycle_adaptive_irm`: `set-fee`, `accrue-fee-shares`, `repay-assets`, `fee-recipient-withdraws-shares` |
| `INSUFFICIENT_LIQUIDITY` | `lifecycle_adaptive_irm`: `borrow-insufficient-liquidity`, `withdraw-insufficient-liquidity` |
| `HEALTHY_POSITION` | `health_boundary_no_irm`: `liquidate-at-boundary-healthy`, `liquidate-after-warp-healthy`; `two_markets_same_tokens`: `liquidate-86-healthy` |
| Rate at target at its max / min | `rate_at_target_bounds`: `accrue-full-rate-at-max` (100% utilisation) / `accrue-idle-rate-at-min` (0%) |
| Long warps | `health_boundary_no_irm`: `warp-5-years` (no IRM: no interest); `rate_at_target_bounds`: `warp-10-years`, `accrue-full-after-10-years` |
| No IRM (`irm = address(0)`) | `health_boundary_no_irm` |
| Two markets, same tokens, different LLTVs; shared liquidator capital | `two_markets_same_tokens`: `liquidate-86-healthy` vs `liquidate-625-repaid-shares` at the same price; `liquidate-86-liquidator-out-of-capital` reverts `transferFrom reverted` |
| Other reverts | `inconsistent input`, `insufficient collateral`, `already set`, `max fee exceeded`, `not owner`, `Panic(17)` (`liquidate-more-than-debt`) |

The generator `require`s each case's property (LIF capped or not, `borrowed == maxBorrow`, rate at
target equal to its bound, bad debt cleared) and the expected revert of every step, so a
regeneration that stops covering a case fails.

## Licence

`contracts/morpho/` is GPL-2.0-or-later (see [`../LICENSE`](../LICENSE)). `src/ScenarioEngine.sol`,
`script/GenerateScenarios.s.sol`, `test/Scenarios.t.sol` and `market_scenarios.json` compile and run
morpho-blue's `src/Morpho.sol`, which is GPL-2.0-or-later. Every other morpho-blue file used is MIT
(Morpho Association, see its `LICENSE-MIT`): `src/libraries/MathLib.sol`, `SharesMathLib.sol`, `UtilsLib.sol`,
`ErrorsLib.sol`, `ConstantsLib.sol`, `EventsLib.sol`, `MarketParamsLib.sol`, `SafeTransferLib.sol`,
`src/interfaces/IMorpho.sol`, `IIrm.sol`, `IERC20.sol`, `IOracle.sol`, `IMorphoCallbacks.sol`,
`src/periphery/adaptive-curve-irm/AdaptiveCurveIrm.sol` and its `libraries/AdaptiveCurveIrmLib.sol`,
`ExpLib.sol`, `MathLib.sol`, `UtilsLib.sol`, `ConstantsLib.sol`, `ErrorsLib.sol`,
`interfaces/IAdaptiveCurveIrm.sol`, and the mocks `test/mocks/ERC20Mock.sol`, `OracleMock.sol`,
`interfaces/IERC20.sol` (each file's SPDX header checked at the pin). The pure-function harness,
generator and test use MIT files only. forge-std (MIT OR Apache-2.0) comes from morpho-blue's own
submodule. The GPL-3.0 and AGPL-3.0 files of morpho-blue are not used.
