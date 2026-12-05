// SPDX-License-Identifier: GPL-2.0-or-later
pragma solidity 0.8.19;

import {Script} from "forge-std/Script.sol";
import {Market, MarketParams, Position} from "morpho-blue/interfaces/IMorpho.sol";
import {ErrorsLib} from "morpho-blue/libraries/ErrorsLib.sol";
import {MarketParamsLib} from "morpho-blue/libraries/MarketParamsLib.sol";
import {MathLib, WAD} from "morpho-blue/libraries/MathLib.sol";
import {SharesMathLib} from "morpho-blue/libraries/SharesMathLib.sol";
import {ConstantsLib} from "morpho-blue/periphery/adaptive-curve-irm/libraries/ConstantsLib.sol";
import {ScenarioEngine} from "../src/ScenarioEngine.sol";

/// @notice Writes vectors/market_scenarios.json from the real Morpho and AdaptiveCurveIrm.
/// Run from contracts/morpho/: `forge script script/GenerateScenarios.s.sol`. Deterministic.
/// Every step states the revert it expects ("" = none), and the steps that pin a case of the README's
/// coverage table also `require` the property, so a run that no longer covers it fails.
contract GenerateScenarios is Script, ScenarioEngine {
    using MathLib for uint256;
    using SharesMathLib for uint256;
    using MarketParamsLib for MarketParams;

    string private constant PATH = "vectors/market_scenarios.json";
    uint256 private constant T0 = 1_700_000_000;
    uint256 private constant PRICE_SCALE = 1e36;
    string private constant ALICE = "alice";
    string private constant BOB = "bob";
    string private constant BORROWER = "borrower";
    string private constant LIQUIDATOR = "liquidator";
    string private constant FEE_RECIPIENT = "feeRecipient";
    string private constant ORACLE = "oracle";

    function run() external {
        vm.writeFile(PATH, "");
        _open(5);
        _lifecycle();
        _healthBoundary();
        _cappedLifBadDebt();
        _twoMarkets();
        _rateBounds();
        _close();
    }

    function _emit(string memory line) internal override {
        vm.writeLine(PATH, line);
    }

    // ---------------------------------------------------------------- scenarios

    /// Every action on one AdaptiveCurveIrm market, fee shares, and the liquidity/collateral reverts.
    function _lifecycle() private {
        string memory m = "m";
        MarketSpec[] memory ms = new MarketSpec[](1);
        ms[0] = _spec(m, IRM_ADAPTIVE, 0.86e18);
        Balance[] memory bs = new Balance[](4);
        bs[0] = _bal(ALICE, "loan", 10_000e18);
        bs[1] = _bal(BOB, "loan", 10_000e18);
        bs[2] = _bal(BORROWER, "coll", 10_000e18);
        bs[3] = _bal(BORROWER, "loan", 1_000e18);
        _start("lifecycle_adaptive_irm", PRICE_SCALE, ms, bs);

        _ok("create-market", "createMarket", ALICE, _a(m));
        _expect(ErrorsLib.INCONSISTENT_INPUT, "supply-both-zero", "supply", ALICE, _a(m, "0", "0", ALICE));
        _ok("supply-assets", "supply", ALICE, _a(m, _u(1_000e18), "0", ALICE));
        _ok("supply-shares", "supply", BOB, _a(m, "0", _u(500e24), BOB));
        _ok("supply-collateral", "supplyCollateral", BORROWER, _a(m, _u(1_000e18), BORROWER));
        _ok("borrow-assets", "borrow", BORROWER, _a(m, _u(500e18), "0", BORROWER, BORROWER));
        _ok("borrow-shares", "borrow", BORROWER, _a(m, "0", _u(100e24), BORROWER, BORROWER));
        _ok("supply-more-collateral", "supplyCollateral", BORROWER, _a(m, _u(2_000e18), BORROWER));
        _expect(
            ErrorsLib.INSUFFICIENT_LIQUIDITY,
            "borrow-insufficient-liquidity",
            "borrow",
            BORROWER,
            _a(m, _u(1_000e18), "0", BORROWER, BORROWER)
        );
        _expect(
            ErrorsLib.INSUFFICIENT_LIQUIDITY,
            "withdraw-insufficient-liquidity",
            "withdraw",
            ALICE,
            _a(m, _u(1_000e18), "0", ALICE, ALICE)
        );
        _expect(
            ErrorsLib.INSUFFICIENT_COLLATERAL,
            "withdraw-collateral-insufficient",
            "withdrawCollateral",
            BORROWER,
            _a(m, _u(2_900e18), BORROWER, BORROWER)
        );
        _ok("set-fee", "setFee", OWNER, _a(m, _u(0.1e18)));
        _expect(ErrorsLib.ALREADY_SET, "set-fee-same", "setFee", OWNER, _a(m, _u(0.1e18)));
        _expect(ErrorsLib.MAX_FEE_EXCEEDED, "set-fee-above-max", "setFee", OWNER, _a(m, _u(0.25e18 + 1)));
        _expect(ErrorsLib.NOT_OWNER, "set-fee-not-owner", "setFee", ALICE, _a(m, _u(0.2e18)));
        _ok("warp-1-day", "warp", "", _a(_u(1 days)));
        _ok("accrue-fee-shares", "accrueInterest", ALICE, _a(m));
        require(_pos(m, FEE_RECIPIENT).supplyShares > 0, "fee shares");
        _ok("warp-30-days", "warp", "", _a(_u(30 days)));
        _ok("repay-assets", "repay", BORROWER, _a(m, _u(100e18), "0", BORROWER));
        _ok("repay-all-shares", "repay", BORROWER, _a(m, "0", _u(_pos(m, BORROWER).borrowShares), BORROWER));
        _ok(
            "fee-recipient-withdraws-shares",
            "withdraw",
            FEE_RECIPIENT,
            _a(m, "0", _u(_pos(m, FEE_RECIPIENT).supplyShares), FEE_RECIPIENT, FEE_RECIPIENT)
        );
        _ok("withdraw-assets", "withdraw", ALICE, _a(m, _u(1_000e18), "0", ALICE, ALICE));
        _ok("withdraw-all-shares", "withdraw", BOB, _a(m, "0", _u(500e24), BOB, BOB));
        _ok("withdraw-all-collateral", "withdrawCollateral", BORROWER, _a(m, _u(3_000e18), BORROWER, BORROWER));
        _end();
    }

    /// No-IRM market: borrow at exactly maxBorrow, a 5-year warp that accrues nothing, the first
    /// unhealthy price, and both liquidation modes with an uncapped LIF.
    function _healthBoundary() private {
        string memory m = "m";
        uint256 price = 1.5e36;
        uint256 collateral = 1_000e18 + 7;
        MarketSpec[] memory ms = new MarketSpec[](1);
        ms[0] = _spec(m, IRM_NONE, 0.86e18);
        Balance[] memory bs = new Balance[](3);
        bs[0] = _bal(ALICE, "loan", 10_000e18);
        bs[1] = _bal(BORROWER, "coll", collateral);
        bs[2] = _bal(LIQUIDATOR, "loan", 10_000e18);
        _start("health_boundary_no_irm", price, ms, bs);
        require(_lif(0.86e18) < 1.15e18, "LIF uncapped");

        _ok("create-market", "createMarket", ALICE, _a(m));
        _ok("supply-assets", "supply", ALICE, _a(m, _u(5_000e18), "0", ALICE));
        _ok("supply-collateral", "supplyCollateral", BORROWER, _a(m, _u(collateral), BORROWER));
        uint256 maxBorrow = collateral.mulDivDown(price, PRICE_SCALE).wMulDown(0.86e18);
        _expect(
            ErrorsLib.INSUFFICIENT_COLLATERAL,
            "borrow-max-plus-one",
            "borrow",
            BORROWER,
            _a(m, _u(maxBorrow + 1), "0", BORROWER, BORROWER)
        );
        _ok("borrow-exactly-max", "borrow", BORROWER, _a(m, _u(maxBorrow), "0", BORROWER, BORROWER));
        require(_borrowed(m, BORROWER) == maxBorrow, "borrowed == maxBorrow");
        _expect(
            ErrorsLib.HEALTHY_POSITION,
            "liquidate-at-boundary-healthy",
            "liquidate",
            LIQUIDATOR,
            _a(m, BORROWER, "1", "0")
        );
        _ok("warp-5-years", "warp", "", _a(_u(5 * 365 days)));
        _ok("accrue-no-irm", "accrueInterest", ALICE, _a(m));
        require(_mkt(m).totalBorrowAssets == maxBorrow, "no IRM, no interest");
        _expect(
            ErrorsLib.HEALTHY_POSITION,
            "liquidate-after-warp-healthy",
            "liquidate",
            LIQUIDATOR,
            _a(m, BORROWER, "0", "1")
        );
        _ok("set-price-first-unhealthy", "setPrice", "", _a(ORACLE, _u(_firstUnhealthyPrice(m, BORROWER, price))));
        _ok(
            "liquidate-repaid-shares-uncapped-lif",
            "liquidate",
            LIQUIDATOR,
            _a(m, BORROWER, "0", _u(_pos(m, BORROWER).borrowShares / 10))
        );
        _ok("set-price-drop", "setPrice", "", _a(ORACLE, _u(1.2e36)));
        _ok("liquidate-seized-assets-uncapped-lif", "liquidate", LIQUIDATOR, _a(m, BORROWER, _u(100e18), "0"));
        _expect(
            ErrorsLib.INSUFFICIENT_COLLATERAL,
            "withdraw-collateral-unhealthy",
            "withdrawCollateral",
            BORROWER,
            _a(m, "1", BORROWER, BORROWER)
        );
        _end();
    }

    /// LLTV 38.5%: the LIF is capped at 1.15; seizing more than the debt covers panics (borrow shares
    /// underflow); seizing all of the collateral turns the rest of the debt into bad debt.
    function _cappedLifBadDebt() private {
        string memory m = "m";
        MarketSpec[] memory ms = new MarketSpec[](1);
        ms[0] = _spec(m, IRM_ADAPTIVE, 0.385e18);
        Balance[] memory bs = new Balance[](3);
        bs[0] = _bal(ALICE, "loan", 10_000e18);
        bs[1] = _bal(BORROWER, "coll", 1_000e18);
        bs[2] = _bal(LIQUIDATOR, "loan", 10_000e18);
        _start("capped_lif_bad_debt", PRICE_SCALE, ms, bs);
        require(_lif(0.385e18) > 1.15e18, "LIF capped");

        _ok("create-market", "createMarket", ALICE, _a(m));
        _ok("supply-assets", "supply", ALICE, _a(m, _u(1_000e18), "0", ALICE));
        _ok("supply-collateral", "supplyCollateral", BORROWER, _a(m, _u(1_000e18), BORROWER));
        _ok("borrow-assets", "borrow", BORROWER, _a(m, _u(380e18), "0", BORROWER, BORROWER));
        _ok("warp-30-days", "warp", "", _a(_u(30 days)));
        _ok("accrue-interest", "accrueInterest", ALICE, _a(m));
        _ok("set-price-crash", "setPrice", "", _a(ORACLE, _u(0.4e36)));
        _ok("liquidate-capped-lif", "liquidate", LIQUIDATOR, _a(m, BORROWER, _u(100e18), "0"));
        _expect("Panic(17)", "liquidate-more-than-debt", "liquidate", LIQUIDATOR, _a(m, BORROWER, _u(2_000e18), "0"));
        uint256 supplyBefore = _mkt(m).totalSupplyAssets;
        _ok(
            "liquidate-all-collateral-bad-debt",
            "liquidate",
            LIQUIDATOR,
            _a(m, BORROWER, _u(_pos(m, BORROWER).collateral), "0")
        );
        Position memory p = _pos(m, BORROWER);
        require(p.collateral == 0 && p.borrowShares == 0 && _mkt(m).totalSupplyAssets < supplyBefore, "bad debt");
        _ok("warp-1-day", "warp", "", _a(_u(1 days)));
        _ok("accrue-no-borrow", "accrueInterest", ALICE, _a(m));
        _ok("withdraw-all-shares", "withdraw", ALICE, _a(m, "0", _u(_pos(m, ALICE).supplyShares), ALICE, ALICE));
        _end();
    }

    /// Two markets with the same loan token, collateral token and oracle, LLTV 86% and 62.5%: the same
    /// price makes one liquidatable and not the other, and one liquidator's capital runs out across both.
    function _twoMarkets() private {
        string memory hi = "m86";
        string memory lo = "m625";
        MarketSpec[] memory ms = new MarketSpec[](2);
        ms[0] = _spec(hi, IRM_ADAPTIVE, 0.86e18);
        ms[1] = _spec(lo, IRM_ADAPTIVE, 0.625e18);
        Balance[] memory bs = new Balance[](3);
        bs[0] = _bal(ALICE, "loan", 10_000e18);
        bs[1] = _bal(BORROWER, "coll", 2_000e18);
        bs[2] = _bal(LIQUIDATOR, "loan", 150e18);
        _start("two_markets_same_tokens", PRICE_SCALE, ms, bs);

        _ok("create-market-86", "createMarket", ALICE, _a(hi));
        _ok("create-market-625", "createMarket", ALICE, _a(lo));
        _ok("supply-86", "supply", ALICE, _a(hi, _u(1_000e18), "0", ALICE));
        _ok("supply-625", "supply", ALICE, _a(lo, _u(1_000e18), "0", ALICE));
        _ok("supply-collateral-86", "supplyCollateral", BORROWER, _a(hi, _u(1_000e18), BORROWER));
        _ok("supply-collateral-625", "supplyCollateral", BORROWER, _a(lo, _u(1_000e18), BORROWER));
        _ok("borrow-86", "borrow", BORROWER, _a(hi, _u(700e18), "0", BORROWER, BORROWER));
        _ok("borrow-625", "borrow", BORROWER, _a(lo, _u(560e18), "0", BORROWER, BORROWER));
        _ok("warp-10-days", "warp", "", _a(_u(10 days)));
        _ok("accrue-86", "accrueInterest", ALICE, _a(hi));
        _ok("accrue-625", "accrueInterest", ALICE, _a(lo));
        _ok("set-price-0.88", "setPrice", "", _a(ORACLE, _u(0.88e36)));
        _expect(ErrorsLib.HEALTHY_POSITION, "liquidate-86-healthy", "liquidate", LIQUIDATOR, _a(hi, BORROWER, "1", "0"));
        _ok(
            "liquidate-625-repaid-shares",
            "liquidate",
            LIQUIDATOR,
            _a(lo, BORROWER, "0", _u(_pos(lo, BORROWER).borrowShares / 6))
        );
        _ok("set-price-0.75", "setPrice", "", _a(ORACLE, _u(0.75e36)));
        _ok("liquidate-86-seized-assets", "liquidate", LIQUIDATOR, _a(hi, BORROWER, _u(60e18), "0"));
        _expect(
            ErrorsLib.TRANSFER_FROM_REVERTED,
            "liquidate-86-liquidator-out-of-capital",
            "liquidate",
            LIQUIDATOR,
            _a(hi, BORROWER, _u(100e18), "0")
        );
        _ok("warp-1-year", "warp", "", _a(_u(365 days)));
        _ok("accrue-86-after-year", "accrueInterest", ALICE, _a(hi));
        _ok("accrue-625-after-year", "accrueInterest", ALICE, _a(lo));
        _end();
    }

    /// Rate at target driven to its max (100% utilisation) and min (0%), then a 10-year warp at the
    /// max rate and a liquidation of the whole collateral that leaves bad debt.
    function _rateBounds() private {
        string memory full = "mFull";
        string memory idle = "mIdle";
        MarketSpec[] memory ms = new MarketSpec[](2);
        ms[0] = _spec(full, IRM_ADAPTIVE, 0.945e18);
        ms[1] = _spec(idle, IRM_ADAPTIVE, 0.86e18);
        Balance[] memory bs = new Balance[](3);
        bs[0] = _bal(ALICE, "loan", 10_000e18);
        bs[1] = _bal(BORROWER, "coll", 2_000e18);
        bs[2] = _bal(LIQUIDATOR, "loan", 3_000e18);
        _start("rate_at_target_bounds", PRICE_SCALE, ms, bs);

        _ok("create-market-full", "createMarket", ALICE, _a(full));
        _ok("create-market-idle", "createMarket", ALICE, _a(idle));
        _ok("supply-full", "supply", ALICE, _a(full, _u(1_000e18), "0", ALICE));
        _ok("supply-idle", "supply", ALICE, _a(idle, _u(1_000e18), "0", ALICE));
        _ok("supply-collateral-full", "supplyCollateral", BORROWER, _a(full, _u(2_000e18), BORROWER));
        _ok("borrow-all-liquidity", "borrow", BORROWER, _a(full, _u(1_000e18), "0", BORROWER, BORROWER));
        _ok("warp-60-days", "warp", "", _a(_u(60 days)));
        _ok("accrue-full-rate-at-max", "accrueInterest", ALICE, _a(full));
        require(_rateAtTarget(full) == ConstantsLib.MAX_RATE_AT_TARGET, "rate at target max");
        _ok("accrue-idle-rate-at-min", "accrueInterest", ALICE, _a(idle));
        require(_rateAtTarget(idle) == ConstantsLib.MIN_RATE_AT_TARGET, "rate at target min");
        _ok("warp-10-years", "warp", "", _a(_u(10 * 365 days)));
        _ok("accrue-full-after-10-years", "accrueInterest", ALICE, _a(full));
        _ok("liquidate-all-collateral-bad-debt", "liquidate", LIQUIDATOR, _a(full, BORROWER, _u(2_000e18), "0"));
        require(_pos(full, BORROWER).borrowShares == 0, "bad debt");
        _ok("warp-1-year-after-bad-debt", "warp", "", _a(_u(365 days)));
        _ok("accrue-full-orphan-borrow", "accrueInterest", ALICE, _a(full));
        _ok("accrue-idle-after-10-years", "accrueInterest", ALICE, _a(idle));
        require(_rateAtTarget(idle) == ConstantsLib.MIN_RATE_AT_TARGET, "rate at target stays min");
        _end();
    }

    // ---------------------------------------------------------------- helpers

    function _start(string memory name, uint256 price, MarketSpec[] memory ms, Balance[] memory bs) private {
        string[] memory accounts = new string[](5);
        (accounts[0], accounts[1], accounts[2], accounts[3], accounts[4]) =
        (ALICE, BOB, BORROWER, LIQUIDATOR, FEE_RECIPIENT);
        string[] memory tokens = new string[](2);
        (tokens[0], tokens[1]) = ("loan", "coll");
        Oracle[] memory oracles = new Oracle[](1);
        oracles[0] = Oracle({name: ORACLE, price: _u(price)});
        _begin(
            Setup({
                name: name,
                start: _u(T0),
                feeRecipient: FEE_RECIPIENT,
                accounts: accounts,
                tokens: tokens,
                oracles: oracles,
                markets: ms,
                balances: bs
            })
        );
    }

    function _ok(string memory name, string memory action, string memory sender, string[] memory a) private {
        _expect("", name, action, sender, a);
    }

    function _expect(
        string memory reason,
        string memory name,
        string memory action,
        string memory sender,
        string[] memory a
    ) private {
        string memory got = _do(name, action, sender, a);
        require(keccak256(bytes(got)) == keccak256(bytes(reason)), string.concat(name, ": reverted '", got, "'"));
    }

    /// Largest price below `healthy` at which the position is unhealthy (bisection; health is
    /// monotone in the price).
    function _firstUnhealthyPrice(string memory m, string memory who, uint256 healthy) private view returns (uint256) {
        uint256 borrowed = _borrowed(m, who);
        uint256 collateral = _pos(m, who).collateral;
        uint256 lltv = _params(m).lltv;
        uint256 lo;
        uint256 hi = healthy;
        while (hi - lo > 1) {
            uint256 mid = lo + (hi - lo) / 2;
            if (collateral.mulDivDown(mid, PRICE_SCALE).wMulDown(lltv) < borrowed) lo = mid;
            else hi = mid;
        }
        return lo;
    }

    function _lif(uint256 lltv) private pure returns (uint256) {
        return WAD.wDivDown(WAD - uint256(0.3e18).wMulDown(WAD - lltv));
    }

    function _borrowed(string memory m, string memory who) private view returns (uint256) {
        Market memory mk = _mkt(m);
        return uint256(_pos(m, who).borrowShares).toAssetsUp(mk.totalBorrowAssets, mk.totalBorrowShares);
    }

    function _pos(string memory m, string memory who) private view returns (Position memory) {
        return morpho.position(_params(m).id(), _addr(who));
    }

    function _mkt(string memory m) private view returns (Market memory) {
        return morpho.market(_params(m).id());
    }

    function _rateAtTarget(string memory m) private view returns (int256) {
        return irm.rateAtTarget(_params(m).id());
    }

    function _spec(string memory name, string memory irmName, uint256 lltv) private pure returns (MarketSpec memory) {
        return MarketSpec({
            name: name, loanToken: "loan", collateralToken: "coll", oracle: ORACLE, irm: irmName, lltv: _u(lltv)
        });
    }

    function _bal(string memory account, string memory token, uint256 amount) private pure returns (Balance memory) {
        return Balance({account: account, token: token, amount: _u(amount)});
    }

    function _u(uint256 x) private pure returns (string memory) {
        return vm.toString(x);
    }

    function _a(string memory a0) private pure returns (string[] memory r) {
        r = new string[](1);
        r[0] = a0;
    }

    function _a(string memory a0, string memory a1) private pure returns (string[] memory r) {
        r = new string[](2);
        (r[0], r[1]) = (a0, a1);
    }

    function _a(string memory a0, string memory a1, string memory a2) private pure returns (string[] memory r) {
        r = new string[](3);
        (r[0], r[1], r[2]) = (a0, a1, a2);
    }

    function _a(string memory a0, string memory a1, string memory a2, string memory a3)
        private
        pure
        returns (string[] memory r)
    {
        r = new string[](4);
        (r[0], r[1], r[2], r[3]) = (a0, a1, a2, a3);
    }

    function _a(string memory a0, string memory a1, string memory a2, string memory a3, string memory a4)
        private
        pure
        returns (string[] memory r)
    {
        r = new string[](5);
        (r[0], r[1], r[2], r[3], r[4]) = (a0, a1, a2, a3, a4);
    }
}
