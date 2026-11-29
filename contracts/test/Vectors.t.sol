// SPDX-License-Identifier: BUSL-1.1
pragma solidity 0.8.27;

import {Test} from "forge-std/Test.sol";
import {AaveHarness} from "../src/AaveHarness.sol";

/// @notice Replays the committed vectors/*.json against the aave-v3-origin v3.7.0 libraries.
contract VectorsTest is Test {
    struct Case {
        string fn;
        string[] inputs;
        string[] outputs;
        bool reverts;
    }

    AaveHarness private h;

    function setUp() public {
        h = new AaveHarness();
    }

    function test_wadRayMath() public {
        _replay("wad_ray_math");
    }

    function test_percentageMath() public {
        _replay("percentage_math");
    }

    function test_mathUtils() public {
        _replay("math_utils");
    }

    function test_interestRateStrategy() public {
        _replay("interest_rate_strategy");
    }

    function test_liquidation() public {
        _replay("liquidation");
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
            uint256[] memory a = new uint256[](c.inputs.length);
            for (uint256 j; j < a.length; j++) {
                a[j] = vm.parseUint(c.inputs[j]);
            }
            try h.run(c.fn, a) returns (uint256[] memory out) {
                assertFalse(c.reverts, string.concat(label, ": expected revert"));
                assertEq(out.length, c.outputs.length, label);
                for (uint256 j; j < out.length; j++) {
                    assertEq(out[j], vm.parseUint(c.outputs[j]), label);
                }
            } catch {
                assertTrue(c.reverts, string.concat(label, ": unexpected revert"));
            }
        }
    }
}
