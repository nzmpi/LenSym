# Bundled scenarios

Each file is a `lensym.v1.Scenario` in canonical ProtoJSON (`proto/lensym/v1/scenario.proto`).
The three Aave scenarios share one market and the same stress: **WETH falls 40% from 6 h to 7 h 50 min**,
in 12 steps of ~4.2% every 10 min, so their results compare directly. They differ only in
how the price reaches the chain, and so in when liquidators can act and how much bad debt
remains.

| File | Stress |
|---|---|
| `price-crash.json` | The oracle follows within its 12 s latency; liquidators act during the fall. |
| `delayed-oracle.json` | Every oracle update (both assets) takes 30 min to reach the chain. While the chain price lags a falling market, seized collateral is worth less than the debt repaid, so liquidations wait until the fall ends. |
| `bridge-outage.json` | The WETH oracle crosses a bridge (20 min delay, no drops) that is halted from 5 h to 11 h. Updates sent between about 4 h 40 min and 5 h arrive at 11 h; updates sent during the halt, the whole fall included, arrive at 11 h 20 min. |

`morpho-price-crash.json` is the same stress on a Morpho Blue market (below).

## Sourced values (Aave scenarios)

Both reserves use the Aave v3.7.0 testnet market listing in the pinned submodule
`contracts/lib/aave-v3-origin` (commit `cff15de6d1271b0c800fc001f4aea4c263e8a597`).

| Value | Scenario field | Source |
|---|---|---|
| LTV 82.5%, liquidation threshold 86%, reserve factor 10%, liquidation protocol fee 10% (WETH and USDX) | `ltvBps` 8250, `liquidationThresholdBps` 8600, `reserveFactorBps` 1000, `liquidationProtocolFeeBps` 1000 | `tests/mocks/AaveV3TestListing.sol` L72-87 (USDX), L116-131 (WETH) |
| Liquidation bonus 5% | `liquidationBonusBps` 10500 | same lines (`liqBonus: 5_00`); the config engine stores `100_00 + liqBonus`: `src/contracts/extensions/v3-config-engine/libraries/CollateralEngine.sol` L77 |
| Rate strategy: optimal usage 45%, base 0%, slope1 4%, slope2 60% | `rateStrategy` | `tests/mocks/AaveV3TestListing.sol` L65-70 |
| USDX 6 decimals | `decimals` | `tests/mocks/AaveV3TestListing.sol` L41 |
| WETH 18 decimals | `decimals` | `src/contracts/dependencies/weth/WETH9.sol` L21 |

## Illustrative values

The following values are not sourced. They were chosen to make the stress visible, not to describe a real market:

- The fall: 12 shocks with multiplier 0.958324528627147962 (0.6^(1/12), so the product is 0.6 to within 1e-17), at 6 h, 6 h 10 min, ..., 7 h 50 min.
- Prices: WETH starts at $3000, USDX at $1. Ticks every 12 s. GBM with zero drift; volatility 60%/yr for WETH and 1%/yr for USDX. No jumps.
- Market depth: $5M for WETH, $50M for USDX.
- Oracle: 1 h heartbeat; deviation threshold 0.5% for WETH and 0.1% for USDX; 12 s latency (30 min in `delayed-oracle`).
- Bridge (`bridge-outage` only): its delay, drop probability and halt window.
- Positions: one lender supplies 5M USDX. Five borrowers each post 100 WETH and borrow 245k, 234k, 215k, 184k and 129k USDX, which puts their starting health factors at about 1.05, 1.10, 1.20, 1.40 and 2.00.
- Liquidators: `fast-bot` reacts in 12 s and holds 10k USDX; `slow-bot` reacts in 60 s and holds 2M USDX. Gas is $5 for both.
- Horizon 24 h, with a snapshot every 5 min.

## `morpho-price-crash.json`

The `price-crash` stress (same prices, fall, oracle, positions and liquidators, so metrics compare) on one WETH/USDX Morpho Blue market, `weth-usdx-86`, in place of the Aave reserves. The five borrowers' debts are the same, so their health factors against the 86% LLTV are about 1.05 ... 2.00.

Sourced (Morpho Blue pinned at `main` `e9df9fba6288dec1323ad10d57e915f9089098ec`, submodule `contracts/morpho/lib/morpho-blue`):

| Value | Scenario field | Source |
|---|---|---|
| AdaptiveCurveIrm: target utilisation 90%, rate at target starts at 4%/year | `irm` `MORPHO_IRM_ADAPTIVE_CURVE` | Constants L20, L24, as cited in `engine/crates/lensym-morpho/src/adaptive_curve_irm.rs` |
| Fee cap `MAX_FEE` 25% (the scenario's fee must stay below it) | `fee` | Constants L5, as cited in `engine/crates/lensym-morpho/src/morpho.rs` |
| Liquidation incentive factor min(1.15, 1/(1 - 0.3(1 - lltv))): 1.0638 at 86% | none (computed by the engine) | Constants L11 (cursor 0.3), L14 (max 1.15), as cited in `engine/crates/lensym-morpho/src/morpho.rs` |
| USDX 6 decimals, WETH 18 decimals | `decimals` | as for the Aave scenarios |

The submodule is not checked out in the working tree, so the line numbers are the engine's citations, not re-read here.

Illustrative (not verified against a real market):

- LLTV 86%. It is a value Morpho governance has enabled on mainnet as far as the authors know, but this was not checked against the chain; the engine does not check it either. A real market needs an enabled LLTV.
- Fee 0 (no protocol fee). Real markets may set up to 25%.
- WETH/USDX is not a real market; USDX is a stand-in loan token. The oracle is the scenario's own price oracle, not a Morpho oracle contract.
- The lender supplies 5M USDX to the market; each borrower posts 100 WETH as collateral.
- Everything the other scenarios list as illustrative (prices, volatility, depth, oracle, liquidators, gas, horizon, snapshots).
