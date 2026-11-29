// SPDX-License-Identifier: BUSL-1.1
pragma solidity 0.8.27;

import {Test, Vm} from "forge-std/Test.sol";
import {SafeCast} from "openzeppelin-contracts/contracts/utils/math/SafeCast.sol";
import {IERC20Metadata} from "openzeppelin-contracts/contracts/token/ERC20/extensions/IERC20Metadata.sol";
import {IPool} from "aave-v3-origin/interfaces/IPool.sol";
import {IPoolConfigurator} from "aave-v3-origin/interfaces/IPoolConfigurator.sol";
import {IAaveOracle} from "aave-v3-origin/interfaces/IAaveOracle.sol";
import {IAToken} from "aave-v3-origin/interfaces/IAToken.sol";
import {IScaledBalanceToken} from "aave-v3-origin/interfaces/IScaledBalanceToken.sol";
import {IDefaultInterestRateStrategyV2} from "aave-v3-origin/interfaces/IDefaultInterestRateStrategyV2.sol";
import {DataTypes} from "aave-v3-origin/protocol/libraries/types/DataTypes.sol";
import {UserConfiguration} from "aave-v3-origin/protocol/libraries/configuration/UserConfiguration.sol";
import {ACLManager} from "aave-v3-origin/protocol/configuration/ACLManager.sol";
import {WETH9} from "aave-v3-origin/dependencies/weth/WETH9.sol";
import {MockAggregator} from "aave-v3-origin/mocks/oracle/CLAggregators/MockAggregator.sol";
import {IAaveV3ConfigEngine} from "aave-v3-origin/extensions/v3-config-engine/IAaveV3ConfigEngine.sol";
import {
    Roles,
    MarketConfig,
    DeployFlags,
    MarketReport
} from "../lib/aave-v3-origin/src/deployments/interfaces/IMarketReportTypes.sol";
import {DefaultMarketInput} from "../lib/aave-v3-origin/src/deployments/inputs/DefaultMarketInput.sol";
import {
    AaveV3BatchOrchestration
} from "../lib/aave-v3-origin/src/deployments/projects/aave-v3-batched/AaveV3BatchOrchestration.sol";
import {AaveV3TestListing} from "../lib/aave-v3-origin/tests/mocks/AaveV3TestListing.sol";

