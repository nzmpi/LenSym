// SPDX-License-Identifier: GPL-2.0-or-later
pragma solidity 0.8.19;

import {Test} from "forge-std/Test.sol";
import {MorphoHarness} from "../src/MorphoHarness.sol";

/// @notice Replays the committed vectors/*.json against the morpho-blue libraries.
contract VectorsTest is Test {
    struct Case {
        string fn;
        string[] inputs;
        string[] outputs;
        bool reverts;
    }

    MorphoHarness private h;

    function setUp() public {
        h = new MorphoHarness();
    }

    function test_mathLib() public {
        _replay("math_lib");
    }

    function test_sharesMathLib() public {
        _replay("shares_math_lib");
    }

    function test_adaptiveCurveIrmLib() public {
        _replay("adaptive_curve_irm_lib");
    }

    function test_expLib() public {
        _replay("exp_lib");
    }

    function _replay(string memory name) private {
        string memory json = vm.readFile(string.concat("vectors/", name, ".json"));
        Case[] memory cases = abi.decode(
            vm.parseJsonTypeArray(json, ".cases", "Case(string fn,string[] inputs,string[] outputs,bool reverts)"),
            (Case[])
        );
        assertEq(cases.length, vm.parseJsonUint(json, ".count"), "count");
        assertGt(cases.length, 0, "no cases");
        for (uint256 i; i < cases.length; i++) {
            Case memory c = cases[i];
            string memory label = string.concat(name, "[", vm.toString(i), "] ", c.fn);
            bool signed = h.isSigned(c.fn);
            uint256[] memory a = new uint256[](c.inputs.length);
            for (uint256 j; j < a.length; j++) {
                a[j] = _parse(c.inputs[j], signed);
            }
            try h.run(c.fn, a) returns (uint256[] memory out) {
                assertFalse(c.reverts, string.concat(label, ": expected revert"));
                assertEq(out.length, c.outputs.length, label);
                for (uint256 j; j < out.length; j++) {
                    assertEq(out[j], _parse(c.outputs[j], signed), label);
                }
            } catch {
                assertTrue(c.reverts, string.concat(label, ": unexpected revert"));
            }
        }
    }

    function _parse(string memory s, bool signed) private pure returns (uint256) {
        return signed ? uint256(vm.parseInt(s)) : vm.parseUint(s);
    }
}
