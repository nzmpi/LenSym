// SPDX-License-Identifier: BUSL-1.1
pragma solidity 0.8.27;

import {Script} from "forge-std/Script.sol";
import {AaveHarness} from "../src/AaveHarness.sol";

/// @notice Writes vectors/*.json from the real aave-v3-origin v3.7.0 libraries.
/// Run from contracts/: `forge script script/GenerateVectors.s.sol`. Deterministic: fixed grids
/// plus a keccak-seeded pseudo-random set, so a rerun must not change the files.
contract GenerateVectors is Script {
    uint256 private constant MAX = type(uint256).max;
    uint256 private constant U128 = type(uint128).max;
    uint256 private constant WAD = 1e18;
    uint256 private constant RAY = 1e27;
    uint256 private constant PCT = 1e4;
    uint256 private constant YEAR = 365 days;
    uint256 private constant T0 = 1_700_000_000;

    AaveHarness private h;
    string[] private fns;
    uint256[][] private ins;
    uint256 private nonce;

    function run() external {
        h = new AaveHarness();
        _wadRay();
        _flush("wad_ray_math", "src/contracts/protocol/libraries/math/WadRayMath.sol");
        _percentage();
        _flush("percentage_math", "src/contracts/protocol/libraries/math/PercentageMath.sol");
        _mathUtils();
        _flush("math_utils", "src/contracts/protocol/libraries/math/MathUtils.sol");
        _rates();
        _flush("interest_rate_strategy", "src/contracts/misc/DefaultReserveInterestRateStrategyV2.sol");
        _liquidation();
        _flush("liquidation", "src/contracts/protocol/libraries/logic/LiquidationLogic.sol");
    }

    // ---------------------------------------------------------------- grids

    function _wadRay() private {
        uint256[] memory v = _list(
            [
                uint256(0),
                1,
                2,
                3,
                5e8 - 1,
                5e8,
                1e9,
                WAD / 2 - 1,
                WAD / 2,
                WAD / 2 + 1,
                WAD - 1,
                WAD,
                WAD + 1,
                2 * WAD,
                RAY / 2 - 1,
                RAY / 2,
                RAY / 2 + 1,
                RAY - 1,
                RAY,
                RAY + 1,
                2 * RAY,
                2 * RAY + 1,
                U128,
                MAX / RAY,
                MAX / WAD,
                MAX - 1,
                MAX
            ]
        );
        string[8] memory bin =
            ["wadMul", "wadDiv", "rayMul", "rayMulFloor", "rayMulCeil", "rayDiv", "rayDivFloor", "rayDivCeil"];
        uint256[6] memory bs = [uint256(1), 2, 3, WAD, RAY, 7e26 + 3];
        for (uint256 f; f < bin.length; f++) {
            _cross(bin[f], v);
            for (uint256 i; i < bs.length; i++) {
                uint256 a = _overflowEdge(bin[f], bs[i]);
                _add2(bin[f], a, bs[i]);
                if (a < MAX) _add2(bin[f], a + 1, bs[i]);
            }
            _random2(bin[f], 32);
        }
        string[2] memory un = ["rayToWad", "wadToRay"];
        for (uint256 f; f < un.length; f++) {
            for (uint256 i; i < v.length; i++) {
                _add1(un[f], v[i]);
            }
            _add1(un[f], 7e9 + 5e8 - 1); // just below the rayToWad half-up tie
            _add1(un[f], 7e9 + 5e8); // the tie itself
            _add1(un[f], MAX / 1e9);
            _add1(un[f], MAX / 1e9 + 1);
            for (uint256 i; i < 32; i++) {
                _add1(un[f], _rand());
            }
        }
    }

    function _percentage() private {
        uint256[] memory v = _list(
            [
                uint256(0),
                1,
                2,
                3,
                4999,
                5000,
                5001,
                9999,
                10000,
                10001,
                10500,
                12345,
                8000, // percentDiv(2, 8000) is a half-up tie
                WAD,
                RAY,
                U128,
                MAX / PCT,
                MAX / PCT + 1,
                MAX / 2,
                MAX - 1,
                MAX
            ]
        );
        string[6] memory fs =
            ["percentMul", "percentMulFloor", "percentMulCeil", "percentDiv", "percentDivFloor", "percentDivCeil"];
        uint256[5] memory ps = [uint256(1), 3, 5000, 10000, 10500];
        for (uint256 f; f < fs.length; f++) {
            _cross(fs[f], v);
            for (uint256 i; i < ps.length; i++) {
                uint256 a = _overflowEdge(fs[f], ps[i]);
                _add2(fs[f], a, ps[i]);
                if (a < MAX) _add2(fs[f], a + 1, ps[i]);
            }
            _random2(fs[f], 32);
        }
    }

    function _mathUtils() private {
        uint256[9] memory rates = [uint256(0), 1, 1e23, 1e25, 5e25, 3e26, RAY, 1e28, U128];
        uint256[10] memory deltas = [uint256(0), 1, 12, 3600, 86400, YEAR - 1, YEAR, YEAR + 1, 10 * YEAR, 100 * YEAR];
        string[2] memory fs = ["calculateLinearInterest", "calculateCompoundedInterest"];
        for (uint256 f; f < fs.length; f++) {
            for (uint256 r; r < rates.length; r++) {
                for (uint256 d; d < deltas.length; d++) {
                    _add3(fs[f], rates[r], T0, T0 + deltas[d]);
                }
            }
            _add3(fs[f], 5e25, 0, T0); // lastUpdateTimestamp = 0
            _add3(fs[f], 5e25, T0 + 1, T0); // current before last: underflow revert
            for (uint256 i; i < 16; i++) {
                _add3(fs[f], _rand() % 1e28, T0, T0 + _rand() % (5 * YEAR));
            }
        }
        _add3("calculateLinearInterest", MAX / 2, T0, T0 + 3); // rate * dt overflows
        uint256[] memory v = _list([uint256(0), 1, 3, 1e8, WAD, U128, MAX / 3, MAX]);
        for (uint256 i; i < v.length; i++) {
            for (uint256 j; j < v.length; j++) {
                for (uint256 k; k < v.length; k++) {
                    _add3("mulDivCeil", v[i], v[j], v[k]);
                }
            }
        }
        for (uint256 i; i < 32; i++) {
            _add3("mulDivCeil", _rand() >> 128, _rand() >> 128, _rand() >> 192);
        }
    }

    function _rates() private {
        // (optimalUsageRatio, baseVariableBorrowRate, variableRateSlope1, variableRateSlope2), all bps
        uint256[4][6] memory params = [
            [uint256(9000), 0, 400, 6000],
            [uint256(8000), 0, 400, 7500],
            [uint256(4500), 0, 700, 30000],
            [uint256(100), 0, 0, 0],
            [uint256(9900), 100, 1000, 98900],
            [uint256(5000), 50, 300, 300]
        ];
        uint256[3] memory rfs = [uint256(0), 1000, 10000];
        for (uint256 p; p < params.length; p++) {
            uint256 kink = params[p][0] * WAD;
            // (virtualUnderlyingBalance, liquidityAdded, liquidityTaken, totalDebt, unbacked)
            uint256[5][11] memory states = [
                [uint256(1000 * WAD), 0, 0, 0, 0],
                [uint256(1e24), 0, 0, 1, 0],
                [uint256(99 * WAD), 0, 0, WAD, 0],
                [PCT * WAD - kink, 0, 0, kink, 0],
                [PCT * WAD - kink, 0, 0, kink - 1, 0],
                [PCT * WAD - kink, 0, 0, kink + 1, 0],
                [uint256(5 * WAD), 0, 0, 95 * WAD, 0],
                [uint256(0), 0, 0, 100 * WAD, 0],
                [uint256(50 * WAD), 10 * WAD, 20 * WAD, 60 * WAD, 0],
                [uint256(40 * WAD), 0, 0, 60 * WAD, 25 * WAD],
                [uint256(WAD), 0, 2 * WAD, WAD, 0]
            ];
            for (uint256 s; s < states.length; s++) {
                for (uint256 r; r < rfs.length; r++) {
                    _addRate(params[p], states[s], rfs[r]);
                }
            }
        }
        for (uint256 i; i < 32; i++) {
            uint256 base = _rand() % 1000;
            uint256 s1 = _rand() % 10000;
            uint256 s2 = s1 + _rand() % (100000 - base - 2 * s1 + 1);
            uint256[4] memory p = [100 + _rand() % 9801, base, s1, s2];
            uint256[5] memory st = [_rand() % 1e30, 0, 0, _rand() % 1e30, i % 2 == 0 ? 0 : _rand() % 1e28];
            _addRate(p, st, _rand() % 10001);
        }
        _addRate(params[0], [MAX, 0, 0, 1, 0], 0); // availableLiquidity + totalDebt overflows
        _addRate(params[0], [uint256(0), 0, 0, MAX / RAY + 1, 0], 0); // totalDebt.rayDiv overflows
        _addRate(params[0], [uint256(1000 * WAD), 0, 0, WAD, 0], 10001); // reserveFactor > 100%: underflow
    }

    function _liquidation() private {
        // (collateralAssetPrice, collateralAssetUnit, debtAssetPrice, debtAssetUnit)
        uint256[4][4] memory prices = [
            [uint256(2000e8), 1e18, 1e8, 1e6],
            [uint256(1e8), 1e18, 1e8, 1e18],
            [uint256(60000e8), 1e8, 2000e8, 1e18],
            [uint256(1e8), 1e6, 60000e8, 1e8]
        ];
        uint256[4] memory bonuses = [uint256(10000), 10001, 10500, 11000];
        uint256[3] memory fees = [uint256(0), 1000, 10000];
        for (uint256 p; p < prices.length; p++) {
            uint256[4] memory pr = prices[p];
            uint256[4] memory covers = [uint256(0), 1, 1000 * pr[3], 1e6 * pr[3]];
            uint256[3] memory balances = [uint256(0), pr[1], 1e9 * pr[1]];
            for (uint256 c; c < covers.length; c++) {
                for (uint256 b; b < balances.length; b++) {
                    for (uint256 lb; lb < bonuses.length; lb++) {
                        for (uint256 f; f < fees.length; f++) {
                            _addLiq(fees[f], pr, covers[c], balances[b], bonuses[lb]);
                        }
                    }
                }
            }
        }
        _addLiq(1000, [uint256(0), 1e18, 1e8, 1e6], 1e6, 1e18, 10500); // zero collateral price: div by zero
        _addLiq(0, [uint256(1e8), 1e18, 1e8, 1e18], MAX / 1e26 + 1, 1e18, 10500); // dp * cover * cu overflows
        _addLiq(0, [uint256(1e8), 1e18, 1e8, 1e18], MAX / 1e26, 1e18, 10500); // just fits
        for (uint256 i; i < 32; i++) {
            uint256[4] memory pr = [1 + _rand() % 1e14, 10 ** (_rand() % 19), 1 + _rand() % 1e14, 10 ** (_rand() % 19)];
            _addLiq(_rand() % 10001, pr, _rand() % 1e30, _rand() % 1e30, 10000 + _rand() % 5001);
        }
    }

    // ---------------------------------------------------------------- helpers

    /// Largest first operand that does not revert for the given second operand. Only picks inputs:
    /// the result is still whatever the Aave library returns.
    function _overflowEdge(string memory fn, uint256 b) private pure returns (uint256) {
        bytes32 k = keccak256(bytes(fn));
        if (k == keccak256("wadMul")) return (MAX - WAD / 2) / b;
        if (k == keccak256("rayMul")) return (MAX - RAY / 2) / b;
        if (k == keccak256("wadDiv")) return (MAX - b / 2) / WAD;
        if (k == keccak256("rayDiv")) return (MAX - b / 2) / RAY;
        if (k == keccak256("rayDivFloor") || k == keccak256("rayDivCeil")) return MAX / RAY;
        if (k == keccak256("percentMul")) return (MAX - PCT / 2) / b;
        if (k == keccak256("percentDiv")) return (MAX - b / 2) / PCT;
        if (k == keccak256("percentDivFloor") || k == keccak256("percentDivCeil")) return MAX / PCT;
        return MAX / b; // rayMulFloor, rayMulCeil, percentMulFloor, percentMulCeil
    }

    function _rand() private returns (uint256) {
        uint256 r = uint256(keccak256(abi.encode("lensym", nonce++)));
        return r >> (uint256(keccak256(abi.encode(r))) % 256); // spread magnitudes over all bit widths
    }

    function _cross(string memory fn, uint256[] memory v) private {
        for (uint256 i; i < v.length; i++) {
            for (uint256 j; j < v.length; j++) {
                _add2(fn, v[i], v[j]);
            }
        }
    }

    function _random2(string memory fn, uint256 n) private {
        for (uint256 i; i < n; i++) {
            _add2(fn, _rand(), _rand());
        }
    }

    function _add1(string memory fn, uint256 a) private {
        uint256[] memory x = new uint256[](1);
        x[0] = a;
        _push(fn, x);
    }

    function _add2(string memory fn, uint256 a, uint256 b) private {
        uint256[] memory x = new uint256[](2);
        (x[0], x[1]) = (a, b);
        _push(fn, x);
    }

    function _add3(string memory fn, uint256 a, uint256 b, uint256 c) private {
        uint256[] memory x = new uint256[](3);
        (x[0], x[1], x[2]) = (a, b, c);
        _push(fn, x);
    }

    function _addRate(uint256[4] memory p, uint256[5] memory s, uint256 rf) private {
        uint256[] memory x = new uint256[](10);
        (x[0], x[1], x[2], x[3]) = (p[0], p[1], p[2], p[3]);
        (x[4], x[5], x[6], x[7], x[8], x[9]) = (s[4], s[1], s[2], s[3], rf, s[0]);
        _push("calculateInterestRates", x);
    }

    function _addLiq(uint256 fee, uint256[4] memory pr, uint256 cover, uint256 balance, uint256 bonus) private {
        uint256[] memory x = new uint256[](8);
        (x[0], x[1], x[2], x[3], x[4]) = (fee, pr[0], pr[1], pr[2], pr[3]);
        (x[5], x[6], x[7]) = (cover, balance, bonus);
        _push("calculateAvailableCollateralToLiquidate", x);
    }

    function _push(string memory fn, uint256[] memory x) private {
        fns.push(fn);
        ins.push(x);
    }

    function _list(uint256[27] memory a) private pure returns (uint256[] memory r) {
        r = new uint256[](a.length);
        for (uint256 i; i < a.length; i++) {
            r[i] = a[i];
        }
    }

    function _list(uint256[21] memory a) private pure returns (uint256[] memory r) {
        r = new uint256[](a.length);
        for (uint256 i; i < a.length; i++) {
            r[i] = a[i];
        }
    }

    function _list(uint256[8] memory a) private pure returns (uint256[] memory r) {
        r = new uint256[](a.length);
        for (uint256 i; i < a.length; i++) {
            r[i] = a[i];
        }
    }

    /// Runs every queued case through the harness, writes vectors/<name>.json, one case per line.
    function _flush(string memory name, string memory source) private {
        string memory path = string.concat("vectors/", name, ".json");
        vm.writeFile(
            path,
            string.concat(
                '{\n  "source": "aave-dao/aave-v3-origin v3.7.0 ',
                source,
                '",\n  "count": ',
                vm.toString(fns.length),
                ',\n  "cases": [\n'
            )
        );
        for (uint256 i; i < fns.length; i++) {
            string memory line = string.concat('    {"fn": "', fns[i], '", "inputs": ', _strs(ins[i]));
            try h.run(fns[i], ins[i]) returns (uint256[] memory out) {
                line = string.concat(line, ', "outputs": ', _strs(out), ', "reverts": false}');
            } catch (bytes memory err) {
                // Aave's own reverts only: empty (assembly revert(0, 0)), Panic 0x11 (over/underflow), Panic 0x12 (div by 0).
                require(
                    err.length == 0 || keccak256(err) == keccak256(abi.encodeWithSignature("Panic(uint256)", 0x11))
                        || keccak256(err) == keccak256(abi.encodeWithSignature("Panic(uint256)", 0x12)),
                    string.concat("not an Aave revert: ", fns[i])
                );
                line = string.concat(line, ', "outputs": [], "reverts": true}');
            }
            vm.writeLine(path, i + 1 == fns.length ? line : string.concat(line, ","));
        }
        vm.writeLine(path, "  ]\n}");
        delete fns;
        delete ins;
    }

    function _strs(uint256[] memory x) private pure returns (string memory s) {
        s = "[";
        for (uint256 i; i < x.length; i++) {
            s = string.concat(s, i == 0 ? '"' : ', "', vm.toString(x[i]), '"');
        }
        s = string.concat(s, "]");
    }
}
