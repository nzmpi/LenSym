// SPDX-License-Identifier: BUSL-1.1
pragma solidity 0.8.27;

import {IERC20Metadata} from "openzeppelin-contracts/contracts/token/ERC20/extensions/IERC20Metadata.sol";
import {PoolRunner} from "../src/PoolRunner.sol";

/// @notice Writes vectors/pool_scenarios.json from a full aave-v3-origin v3.7.0 testnet Pool.
/// Run from contracts/: `forge script script/GeneratePoolVectors.s.sol`.
contract GeneratePoolVectors is PoolRunner {
    string private constant PATH = "vectors/pool_scenarios.json";
    uint256 private constant MAX = type(uint256).max;
    uint256 private constant DAY = 1 days;
    // users
    uint256 private constant LP = 0;
    uint256 private constant BORROWER = 1;
    uint256 private constant LIQUIDATOR = 2;
    // reserves (Aave reserve ids)
    uint256 private constant USDX = 0;
    uint256 private constant WBTC = 1;
    uint256 private constant WETH = 2;
    uint256 private constant SCENARIOS = 20;

    string private name;
    uint256[][] private cfg;
    Step[] private steps;
    uint256 private written;

    function run() external {
        _deployMarket();
        vm.writeFile(PATH, '{\n  "source": "aave-dao/aave-v3-origin v3.7.0 Pool (testnet market)",\n  "scenarios": [\n');

        _begin("close_factor_hf_between_095_and_1");
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 10e18);
        _s(T0, "borrow", BORROWER, USDX, 16_000e6);
        _s(T0 + 30 * DAY, "setPrice", WETH, 1850e8);
        _liq(T0 + 30 * DAY, WETH, USDX, MAX); // capped at 50% of total debt
        _liq(T0 + 31 * DAY, WETH, USDX, MAX);
        _end();

        _begin("close_factor_hf_below_095");
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 10e18);
        _s(T0, "borrow", BORROWER, USDX, 16_000e6);
        _s(T0 + 30 * DAY, "setPrice", WETH, 1700e8);
        _liq(T0 + 30 * DAY, WETH, USDX, MAX); // whole reserve debt
        _end();

        _begin("close_factor_debt_below_base_threshold");
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 1.1e18);
        _s(T0, "borrow", BORROWER, USDX, 1800e6);
        _s(T0 + DAY, "setPrice", WETH, 1900e8);
        _liq(T0 + DAY, WETH, USDX, MAX); // HF > 0.95 but debt < $2000: whole debt
        _end();

        _begin("close_factor_collateral_below_base_threshold");
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 0.95e18);
        _s(T0, "supply", BORROWER, WBTC, 0.07e8);
        _s(T0, "borrow", BORROWER, USDX, 3000e6);
        _s(T0 + DAY, "setPrice", WBTC, 21_500e8);
        _liq(T0 + DAY, WETH, USDX, MAX); // WETH collateral < $2000: no 50% cap (would be 1500 USDX), limited by collateral
        _end();

        _begin("close_factor_reserve_debt_below_half_of_total");
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WBTC, 1.5e8);
        _s(T0, "borrow", BORROWER, USDX, 18_000e6);
        _s(T0, "borrow", BORROWER, WETH, 7e18);
        _s(T0 + 10 * DAY, "setPrice", WBTC, 24_500e8);
        _liq(T0 + 10 * DAY, WBTC, WETH, MAX); // WETH debt <= 50% of total debt: whole reserve debt
        _liq(T0 + 10 * DAY, WBTC, USDX, MAX);
        _end();

        _begin("health_factor_exactly_1");
        _set(WETH, 2, 8600); // ltv = liquidation threshold
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 5e18);
        _s(T0, "borrow", BORROWER, USDX, 8600e6);
        _liq(T0, WETH, USDX, MAX); // HF == 1: not liquidatable
        _liq(T0 + 3600, WETH, USDX, MAX); // interest pushes HF just below 1
        _end();

        _begin("dust_revert_then_full_cover");
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 1.5e18);
        _s(T0, "borrow", BORROWER, USDX, 2400e6);
        _s(T0 + DAY, "setPrice", WETH, 1700e8);
        _liq(T0 + DAY, WETH, USDX, 2000e6); // leaves < $1000 debt and collateral: MustNotLeaveDust
        _liq(T0 + DAY, WETH, USDX, MAX); // whole debt: exempt
        _end();

        _begin("dust_exempt_collateral_consumed");
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WBTC, 0.04e8);
        _s(T0, "supply", BORROWER, WETH, 0.25e18);
        _s(T0, "borrow", BORROWER, USDX, 1300e6);
        _s(T0 + DAY, "setPrice", WBTC, 25_000e8);
        _liq(T0 + DAY, WBTC, USDX, MAX); // all WBTC seized, < $1000 debt left: exempt
        _end();

        _begin("bad_debt_two_debt_reserves");
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 1e18);
        _s(T0, "borrow", BORROWER, USDX, 1000e6);
        _s(T0, "borrow", BORROWER, WBTC, 0.02e8);
        _s(T0 + 5 * DAY, "setPrice", WETH, 1000e8);
        _liq(T0 + 5 * DAY, WETH, USDX, MAX); // all collateral seized: remaining USDX and WBTC debt -> deficit
        _end();

        _begin("same_asset_liquidation");
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 1e18);
        _s(T0, "supply", BORROWER, WBTC, 0.1e8);
        _s(T0, "borrow", BORROWER, WETH, 1.5e18);
        _s(T0 + 20 * DAY, "setPrice", WBTC, 10_000e8);
        _liq(T0 + 20 * DAY, WETH, WETH, MAX);
        _end();

        _begin("rounding_non_1_ray_indexes");
        _s(T0, "supply", LP, USDX, 10_000e6);
        _s(T0, "supply", BORROWER, WETH, 10e18 + 123_456_789);
        _s(T0, "borrow", BORROWER, USDX, 9000_123_457); // 90% utilisation: above the kink
        _s(T0 + 365 * DAY, "repay", BORROWER, USDX, 1);
        _s(T0 + 365 * DAY + 1, "repay", BORROWER, USDX, 3333_333_333);
        _s(T0 + 400 * DAY, "borrow", BORROWER, USDX, 1);
        _s(T0 + 400 * DAY, "supply", LP, USDX, 7); // at a ~1.5 ray index: floor-rounded mint
        _s(T0 + 455 * DAY, "withdraw", LP, USDX, 1); // ceil-rounded burn (a floor would burn 0)
        _s(T0 + 455 * DAY, "supply", LP, USDX, 777_777);
        _s(T0 + 500 * DAY, "repay", BORROWER, USDX, MAX);
        _s(T0 + 500 * DAY, "withdraw", BORROWER, WETH, MAX);
        _s(T0 + 501 * DAY, "withdraw", LP, USDX, MAX);
        _end();

        _begin("protocol_fee_full_seizure_non_1_index");
        _liquidity(T0);
        _s(T0, "borrow", LP, WETH, 500e18); // WETH utilisation, so its liquidity index grows
        _s(T0, "supply", BORROWER, WETH, 1e18 + 7);
        _s(T0, "borrow", BORROWER, USDX, 1600e6);
        _s(T0 + 200 * DAY, "setPrice", WETH, 1500e8);
        _liq(T0 + 200 * DAY, WETH, USDX, MAX);
        _end();

        _begin("protocol_fee_cap_full_seizure");
        _liquidity(T0);
        _s(T0, "borrow", LP, WETH, 700e18);
        _s(T0, "supply", BORROWER, WETH, 3e18 + 333_333_333_333);
        _s(T0, "borrow", BORROWER, USDX, 4900e6);
        _s(T0 + 333 * DAY, "setPrice", WETH, 1234_56789012);
        _liq(T0 + 333 * DAY, WETH, USDX, MAX); // ceil-rounded scaled fee exceeds the balance: fee capped
        _end();

        _begin("partial_cover_custom_bonus_and_fee");
        _set(WETH, 4, 10_800); // 8% bonus
        _set(WETH, 6, 0); // no protocol fee
        _set(WBTC, 6, 10_000); // whole bonus to the treasury
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 10e18);
        _s(T0, "supply", BORROWER, WBTC, 0.2e8);
        _s(T0, "borrow", BORROWER, USDX, 20_000e6);
        _s(T0 + 2 * DAY, "setPrice", WETH, 1600e8);
        _liq(T0 + 2 * DAY, WETH, USDX, 1000e6);
        _liq(T0 + 2 * DAY, WBTC, USDX, 2000e6);
        _liq(T0 + 3 * DAY, WETH, USDX, 5000e6);
        _end();

        _begin("validation_reverts");
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 0); // InvalidAmount
        _s(T0, "borrow", BORROWER, USDX, 100e6); // no collateral
        _s(T0, "repay", BORROWER, USDX, 100e6); // no debt
        _s(T0, "supply", BORROWER, WETH, 1e18);
        _s(T0, "borrow", BORROWER, USDX, 1700e6); // above LTV
        _s(T0, "borrow", BORROWER, USDX, 1500e6);
        _s(T0, "withdraw", BORROWER, WETH, 2e18); // more than supplied
        _s(T0, "withdraw", BORROWER, WETH, 0.5e18); // would drop HF below 1
        _liq(T0, WETH, USDX, MAX); // healthy
        _s(T0 + DAY, "setPrice", WETH, 1600e8);
        _s(T0 + DAY, "liquidationCall", BORROWER, BORROWER, WETH, USDX, MAX); // self-liquidation
        _liq(T0 + DAY, WBTC, USDX, MAX); // no WBTC collateral
        _liq(T0 + DAY, WETH, WBTC, MAX); // no WBTC debt
        _s(T0 + DAY, "repay", BORROWER, USDX, MAX);
        _end();

        // ---- exact boundaries. All steps run at T0, so indexes stay 1 ray and every amount is exact.

        _begin("close_factor_hf_exactly_095");
        for (uint256 r; r < 3; r++) {
            _set(r, 8, 100); // 1% base rate: the T0 rate sync gives every reserve a non-zero borrow rate
        }
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 4.75e18);
        _s(T0, "setPrice", WETH, 2200e8);
        _s(T0, "borrow", BORROWER, USDX, 8600e6);
        _s(T0, "setPrice", WETH, 2000e8); // $9500 * 86% / $8600: HF == 0.95e18
        _liq(T0, WETH, USDX, MAX); // HF <= 0.95: whole reserve debt, no 50% cap
        _end();

        _begin("close_factor_collateral_exactly_2000");
        _set(WBTC, 1, 30_000e8);
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 1e18);
        _s(T0, "supply", BORROWER, WBTC, 0.1e8);
        _s(T0, "borrow", BORROWER, USDX, 3500e6);
        _s(T0, "setPrice", WBTC, 20_000e8); // WETH collateral exactly $2000, HF 0.98
        _liq(T0, WETH, USDX, MAX); // collateral >= $2000: capped at 1750 USDX, which leaves < $1000 WETH: MustNotLeaveDust (uncapped: all WETH seized, exempt)
        _end();

        _begin("close_factor_reserve_debt_exactly_half");
        _set(WBTC, 1, 30_000e8);
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WBTC, 0.17e8);
        _s(T0, "borrow", BORROWER, WETH, 1_000_000_000_499_999_999); // debt base ceil($2000.000001)
        _s(T0, "borrow", BORROWER, USDX, 2000_000_001); // debt base $2000.000001
        _s(T0, "setPrice", WBTC, 27_000e8); // HF 0.987
        _liq(T0, WBTC, WETH, MAX); // reserve debt == 50% of total: whole reserve debt (the cap would be 1 wei more)
        _end();

        _begin("close_factor_debt_base_ceil_at_2000");
        _set(WBTC, 1, 30_000e8);
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WBTC, 0.085e8);
        _s(T0, "borrow", BORROWER, WETH, 1e18 - 1); // debt base: ceil = $2000, floor = $1999.99999999
        _s(T0, "setPrice", WBTC, 27_000e8); // HF 0.987
        _liq(T0, WBTC, WETH, MAX); // ceil-rounded debt >= $2000: capped at 0.5 WETH
        _end();

        _begin("borrow_ltv_cover_ceil_rounding");
        _liquidity(T0);
        _s(T0, "supply", BORROWER, WETH, 5e18 + 5e6); // collateral base 1000000000001
        _s(T0, "borrow", BORROWER, WETH, 4.125e18 + 5e6); // percentDivCeil(825000000001, 8250) = 1000000000002: reverts
        _s(T0, "borrow", BORROWER, WETH, 4.125e18); // 1 base unit inside the LTV: passes
        _end();

        require(written == SCENARIOS, "GeneratePoolVectors: update SCENARIOS");
        vm.writeLine(PATH, "  ]\n}");
    }

    // ---------------------------------------------------------------- scenario building

    /// Starts a scenario with the testnet listing's reserve params (AaveV3TestListing) and prices
    /// $1 / $27000 / $2000. Row layout as in vectors/README.md.
    function _begin(string memory n) private {
        name = n;
        delete cfg;
        delete steps;
        uint256[3] memory decimals = [uint256(6), 8, 18];
        uint256[3] memory prices = [uint256(1e8), 27_000e8, 2000e8];
        for (uint256 r; r < 3; r++) {
            uint256[] memory c = new uint256[](11);
            (c[0], c[1], c[2], c[3], c[4], c[5]) = (decimals[r], prices[r], 8250, 8600, 10_500, 1000);
            (c[6], c[7], c[8], c[9], c[10]) = (1000, 4500, 0, 400, 6000);
            cfg.push(c);
        }
    }

    function _set(uint256 reserve, uint256 field, uint256 value) private {
        cfg[reserve][field] = value;
    }

    function _liquidity(uint256 t) private {
        _s(t, "supply", LP, USDX, 1_000_000e6);
        _s(t, "supply", LP, WBTC, 100e8);
        _s(t, "supply", LP, WETH, 1000e18);
    }

    function _liq(uint256 t, uint256 collateral, uint256 debt, uint256 debtToCover) private {
        _s(t, "liquidationCall", LIQUIDATOR, BORROWER, collateral, debt, debtToCover);
    }

    function _s(uint256 t, string memory action, uint256 a, uint256 b) private {
        uint256[] memory x = new uint256[](2);
        (x[0], x[1]) = (a, b);
        steps.push(Step({timestamp: t, action: action, args: x}));
    }

    function _s(uint256 t, string memory action, uint256 a, uint256 b, uint256 c) private {
        uint256[] memory x = new uint256[](3);
        (x[0], x[1], x[2]) = (a, b, c);
        steps.push(Step({timestamp: t, action: action, args: x}));
    }

    function _s(uint256 t, string memory action, uint256 a, uint256 b, uint256 c, uint256 d, uint256 e) private {
        uint256[] memory x = new uint256[](5);
        (x[0], x[1], x[2], x[3], x[4]) = (a, b, c, d, e);
        steps.push(Step({timestamp: t, action: action, args: x}));
    }

    /// Runs the scenario on a fresh market and appends it to the file, one step per line.
    function _end() private {
        // _startScenario reverts to the post-deploy snapshot, which also wipes this contract's
        // storage, so take everything needed into memory first.
        (string memory n, uint256[][] memory config, Step[] memory ss, uint256 w) = (name, cfg, steps, written);
        _startScenario(config);
        string memory reserves = "[";
        for (uint256 r; r < config.length; r++) {
            uint256[] memory c = config[r];
            reserves = string.concat(
                reserves,
                r == 0 ? '{"symbol": "' : ', {"symbol": "',
                IERC20Metadata(assets[r]).symbol(),
                '", "config": ',
                _strs(c),
                "}"
            );
        }
        vm.writeLine(PATH, string.concat('    {"name": "', n, '", "reserves": ', reserves, '], "steps": ['));
        for (uint256 i; i < ss.length; i++) {
            string memory line = string.concat("      ", _runStep(ss[i]));
            vm.writeLine(PATH, i + 1 == ss.length ? line : string.concat(line, ","));
        }
        written = w + 1;
        vm.writeLine(PATH, written == SCENARIOS ? "    ]}" : "    ]},");
    }
}
