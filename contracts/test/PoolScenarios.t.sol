// SPDX-License-Identifier: BUSL-1.1
pragma solidity 0.8.27;

import {PoolRunner} from "../src/PoolRunner.sol";

/// @notice Replays the committed vectors/pool_scenarios.json on a fresh aave-v3-origin v3.7.0
/// testnet Pool: configs and actions come from the file, and every step's observed outcome and
/// Pool state must match the recorded one exactly.
contract PoolScenariosTest is PoolRunner {
    function setUp() public {
        _deployMarket();
    }

    function test_poolScenarios() public {
        string memory json = vm.readFile("vectors/pool_scenarios.json");
        uint256 n;
        for (; vm.keyExistsJson(json, _key(n, "")); n++) {
            _replay(json, n);
        }
        assertGt(n, 0, "no scenarios");
    }

    function _replay(string memory json, uint256 i) private {
        uint256[][] memory cfg = new uint256[][](assets.length);
        for (uint256 r; r < cfg.length; r++) {
            cfg[r] =
                _uints(vm.parseJsonStringArray(json, _key(i, string.concat(".reserves[", vm.toString(r), "].config"))));
        }
        _startScenario(cfg);
        string memory name = vm.parseJsonString(json, _key(i, ".name"));
        for (uint256 j; vm.keyExistsJson(json, _step(i, j, "")); j++) {
            Step memory s = Step({
                timestamp: vm.parseUint(vm.parseJsonString(json, _step(i, j, ".timestamp"))),
                action: vm.parseJsonString(json, _step(i, j, ".action")),
                args: _uints(vm.parseJsonStringArray(json, _step(i, j, ".args")))
            });
            string memory line = _runStep(s);
            if (keccak256(vm.parseJson(line)) != keccak256(vm.parseJson(json, _step(i, j, "")))) {
                emit log(line);
                revert(string.concat(name, " step ", vm.toString(j), " differs (actual logged above)"));
            }
        }
    }

    function _key(uint256 i, string memory rest) private pure returns (string memory) {
        return string.concat(".scenarios[", vm.toString(i), "]", rest);
    }

    function _step(uint256 i, uint256 j, string memory rest) private pure returns (string memory) {
        return _key(i, string.concat(".steps[", vm.toString(j), "]", rest));
    }

    function _uints(string[] memory s) private pure returns (uint256[] memory x) {
        x = new uint256[](s.length);
        for (uint256 k; k < s.length; k++) {
            x[k] = vm.parseUint(s[k]);
        }
    }
}
