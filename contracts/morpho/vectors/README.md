# Morpho Blue parity vectors

Test vectors produced by the real Solidity libraries of
[morpho-org/morpho-blue](https://github.com/morpho-org/morpho-blue) at commit
`e9df9fba6288dec1323ad10d57e915f9089098ec` (pinned as the `lib/morpho-blue` submodule). Every file
used here is MIT (see "Licence" below). Any port of the protocol maths must reproduce every case
here with exact integer equality.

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

## Licence

`contracts/morpho/` is GPL-2.0-or-later (see [`../LICENSE`](../LICENSE)), because later items build
on `Morpho.sol`, which is GPL-2.0-or-later. The harness, generator, test and these vectors use only
these MIT files of morpho-blue (Morpho Labs, see its `LICENSE-MIT`): `src/libraries/MathLib.sol`,
`SharesMathLib.sol`, `UtilsLib.sol`, `ErrorsLib.sol`, `src/interfaces/IMorpho.sol`, `IIrm.sol`, and
`src/periphery/adaptive-curve-irm/libraries/AdaptiveCurveIrmLib.sol`, `ExpLib.sol`, `MathLib.sol`,
`UtilsLib.sol`, `ConstantsLib.sol`, `interfaces/IAdaptiveCurveIrm.sol`. forge-std (MIT OR
Apache-2.0) comes from morpho-blue's own submodule. The GPL-3.0 and AGPL-3.0 files of morpho-blue
are not used.
