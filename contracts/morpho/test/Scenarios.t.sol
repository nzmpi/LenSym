// SPDX-License-Identifier: GPL-2.0-or-later
pragma solidity 0.8.19;

import {Test} from "forge-std/Test.sol";
import {ScenarioEngine} from "../src/ScenarioEngine.sol";

/// @notice Replays vectors/market_scenarios.json from its inputs alone (setup and step actions) on a
/// fresh Morpho, and checks that every line, so every recorded state and revert, comes out the same.
contract ScenariosTest is Test, ScenarioEngine {
    struct Step {
        string name;
        string action;
        string sender;
        string[] args;
    }

    string private constant PATH = "vectors/market_scenarios.json";
    uint256 private lines;

    function _emit(string memory line) internal override {
        assertEq(vm.readLine(PATH), line, string.concat("line ", vm.toString(++lines)));
    }

    function test_marketScenarios() public {
        string memory json = vm.readFile(PATH);
        uint256 n = vm.parseJsonUint(json, ".count");
        assertGt(n, 0, "no scenarios");
        _open(n);
        for (uint256 i; i < n; i++) {
            string memory p = string.concat(".scenarios[", vm.toString(i), "]");
            _begin(
                Setup({
                    name: vm.parseJsonString(json, string.concat(p, ".name")),
                    start: vm.parseJsonString(json, string.concat(p, ".start")),
                    feeRecipient: vm.parseJsonString(json, string.concat(p, ".feeRecipient")),
                    accounts: vm.parseJsonStringArray(json, string.concat(p, ".accounts")),
                    tokens: vm.parseJsonStringArray(json, string.concat(p, ".tokens")),
                    oracles: abi.decode(
                        vm.parseJsonTypeArray(json, string.concat(p, ".oracles"), "Oracle(string name,string price)"),
                        (Oracle[])
                    ),
                    markets: abi.decode(
                        vm.parseJsonTypeArray(
                            json,
                            string.concat(p, ".markets"),
                            "MarketSpec(string name,string loanToken,string collateralToken,string oracle,string irm,string lltv)"
                        ),
                        (MarketSpec[])
                    ),
                    balances: abi.decode(
                        vm.parseJsonTypeArray(
                            json, string.concat(p, ".balances"), "Balance(string account,string token,string amount)"
                        ),
                        (Balance[])
                    )
                })
            );
            Step[] memory steps = abi.decode(
                vm.parseJsonTypeArray(
                    json, string.concat(p, ".steps"), "Step(string name,string action,string sender,string[] args)"
                ),
                (Step[])
            );
            for (uint256 j; j < steps.length; j++) {
                _do(steps[j].name, steps[j].action, steps[j].sender, steps[j].args);
            }
            _end();
        }
        _close();
        assertEq(vm.readLine(PATH), "", "trailing lines");
    }
}
