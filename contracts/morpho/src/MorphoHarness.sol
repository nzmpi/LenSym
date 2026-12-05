// SPDX-License-Identifier: GPL-2.0-or-later
pragma solidity 0.8.19;

import {Vm} from "forge-std/Vm.sol";
import {Id, Market} from "morpho-blue/interfaces/IMorpho.sol";
import {MathLib} from "morpho-blue/libraries/MathLib.sol";
import {SharesMathLib} from "morpho-blue/libraries/SharesMathLib.sol";
import {UtilsLib} from "morpho-blue/libraries/UtilsLib.sol";
import {AdaptiveCurveIrmLib} from "morpho-blue/periphery/adaptive-curve-irm/libraries/AdaptiveCurveIrmLib.sol";
import {ExpLib} from "morpho-blue/periphery/adaptive-curve-irm/libraries/ExpLib.sol";

/// @notice Exposes the internal morpho-blue functions behind one external entry point, so a revert
/// can be caught with try/catch. It only forwards arguments: no protocol logic lives here.
/// Signed (int256) inputs and outputs travel as their two's complement uint256; see `isSigned`.
contract MorphoHarness {
    using UtilsLib for uint256;

    Vm private constant VM = Vm(address(uint160(uint256(keccak256("hevm cheat code")))));

    int256 private startRateAtTarget;

    /// The harness is also the IRM that `AdaptiveCurveIrmLib._borrowRate` reads the stored rate from.
    function rateAtTarget(Id) external view returns (int256) {
        return startRateAtTarget;
    }

    /// True when every input and output of `fn` is an int256.
    function isSigned(string memory fn) public pure returns (bool) {
        bytes32 h = keccak256(bytes(fn));
        return h == keccak256("_curve") || h == keccak256("_newRateAtTarget") || h == keccak256("_borrowRate")
            || h == keccak256("wExp");
    }

    /// @param fn morpho-blue function name, as documented in vectors/README.md.
    /// @param a Inputs, in the order documented in vectors/README.md.
    function run(string calldata fn, uint256[] calldata a) external returns (uint256[] memory) {
        bytes32 h = keccak256(bytes(fn));
        // math_lib
        if (h == keccak256("mulDivDown")) return _one(MathLib.mulDivDown(a[0], a[1], a[2]));
        if (h == keccak256("mulDivUp")) return _one(MathLib.mulDivUp(a[0], a[1], a[2]));
        if (h == keccak256("wMulDown")) return _one(MathLib.wMulDown(a[0], a[1]));
        if (h == keccak256("wDivDown")) return _one(MathLib.wDivDown(a[0], a[1]));
        if (h == keccak256("wDivUp")) return _one(MathLib.wDivUp(a[0], a[1]));
        if (h == keccak256("wTaylorCompounded")) return _one(MathLib.wTaylorCompounded(a[0], a[1]));
        // shares_math_lib
        if (h == keccak256("toSharesDown")) return _one(SharesMathLib.toSharesDown(a[0], a[1], a[2]));
        if (h == keccak256("toSharesUp")) return _one(SharesMathLib.toSharesUp(a[0], a[1], a[2]));
        if (h == keccak256("toAssetsDown")) return _one(SharesMathLib.toAssetsDown(a[0], a[1], a[2]));
        if (h == keccak256("toAssetsUp")) return _one(SharesMathLib.toAssetsUp(a[0], a[1], a[2]));
        // adaptive_curve_irm_lib
        if (h == keccak256("_curve")) return _one(AdaptiveCurveIrmLib._curve(int256(a[0]), int256(a[1])));
        if (h == keccak256("_newRateAtTarget")) {
            return _one(AdaptiveCurveIrmLib._newRateAtTarget(int256(a[0]), int256(a[1])));
        }
        if (h == keccak256("_borrowRate")) return _borrowRate(a);
        // exp_lib
        if (h == keccak256("wExp")) return _one(ExpLib.wExp(int256(a[0])));
        revert("MorphoHarness: unknown fn");
    }

    /// a = (startRateAtTarget, totalSupplyAssets, totalBorrowAssets, lastUpdate, timestamp).
    function _borrowRate(uint256[] calldata a) private returns (uint256[] memory out) {
        startRateAtTarget = int256(a[0]);
        VM.warp(a[4]);
        Market memory market;
        market.totalSupplyAssets = a[1].toUint128();
        market.totalBorrowAssets = a[2].toUint128();
        market.lastUpdate = a[3].toUint128();
        (uint256 avgRate, int256 endRateAtTarget) = AdaptiveCurveIrmLib._borrowRate(Id.wrap(0), market, address(this));
        out = new uint256[](2);
        (out[0], out[1]) = (avgRate, uint256(endRateAtTarget));
    }

    function _one(uint256 x) private pure returns (uint256[] memory out) {
        out = new uint256[](1);
        out[0] = x;
    }

    function _one(int256 x) private pure returns (uint256[] memory) {
        return _one(uint256(x));
    }
}
