// SPDX-License-Identifier: GPL-2.0-or-later
pragma solidity 0.8.19;

import {Script} from "forge-std/Script.sol";
import {ConstantsLib} from "morpho-blue/periphery/adaptive-curve-irm/libraries/ConstantsLib.sol";
import {ExpLib} from "morpho-blue/periphery/adaptive-curve-irm/libraries/ExpLib.sol";
import {MorphoHarness} from "../src/MorphoHarness.sol";

/// @notice Writes vectors/*.json from the real morpho-blue libraries.
/// Run from contracts/morpho/: `forge script script/GenerateVectors.s.sol`. Deterministic: fixed
/// grids, bisected overflow and clamp edges, plus a keccak-seeded pseudo-random set, so a rerun
/// must not change the files.
contract GenerateVectors is Script {
    string private constant SOURCE = "morpho-org/morpho-blue e9df9fba6288dec1323ad10d57e915f9089098ec ";
    uint256 private constant MAX = type(uint256).max;
    uint256 private constant U128 = type(uint128).max;
    uint256 private constant WAD = 1e18;
    uint256 private constant YEAR = 365 days;
    uint256 private constant T0 = 1_700_000_000;
    int256 private constant IWAD = 1e18;
    int256 private constant MIN_RATE = ConstantsLib.MIN_RATE_AT_TARGET;
    int256 private constant INITIAL_RATE = ConstantsLib.INITIAL_RATE_AT_TARGET;
    int256 private constant MAX_RATE = ConstantsLib.MAX_RATE_AT_TARGET;
    int256 private constant LN_2 = ExpLib.LN_2_INT;
    int256 private constant LN_WEI = ExpLib.LN_WEI_INT;
    int256 private constant UPPER = ExpLib.WEXP_UPPER_BOUND;

    MorphoHarness private h;
    string[] private fns;
    uint256[][] private ins;
    uint256 private nonce;

    function run() external {
        h = new MorphoHarness();
        _mathLib();
        _flush("math_lib", "src/libraries/MathLib.sol");
        _sharesMathLib();
        _flush("shares_math_lib", "src/libraries/SharesMathLib.sol");
        _irm();
        _flush("adaptive_curve_irm_lib", "src/periphery/adaptive-curve-irm/libraries/AdaptiveCurveIrmLib.sol");
        _exp();
        _flush("exp_lib", "src/periphery/adaptive-curve-irm/libraries/ExpLib.sol");
    }

    // ---------------------------------------------------------------- grids

    function _mathLib() private {
        uint256[8] memory v3 = [uint256(0), 1, 3, 1e6, WAD, U128, MAX / 3, MAX];
        uint256[5] memory ds = [uint256(1), 2, 3, WAD, 7e17 + 3];
        string[2] memory tri = ["mulDivDown", "mulDivUp"];
        for (uint256 f; f < tri.length; f++) {
            for (uint256 i; i < v3.length; i++) {
                for (uint256 j; j < v3.length; j++) {
                    for (uint256 k; k < v3.length; k++) {
                        _add3(tri[f], v3[i], v3[j], v3[k]);
                    }
                }
            }
            for (uint256 i; i < ds.length; i++) {
                _edge3(tri[f], 3, ds[i]); // x * 3 (+ d - 1) at the uint256 limit
                _edge3(tri[f], MAX / ds[i], ds[i]);
            }
            for (uint256 i; i < 32; i++) {
                _add3(tri[f], _rand() >> 128, _rand() >> 128, _rand() >> 192);
            }
        }

        uint256[16] memory v = [
            uint256(0),
            1,
            2,
            3,
            WAD / 2 - 1,
            WAD / 2,
            WAD - 1,
            WAD,
            WAD + 1,
            2 * WAD,
            3 * WAD,
            U128,
            MAX / WAD,
            MAX / WAD + 1,
            MAX - 1,
            MAX
        ];
        uint256[5] memory bs = [uint256(1), 2, 3, WAD, 7e17 + 3];
        string[3] memory bin = ["wMulDown", "wDivDown", "wDivUp"];
        for (uint256 f; f < bin.length; f++) {
            for (uint256 i; i < v.length; i++) {
                for (uint256 j; j < v.length; j++) {
                    _add2(bin[f], v[i], v[j]);
                }
            }
            for (uint256 i; i < bs.length; i++) {
                _edge2(bin[f], bs[i]);
            }
            for (uint256 i; i < 32; i++) {
                _add2(bin[f], _rand(), _rand());
            }
        }

        // Per-second rates: 0, 1 wei, the curve's min (min rate at target / 4), the initial rate at
        // target, the curve's max (max rate at target * 4), 100%/s.
        uint256[6] memory rates =
            [uint256(0), 1, uint256(MIN_RATE / 4), uint256(INITIAL_RATE), uint256(MAX_RATE * 4), WAD];
        uint256[9] memory ns = [uint256(0), 1, 12, 3600, 86400, YEAR - 1, YEAR, YEAR + 1, 10 * YEAR];
        for (uint256 r; r < rates.length; r++) {
            for (uint256 n; n < ns.length; n++) {
                _add2("wTaylorCompounded", rates[r], ns[n]);
            }
        }
        // Floor boundaries of the 2nd term (x^2 / 2e18) and the 3rd term (x^3 / 6e36).
        uint256[8] memory xs = [uint256(1e9), 1414213562, 1414213563, 2e9 - 1, 2e9, 1817120799506, 1817120799507, 6e12];
        for (uint256 i; i < xs.length; i++) {
            _add2("wTaylorCompounded", xs[i], 1);
        }
        _edge2("wTaylorCompounded", 1); // largest x that does not overflow x^3
        _add2("wTaylorCompounded", U128 + 1, 1); // x^2 overflows
        _add2("wTaylorCompounded", MAX / 2 + 1, 2); // x * n overflows
        for (uint256 i; i < 32; i++) {
            _add2("wTaylorCompounded", _rand() % uint256(MAX_RATE * 4), _rand() % (5 * YEAR));
        }
    }

    function _sharesMathLib() private {
        uint256[9] memory v = [uint256(0), 1, 2, 1e6 - 1, 1e6, 1e6 + 1, WAD, 1e24 + 7, U128];
        string[4] memory fs = ["toSharesDown", "toSharesUp", "toAssetsDown", "toAssetsUp"];
        for (uint256 f; f < fs.length; f++) {
            for (uint256 i; i < v.length; i++) {
                for (uint256 j; j < v.length; j++) {
                    for (uint256 k; k < v.length; k++) {
                        _add3(fs[f], v[i], v[j], v[k]);
                    }
                }
            }
            _edge3(fs[f], U128, U128);
            _edge3(fs[f], 0, U128);
            _edge3(fs[f], U128, 0);
            _add3(fs[f], 1, MAX, 0); // totalAssets + VIRTUAL_ASSETS overflows
            _add3(fs[f], 1, 0, MAX - 1e6 + 1); // totalShares + VIRTUAL_SHARES overflows
            _add3(fs[f], 1, MAX - 1, MAX - 1e6); // largest totals whose virtual offsets fit
            for (uint256 i; i < 32; i++) {
                _add3(fs[f], _rand() >> 128, _rand() >> 128, _rand() >> 128);
            }
        }
    }

    function _irm() private {
        int256[7] memory rs = [int256(0), 1, MIN_RATE, INITIAL_RATE, MAX_RATE, IWAD, -1];
        int256[12] memory errs = [-IWAD, -IWAD + 1, -IWAD / 2, -3, -1, 0, 1, 3, IWAD / 2, IWAD - 1, IWAD, 2 * IWAD];
        for (uint256 r; r < rs.length; r++) {
            for (uint256 e; e < errs.length; e++) {
                _add2("_curve", uint256(rs[r]), uint256(errs[e]));
            }
        }
        _edge2("_curve", uint256(IWAD)); // largest rate whose curve at err = 1 does not overflow
        _add2("_curve", uint256(type(int256).min), uint256(IWAD)); // int256 overflow on the negative side

        int256[6] memory starts = [int256(0), 1, MIN_RATE, INITIAL_RATE, MAX_RATE, IWAD];
        int256[18] memory las = [
            type(int256).min,
            LN_WEI - 1,
            LN_WEI,
            -50 * IWAD / 365, // one day at err = -1
            -IWAD,
            -LN_2 / 2 - 1,
            -LN_2 / 2,
            -1,
            0,
            1,
            LN_2 / 2,
            LN_2 / 2 + 1,
            IWAD,
            50 * IWAD / 365,
            50 * IWAD,
            UPPER - 1,
            UPPER,
            type(int256).max
        ];
        for (uint256 s; s < starts.length; s++) {
            for (uint256 l; l < las.length; l++) {
                _add2("_newRateAtTarget", uint256(starts[s]), uint256(las[l]));
            }
        }
        // Clamp edges: the first linearAdaptation that reaches each bound, and the one before it.
        for (uint256 s = 1; s < 4; s++) {
            int256 up = _firstClamped(starts[s], MAX_RATE, true);
            _add2("_newRateAtTarget", uint256(starts[s]), uint256(up - 1));
            _add2("_newRateAtTarget", uint256(starts[s]), uint256(up));
        }
        for (uint256 s = 3; s < 6; s++) {
            int256 down = _firstClamped(starts[s], MIN_RATE, false);
            _add2("_newRateAtTarget", uint256(starts[s]), uint256(down + 1));
            _add2("_newRateAtTarget", uint256(starts[s]), uint256(down));
        }
        _edge2("_newRateAtTarget", uint256(UPPER)); // largest start whose start * wExp does not overflow
        for (uint256 i; i < 32; i++) {
            _add2("_newRateAtTarget", uint256(MIN_RATE) + _rand() % uint256(MAX_RATE), _randInt(20 * IWAD));
        }

        // (totalSupplyAssets, totalBorrowAssets): utilisation 0 (empty and unborrowed), 50%, just
        // under / at / just over the 90% target, 95%, 100%, above 100%, 1 wei markets, uint128 max.
        uint256[2][11] memory mkts = [
            [uint256(0), 0],
            [uint256(100 * WAD), 0],
            [uint256(100 * WAD), 50 * WAD],
            [uint256(100 * WAD), 90 * WAD - 1],
            [uint256(100 * WAD), 90 * WAD],
            [uint256(WAD), 9e17 + 1],
            [uint256(100 * WAD), 95 * WAD],
            [uint256(100 * WAD), 100 * WAD],
            [uint256(100 * WAD), 150 * WAD],
            [uint256(1), 1],
            [U128, U128]
        ];
        int256[4] memory srs = [int256(0), MIN_RATE, INITIAL_RATE, MAX_RATE];
        uint256[7] memory dts = [uint256(0), 1, 3600, 86400, YEAR, 10 * YEAR, 100 * YEAR];
        for (uint256 s; s < srs.length; s++) {
            for (uint256 m; m < mkts.length; m++) {
                for (uint256 d; d < dts.length; d++) {
                    _addBorrowRate(srs[s], mkts[m][0], mkts[m][1], T0, T0 + dts[d]);
                }
            }
        }
        _addBorrowRate(INITIAL_RATE, 100 * WAD, 50 * WAD, 0, T0); // lastUpdate = 0
        _addBorrowRate(INITIAL_RATE, 100 * WAD, 50 * WAD, T0 + 1, T0); // timestamp before lastUpdate: underflow
        for (uint256 i; i < 32; i++) {
            uint256 supply = _rand() >> 128;
            uint256 borrow = supply == 0 ? 0 : _rand() % (supply + 1);
            int256 start = i % 4 == 0 ? int256(0) : MIN_RATE + int256(_rand() % uint256(MAX_RATE - MIN_RATE + 1));
            _addBorrowRate(start, supply, borrow, T0, T0 + _rand() % (5 * YEAR));
        }
    }

    function _exp() private {
        int256[22] memory xs = [
            type(int256).min,
            LN_WEI - 1,
            LN_WEI,
            LN_WEI + 1,
            -3 * LN_2 / 2 - 1,
            -3 * LN_2 / 2,
            -LN_2 / 2 - 1,
            -LN_2 / 2,
            -LN_2 / 2 + 1,
            -1,
            0,
            1,
            LN_2 / 2,
            LN_2 / 2 + 1,
            LN_2,
            3 * LN_2 / 2,
            3 * LN_2 / 2 + 1,
            IWAD,
            UPPER - 1,
            UPPER,
            UPPER + 1,
            type(int256).max
        ];
        for (uint256 i; i < xs.length; i++) {
            _add1("wExp", uint256(xs[i]));
        }
        for (int256 k = -42; k <= 94; k++) {
            _add1("wExp", uint256(k * IWAD)); // every power-of-two shift between the bounds
        }
        for (uint256 i; i < 32; i++) {
            _add1("wExp", _randInt(100 * IWAD));
        }
    }

    // ---------------------------------------------------------------- helpers

    /// Adds the largest x0 in [0, hi] for which `fn` does not revert, and x0 + 1 (which does).
    /// Reverts are monotone in x0 for every fn it is used with. Only picks inputs: the outputs are
    /// still whatever morpho-blue returns.
    function _edge(string memory fn, uint256[] memory x, uint256 hi) private {
        uint256 lo;
        x[0] = hi;
        if (_ok(fn, x)) {
            lo = hi;
        } else {
            while (hi - lo > 1) {
                x[0] = lo + (hi - lo) / 2;
                if (_ok(fn, x)) lo = x[0];
                else hi = x[0];
            }
        }
        x[0] = lo;
        _push(fn, _copy(x));
        if (lo < MAX) {
            x[0] = lo + 1;
            _push(fn, _copy(x));
        }
    }

    function _edge2(string memory fn, uint256 b) private {
        uint256[] memory x = new uint256[](2);
        x[1] = b;
        // Signed fns: search the non-negative int256 range only.
        _edge(fn, x, h.isSigned(fn) ? uint256(type(int256).max) : MAX);
    }

    function _edge3(string memory fn, uint256 b, uint256 c) private {
        uint256[] memory x = new uint256[](3);
        (x[1], x[2]) = (b, c);
        _edge(fn, x, MAX);
    }

    /// First linearAdaptation (smallest going up, largest going down) at which
    /// `_newRateAtTarget(start, .)` equals `bound`. Assumes monotonicity; the recorded cases are
    /// whatever morpho-blue returns either way.
    function _firstClamped(int256 start, int256 bound, bool up) private returns (int256) {
        int256 clamped = up ? 50 * IWAD : -50 * IWAD;
        int256 free = 0;
        while (clamped - free > 1 || free - clamped > 1) {
            int256 mid = free + (clamped - free) / 2;
            if (_newRate(start, mid) == bound) clamped = mid;
            else free = mid;
        }
        require(_newRate(start, clamped) == bound && _newRate(start, free) != bound, "clamp edge");
        return clamped;
    }

    function _newRate(int256 start, int256 la) private returns (int256) {
        uint256[] memory x = new uint256[](2);
        (x[0], x[1]) = (uint256(start), uint256(la));
        return int256(h.run("_newRateAtTarget", x)[0]);
    }

    function _ok(string memory fn, uint256[] memory x) private returns (bool) {
        try h.run(fn, x) {
            return true;
        } catch {
            return false;
        }
    }

    function _rand() private returns (uint256) {
        uint256 r = uint256(keccak256(abi.encode("lensym-morpho", nonce++)));
        return r >> (uint256(keccak256(abi.encode(r))) % 256); // spread magnitudes over all bit widths
    }

    /// Uniform-ish int256 in [-bound, bound], as its two's complement.
    function _randInt(int256 bound) private returns (uint256) {
        return uint256(int256(_rand() % uint256(2 * bound + 1)) - bound);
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

    function _addBorrowRate(int256 start, uint256 supply, uint256 borrow, uint256 lastUpdate, uint256 timestamp)
        private
    {
        uint256[] memory x = new uint256[](5);
        (x[0], x[1], x[2], x[3], x[4]) = (uint256(start), supply, borrow, lastUpdate, timestamp);
        _push("_borrowRate", x);
    }

    function _push(string memory fn, uint256[] memory x) private {
        fns.push(fn);
        ins.push(x);
    }

    function _copy(uint256[] memory x) private pure returns (uint256[] memory r) {
        r = new uint256[](x.length);
        for (uint256 i; i < x.length; i++) {
            r[i] = x[i];
        }
    }

    /// Runs every queued case through the harness, writes vectors/<name>.json, one case per line.
    function _flush(string memory name, string memory source) private {
        string memory path = string.concat("vectors/", name, ".json");
        vm.writeFile(
            path,
            string.concat(
                '{\n  "source": "', SOURCE, source, '",\n  "count": ', vm.toString(fns.length), ',\n  "cases": [\n'
            )
        );
        for (uint256 i; i < fns.length; i++) {
            bool signed = h.isSigned(fns[i]);
            string memory line = string.concat('    {"fn": "', fns[i], '", "inputs": ', _strs(ins[i], signed));
            try h.run(fns[i], ins[i]) returns (uint256[] memory out) {
                line = string.concat(line, ', "outputs": ', _strs(out, signed), ', "reverts": false}');
            } catch (bytes memory err) {
                // morpho-blue's own reverts only: Panic 0x11 (over/underflow), Panic 0x12 (div by 0).
                require(
                    keccak256(err) == keccak256(abi.encodeWithSignature("Panic(uint256)", 0x11))
                        || keccak256(err) == keccak256(abi.encodeWithSignature("Panic(uint256)", 0x12)),
                    string.concat("not a morpho-blue revert: ", fns[i])
                );
                line = string.concat(line, ', "outputs": [], "reverts": true}');
            }
            vm.writeLine(path, i + 1 == fns.length ? line : string.concat(line, ","));
        }
        vm.writeLine(path, "  ]\n}");
        delete fns;
        delete ins;
    }

    function _strs(uint256[] memory x, bool signed) private pure returns (string memory s) {
        s = "[";
        for (uint256 i; i < x.length; i++) {
            s = string.concat(s, i == 0 ? '"' : ', "', signed ? vm.toString(int256(x[i])) : vm.toString(x[i]), '"');
        }
        s = string.concat(s, "]");
    }
}
