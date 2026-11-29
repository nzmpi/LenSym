// SPDX-License-Identifier: BUSL-1.1
pragma solidity 0.8.27;

import {Vm} from "forge-std/Vm.sol";
import {SafeCast} from "openzeppelin-contracts/contracts/utils/math/SafeCast.sol";
import {WadRayMath} from "aave-v3-origin/protocol/libraries/math/WadRayMath.sol";
import {PercentageMath} from "aave-v3-origin/protocol/libraries/math/PercentageMath.sol";
import {MathUtils} from "aave-v3-origin/protocol/libraries/math/MathUtils.sol";
import {LiquidationLogic} from "aave-v3-origin/protocol/libraries/logic/LiquidationLogic.sol";
import {ReserveConfiguration} from "aave-v3-origin/protocol/libraries/configuration/ReserveConfiguration.sol";
import {DataTypes} from "aave-v3-origin/protocol/libraries/types/DataTypes.sol";
import {DefaultReserveInterestRateStrategyV2} from "aave-v3-origin/misc/DefaultReserveInterestRateStrategyV2.sol";
import {IDefaultInterestRateStrategyV2} from "aave-v3-origin/interfaces/IDefaultInterestRateStrategyV2.sol";

/// @notice Exposes the internal Aave v3.7.0 functions behind one external entry point, so a revert
/// can be caught with try/catch. It only forwards arguments: no protocol logic lives here.
contract AaveHarness {
    using ReserveConfiguration for DataTypes.ReserveConfigurationMap;

    Vm private constant VM = Vm(address(uint160(uint256(keccak256("hevm cheat code")))));
    address private constant RESERVE = address(0xA11CE);

    DefaultReserveInterestRateStrategyV2 public immutable STRATEGY;

    constructor() {
        // This harness acts as the PoolAddressesProvider, so it is also the pool configurator.
        STRATEGY = new DefaultReserveInterestRateStrategyV2(address(this));
    }

    function getPoolConfigurator() external view returns (address) {
        return address(this);
    }

    /// @param fn Aave function name, as documented in vectors/README.md.
    /// @param a Inputs, in the order documented in vectors/README.md.
    function run(string calldata fn, uint256[] calldata a) external returns (uint256[] memory out) {
        bytes32 h = keccak256(bytes(fn));
        // wad_ray_math
        if (h == keccak256("wadMul")) return _one(WadRayMath.wadMul(a[0], a[1]));
        if (h == keccak256("wadDiv")) return _one(WadRayMath.wadDiv(a[0], a[1]));
        if (h == keccak256("rayMul")) return _one(WadRayMath.rayMul(a[0], a[1]));
        if (h == keccak256("rayMulFloor")) return _one(WadRayMath.rayMulFloor(a[0], a[1]));
        if (h == keccak256("rayMulCeil")) return _one(WadRayMath.rayMulCeil(a[0], a[1]));
        if (h == keccak256("rayDiv")) return _one(WadRayMath.rayDiv(a[0], a[1]));
        if (h == keccak256("rayDivFloor")) return _one(WadRayMath.rayDivFloor(a[0], a[1]));
        if (h == keccak256("rayDivCeil")) return _one(WadRayMath.rayDivCeil(a[0], a[1]));
        if (h == keccak256("rayToWad")) return _one(WadRayMath.rayToWad(a[0]));
        if (h == keccak256("wadToRay")) return _one(WadRayMath.wadToRay(a[0]));
        // percentage_math
        if (h == keccak256("percentMul")) return _one(PercentageMath.percentMul(a[0], a[1]));
        if (h == keccak256("percentMulFloor")) return _one(PercentageMath.percentMulFloor(a[0], a[1]));
        if (h == keccak256("percentMulCeil")) return _one(PercentageMath.percentMulCeil(a[0], a[1]));
        if (h == keccak256("percentDiv")) return _one(PercentageMath.percentDiv(a[0], a[1]));
        if (h == keccak256("percentDivFloor")) return _one(PercentageMath.percentDivFloor(a[0], a[1]));
        if (h == keccak256("percentDivCeil")) return _one(PercentageMath.percentDivCeil(a[0], a[1]));
        // math_utils
        if (h == keccak256("calculateLinearInterest")) {
            VM.warp(a[2]);
            return _one(MathUtils.calculateLinearInterest(a[0], SafeCast.toUint40(a[1])));
        }
        if (h == keccak256("calculateCompoundedInterest")) {
            return _one(MathUtils.calculateCompoundedInterest(a[0], SafeCast.toUint40(a[1]), a[2]));
        }
        if (h == keccak256("mulDivCeil")) return _one(MathUtils.mulDivCeil(a[0], a[1], a[2]));
        // interest_rate_strategy
        if (h == keccak256("calculateInterestRates")) return _rates(a);
        // liquidation
        if (h == keccak256("calculateAvailableCollateralToLiquidate")) return _liquidation(a);
        revert("AaveHarness: unknown fn");
    }

    function _rates(uint256[] calldata a) private returns (uint256[] memory out) {
        STRATEGY.setInterestRateParams(
            RESERVE,
            IDefaultInterestRateStrategyV2.InterestRateData({
                optimalUsageRatio: SafeCast.toUint16(a[0]),
                baseVariableBorrowRate: SafeCast.toUint32(a[1]),
                variableRateSlope1: SafeCast.toUint32(a[2]),
                variableRateSlope2: SafeCast.toUint32(a[3])
            })
        );
        out = new uint256[](2);
        (out[0], out[1]) = STRATEGY.calculateInterestRates(
            DataTypes.CalculateInterestRatesParams({
                unbacked: a[4],
                liquidityAdded: a[5],
                liquidityTaken: a[6],
                totalDebt: a[7],
                reserveFactor: a[8],
                reserve: RESERVE,
                usingVirtualBalance: true,
                virtualUnderlyingBalance: a[9]
            })
        );
    }

    function _liquidation(uint256[] calldata a) private pure returns (uint256[] memory out) {
        DataTypes.ReserveConfigurationMap memory config;
        config.setLiquidationProtocolFee(a[0]);
        out = new uint256[](3);
        (out[0], out[1], out[2]) =
            LiquidationLogic._calculateAvailableCollateralToLiquidate(config, a[1], a[2], a[3], a[4], a[5], a[6], a[7]);
    }

    function _one(uint256 x) private pure returns (uint256[] memory out) {
        out = new uint256[](1);
        out[0] = x;
    }
}