/// @notice Runs Pool scenarios on a full aave-v3-origin v3.7.0 testnet market and serialises what
/// the Pool reports after each step. Shared by script/GeneratePoolVectors.s.sol and the replay test.
abstract contract PoolRunner is Test, DefaultMarketInput {
    using UserConfiguration for DataTypes.UserConfigurationMap;

    struct Step {
        uint256 timestamp;
        string action;
        uint256[] args;
    }

    uint256 internal constant T0 = 1_700_000_000;
    uint256 internal constant USERS = 3;
    // Wallets are not modelled: users are topped up to this before supply, repay and liquidationCall.
    uint256 private constant WALLET = 1e36;

    IPool internal pool;
    IPoolConfigurator private configurator;
    IAaveOracle private oracle;
    address private admin;
    address[] internal assets;
    address[USERS] internal users;
    uint256 private snapshot;

    /// Same steps as aave's TestnetProcedures.deployAaveV3TestnetAssets, minus its
    /// detectFoundryLibrariesAndDelete() check, which needs ffi (it greps a local .env).
    function _deployMarket() internal {
        vm.warp(T0);
        admin = makeAddr("POOL_ADMIN");
        (Roles memory roles, MarketConfig memory config, DeployFlags memory flags, MarketReport memory deployed) =
            _getMarketInput(admin);
        // The create2 factory, etched exactly as TestnetProcedures does.
        vm.etch(
            0x914d7Fec6aaC8cd542e72Bca78B30650d45643d7,
            hex"7fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffe03601600081602082378035828234f58015156039578182fd5b8082525050506014600cf3"
        );
        address weth = address(new WETH9());
        config.wrappedNativeToken = weth;
        vm.startPrank(admin);
        MarketReport memory r = AaveV3BatchOrchestration.deployAaveV3(admin, roles, config, flags, deployed);
        vm.stopPrank();
        AaveV3TestListing listing = new AaveV3TestListing(IAaveV3ConfigEngine(r.configEngine), admin, weth, r);
        vm.prank(admin);
        ACLManager(r.aclManager).addPoolAdmin(address(listing));
        listing.execute();

        pool = IPool(r.poolProxy);
        configurator = IPoolConfigurator(r.poolConfiguratorProxy);
        oracle = IAaveOracle(r.aaveOracle);
        assets = pool.getReservesList(); // index = Aave reserve id: USDX, WBTC, WETH
        for (uint256 u; u < USERS; u++) {
            users[u] = makeAddr(string.concat("user", vm.toString(u)));
            for (uint256 r_; r_ < assets.length; r_++) {
                vm.prank(users[u]);
                IERC20Metadata(assets[r_]).approve(address(pool), type(uint256).max);
            }
        }
        snapshot = vm.snapshotState();
    }

    /// Resets to the freshly deployed market and applies one config row per reserve, in the order
    /// documented in vectors/README.md (decimals is checked, not set: it is fixed by the token).
    function _startScenario(uint256[][] memory cfg) internal {
        vm.revertToState(snapshot);
        require(cfg.length == assets.length, "PoolRunner: one config per reserve");
        for (uint256 r; r < cfg.length; r++) {
            uint256[] memory c = cfg[r];
            address a = assets[r];
            require(c[0] == IERC20Metadata(a).decimals(), "PoolRunner: decimals");
            vm.startPrank(admin);
            configurator.configureReserveAsCollateral(a, c[2], c[3], c[4]);
            configurator.setReserveFactor(a, c[5]);
            configurator.setLiquidationProtocolFee(a, c[6]);
            configurator.setReserveInterestRateData(
                a,
                abi.encode(
                    IDefaultInterestRateStrategyV2.InterestRateData({
                        optimalUsageRatio: SafeCast.toUint16(c[7]),
                        baseVariableBorrowRate: SafeCast.toUint32(c[8]),
                        variableRateSlope1: SafeCast.toUint32(c[9]),
                        variableRateSlope2: SafeCast.toUint32(c[10])
                    })
                )
            );
            vm.stopPrank();
            _setPrice(r, c[1]);
        }
    }

    /// Runs one step and returns its JSON object (one line), including the Pool state after it.
    function _runStep(Step memory s) internal returns (string memory line) {
        vm.warp(s.timestamp);
        line = string.concat(
            '{"timestamp": "', vm.toString(s.timestamp), '", "action": "', s.action, '", "args": ', _strs(s.args)
        );
        (bool ok, bytes memory ret, uint256[] memory out) = _execute(s.action, s.args);
        if (ok) {
            line = string.concat(line, ', "reverts": false, "error": "", "outputs": ', _strs(out));
        } else {
            line = string.concat(line, ', "reverts": true, "error": "', _errorName(ret), '", "outputs": []');
        }
        line = string.concat(line, ', "reserves": ', _reservesJson(), ', "users": ', _usersJson(), "}");
    }

    /// Pool calls go through a low-level call so a revert is captured with its data (a try on a
    /// self-call would need address(this), which forge script rejects).
    function _execute(string memory action, uint256[] memory a)
        private
        returns (bool ok, bytes memory ret, uint256[] memory out)
    {
        bytes32 h = keccak256(bytes(action));
        if (h == keccak256("setPrice")) {
            _setPrice(a[0], a[1]);
            return (true, ret, out);
        }
        if (h == keccak256("liquidationCall")) return _liquidate(a);
        address user = users[a[0]];
        address asset = assets[a[1]];
        bytes memory data;
        if (h == keccak256("supply")) {
            deal(asset, user, WALLET);
            data = abi.encodeCall(IPool.supply, (asset, a[2], user, 0));
        } else if (h == keccak256("borrow")) {
            data = abi.encodeCall(IPool.borrow, (asset, a[2], 2, 0, user));
        } else if (h == keccak256("withdraw")) {
            data = abi.encodeCall(IPool.withdraw, (asset, a[2], user));
            out = new uint256[](1);
        } else if (h == keccak256("repay")) {
            deal(asset, user, WALLET);
            data = abi.encodeCall(IPool.repay, (asset, a[2], 2, user));
            out = new uint256[](1);
        } else {
            revert("PoolRunner: unknown action");
        }
        vm.prank(user);
        (ok, ret) = address(pool).call(data);
        if (ok && out.length == 1) out[0] = abi.decode(ret, (uint256));
    }

    /// args: liquidator, borrower, collateral reserve, debt reserve, debtToCover.
    /// outputs: debt repaid and collateral received (LiquidationCall event), protocol fee (the
    /// collateral aToken Transfer from the borrower to the treasury, 0 if none).
    function _liquidate(uint256[] memory a) private returns (bool ok, bytes memory ret, uint256[] memory out) {
        address borrower = users[a[1]];
        address collateral = assets[a[2]];
        address debt = assets[a[3]];
        deal(debt, users[a[0]], WALLET);
        address aToken = pool.getReserveAToken(collateral);
        address treasury = IAToken(aToken).RESERVE_TREASURY_ADDRESS();
        vm.recordLogs();
        vm.prank(users[a[0]]);
        (ok, ret) = address(pool).call(abi.encodeCall(IPool.liquidationCall, (collateral, debt, borrower, a[4], false)));
        Vm.Log[] memory logs = vm.getRecordedLogs();
        if (!ok) return (ok, ret, out);
        out = new uint256[](3);
        for (uint256 i; i < logs.length; i++) {
            Vm.Log memory l = logs[i];
            if (l.emitter == address(pool) && l.topics[0] == IPool.LiquidationCall.selector) {
                (out[0], out[1]) = abi.decode(l.data, (uint256, uint256));
            } else if (
                l.emitter == aToken && l.topics[0] == keccak256("Transfer(address,address,uint256)")
                    && l.topics[1] == bytes32(uint256(uint160(borrower)))
                    && l.topics[2] == bytes32(uint256(uint160(treasury)))
            ) {
                out[2] = abi.decode(l.data, (uint256));
            }
        }
    }

    function _setPrice(uint256 reserve, uint256 price) private {
        address[] memory a = new address[](1);
        address[] memory s = new address[](1);
        a[0] = assets[reserve];
        s[0] = address(new MockAggregator(SafeCast.toInt256(price)));
        vm.prank(admin);
        oracle.setAssetSources(a, s);
    }

    function _reservesJson() private view returns (string memory j) {
        j = "[";
        for (uint256 r; r < assets.length; r++) {
            DataTypes.ReserveDataLegacy memory d = pool.getReserveData(assets[r]);
            address treasury = IAToken(d.aTokenAddress).RESERVE_TREASURY_ADDRESS();
            j = string.concat(
                j,
                r == 0 ? "{" : ", {",
                string.concat(
                    _kv("liquidityIndex", d.liquidityIndex, true),
                    _kv("variableBorrowIndex", d.variableBorrowIndex, false),
                    _kv("currentLiquidityRate", d.currentLiquidityRate, false),
                    _kv("currentVariableBorrowRate", d.currentVariableBorrowRate, false),
                    _kv("lastUpdateTimestamp", d.lastUpdateTimestamp, false),
                    _kv("accruedToTreasury", d.accruedToTreasury, false)
                ),
                string.concat(
                    _kv("virtualUnderlyingBalance", pool.getVirtualUnderlyingBalance(assets[r]), false),
                    _kv("deficit", pool.getReserveDeficit(assets[r]), false),
                    _kv("scaledATokenSupply", IScaledBalanceToken(d.aTokenAddress).scaledTotalSupply(), false),
                    _kv("scaledDebtSupply", IScaledBalanceToken(d.variableDebtTokenAddress).scaledTotalSupply(), false),
                    _kv("treasuryScaledAToken", IScaledBalanceToken(d.aTokenAddress).scaledBalanceOf(treasury), false)
                ),
                "}"
            );
        }
        j = string.concat(j, "]");
    }

    function _usersJson() private view returns (string memory j) {
        j = "[";
        for (uint256 u; u < USERS; u++) {
            j = string.concat(
                j, u == 0 ? "{" : ", {", _accountJson(users[u]), ', "positions": ', _positionsJson(users[u]), "}"
            );
        }
        j = string.concat(j, "]");
    }

    function _accountJson(address user) private view returns (string memory) {
        (uint256 coll, uint256 debt, uint256 avail, uint256 lt, uint256 ltv, uint256 hf) = pool.getUserAccountData(user);
        return string.concat(
            _kv("totalCollateralBase", coll, true),
            _kv("totalDebtBase", debt, false),
            _kv("availableBorrowsBase", avail, false),
            _kv("currentLiquidationThreshold", lt, false),
            _kv("ltv", ltv, false),
            _kv("healthFactor", hf, false)
        );
    }

    function _positionsJson(address user) private view returns (string memory j) {
        DataTypes.UserConfigurationMap memory cfg = pool.getUserConfiguration(user);
        j = "[";
        for (uint256 r; r < assets.length; r++) {
            DataTypes.ReserveDataLegacy memory d = pool.getReserveData(assets[r]);
            j = string.concat(
                j,
                r == 0 ? "{" : ", {",
                _kv("scaledAToken", IScaledBalanceToken(d.aTokenAddress).scaledBalanceOf(user), true),
                _kv("scaledDebt", IScaledBalanceToken(d.variableDebtTokenAddress).scaledBalanceOf(user), false),
                ', "collateral": ',
                cfg.isUsingAsCollateral(r) ? "true" : "false",
                "}"
            );
        }
        j = string.concat(j, "]");
    }

    /// Strict revert check: only the Pool's own errors for the features LenSym models, and the
    /// Panic/empty reverts of Aave's maths. Anything else (e.g. a runner bug) aborts the run.
    function _errorName(bytes memory err) private pure returns (string memory) {
        if (err.length == 0) return "EmptyRevert";
        if (keccak256(err) == keccak256(abi.encodeWithSignature("Panic(uint256)", 0x11))) return "Panic(0x11)";
        if (keccak256(err) == keccak256(abi.encodeWithSignature("Panic(uint256)", 0x12))) return "Panic(0x12)";
        string[22] memory names = [
            "InvalidAmount",
            "ReserveInactive",
            "ReserveFrozen",
            "ReservePaused",
            "BorrowingNotEnabled",
            "NotEnoughAvailableUserBalance",
            "HealthFactorLowerThanLiquidationThreshold",
            "CollateralCannotCoverNewBorrow",
            "NoDebtOfSelectedType",
            "NoExplicitAmountToRepayOnBehalf",
            "UnderlyingBalanceZero",
            "HealthFactorNotBelowThreshold",
            "CollateralCannotBeLiquidated",
            "SpecifiedCurrencyNotBorrowedByUser",
            "LtvValidationFailed",
            "UserHasAssetWithZeroLtv",
            "InvalidMintAmount",
            "InvalidBurnAmount",
            "MustNotLeaveDust",
            "SelfLiquidation",
            "BorrowCapExceeded",
            "SupplyCapExceeded"
        ];
        if (err.length == 4) {
            for (uint256 i; i < names.length; i++) {
                // forge-lint: disable-next-line(unsafe-typecast)
                if (bytes4(err) == bytes4(keccak256(bytes(string.concat(names[i], "()"))))) return names[i];
            }
        }
        revert(string.concat("PoolRunner: not an Aave revert: ", vm.toString(err)));
    }

    function _kv(string memory k, uint256 v, bool first) private pure returns (string memory) {
        return string.concat(first ? '"' : ', "', k, '": "', vm.toString(v), '"');
    }

    function _strs(uint256[] memory x) internal pure returns (string memory s) {
        s = "[";
        for (uint256 i; i < x.length; i++) {
            s = string.concat(s, i == 0 ? '"' : ', "', vm.toString(x[i]), '"');
        }
        s = string.concat(s, "]");
    }
}
