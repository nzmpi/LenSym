// SPDX-License-Identifier: GPL-2.0-or-later
pragma solidity 0.8.19;

import {Vm} from "forge-std/Vm.sol";
import {Morpho} from "morpho-blue/Morpho.sol";
import {IMorpho, IMorphoBase, Market, MarketParams, Position} from "morpho-blue/interfaces/IMorpho.sol";
import {MarketParamsLib} from "morpho-blue/libraries/MarketParamsLib.sol";
import {AdaptiveCurveIrm} from "morpho-blue/periphery/adaptive-curve-irm/AdaptiveCurveIrm.sol";
import {ERC20Mock} from "morpho-blue-mocks/ERC20Mock.sol";
import {OracleMock} from "morpho-blue-mocks/OracleMock.sol";

/// @notice Runs market scenarios on the real `Morpho` and `AdaptiveCurveIrm` and writes them, one JSON
/// line at a time, in the format of vectors/README.md. The generator feeds it scenarios written in
/// Solidity; the test feeds it the same scenarios parsed back from the file and checks every line.
/// Accounts, tokens, oracles and markets are referred to by name only: addresses differ between
/// the generator and the test and never reach the file.
abstract contract ScenarioEngine {
    using MarketParamsLib for MarketParams;

    struct Oracle {
        string name;
        string price;
    }

    struct MarketSpec {
        string name;
        string loanToken;
        string collateralToken;
        string oracle;
        string irm;
        string lltv;
    }

    struct Balance {
        string account;
        string token;
        string amount;
    }

    struct Setup {
        string name;
        string start;
        string feeRecipient;
        string[] accounts;
        string[] tokens;
        Oracle[] oracles;
        MarketSpec[] markets;
        Balance[] balances;
    }

    Vm private constant VM = Vm(address(uint160(uint256(keccak256("hevm cheat code")))));
    string internal constant SOURCE = "morpho-org/morpho-blue e9df9fba6288dec1323ad10d57e915f9089098ec "
        "src/Morpho.sol, src/periphery/adaptive-curve-irm/AdaptiveCurveIrm.sol, test/mocks/ERC20Mock.sol, "
        "test/mocks/OracleMock.sol";
    string internal constant OWNER = "owner";
    string internal constant IRM_ADAPTIVE = "adaptiveCurve";
    string internal constant IRM_NONE = "none";

    IMorpho internal morpho;
    AdaptiveCurveIrm internal irm;
    string internal lastRevert;

    string[] private accounts;
    string[] private tokenNames;
    ERC20Mock[] private tokens;
    string[] private oracleNames;
    OracleMock[] private oracles;
    string[] private marketNames;
    MarketParams[] private markets;
    string private pending;
    uint256 private count;
    uint256 private done;

    /// Writes (generator) or checks (test) one line of the file.
    function _emit(string memory line) internal virtual;

    // ---------------------------------------------------------------- file layout

    function _open(uint256 n) internal {
        count = n;
        _emit("{");
        _emit(string.concat('  "source": "', SOURCE, '",'));
        _emit(string.concat('  "count": ', VM.toString(n), ","));
        _emit('  "scenarios": [');
    }

    function _close() internal {
        require(done == count, "scenario count");
        _emit("  ]");
        _emit("}");
    }

    /// Deploys a fresh Morpho, IRM, tokens and oracles, enables the IRMs and LLTVs, sets the fee
    /// recipient and balances, approves Morpho for every account and token, and writes the setup.
    function _begin(Setup memory s) internal {
        VM.warp(VM.parseUint(s.start));
        address owner = _addr(OWNER);
        morpho = IMorpho(address(new Morpho(owner)));
        irm = new AdaptiveCurveIrm(address(morpho));
        delete accounts;
        delete tokenNames;
        delete tokens;
        delete oracleNames;
        delete oracles;
        delete marketNames;
        delete markets;
        accounts = s.accounts;

        VM.startPrank(owner);
        morpho.enableIrm(address(irm));
        morpho.enableIrm(address(0));
        morpho.setFeeRecipient(_addr(s.feeRecipient));
        VM.stopPrank();

        for (uint256 i; i < s.tokens.length; i++) {
            tokenNames.push(s.tokens[i]);
            tokens.push(new ERC20Mock());
        }
        for (uint256 i; i < s.oracles.length; i++) {
            oracleNames.push(s.oracles[i].name);
            oracles.push(new OracleMock());
            oracles[i].setPrice(VM.parseUint(s.oracles[i].price));
        }
        for (uint256 i; i < s.markets.length; i++) {
            MarketSpec memory m = s.markets[i];
            uint256 lltv = VM.parseUint(m.lltv);
            if (!morpho.isLltvEnabled(lltv)) {
                VM.prank(owner);
                morpho.enableLltv(lltv);
            }
            bytes32 h = keccak256(bytes(m.irm));
            require(h == keccak256(bytes(IRM_ADAPTIVE)) || h == keccak256(bytes(IRM_NONE)), "unknown irm");
            marketNames.push(m.name);
            markets.push(
                MarketParams({
                    loanToken: address(_token(m.loanToken)),
                    collateralToken: address(_token(m.collateralToken)),
                    oracle: address(_oracle(m.oracle)),
                    irm: h == keccak256(bytes(IRM_NONE)) ? address(0) : address(irm),
                    lltv: lltv
                })
            );
        }
        for (uint256 i; i < s.balances.length; i++) {
            _token(s.balances[i].token).setBalance(_addr(s.balances[i].account), VM.parseUint(s.balances[i].amount));
        }
        for (uint256 i; i < accounts.length; i++) {
            for (uint256 t; t < tokens.length; t++) {
                VM.prank(_addr(accounts[i]));
                tokens[t].approve(address(morpho), type(uint256).max);
            }
        }

        _emit("    {");
        _emit(string.concat('      "name": "', s.name, '",'));
        _emit(string.concat('      "start": "', s.start, '",'));
        _emit(string.concat('      "feeRecipient": "', s.feeRecipient, '",'));
        _emit(string.concat('      "accounts": ', _strs(s.accounts), ","));
        _emit(string.concat('      "tokens": ', _strs(s.tokens), ","));
        string memory line = '      "oracles": [';
        for (uint256 i; i < s.oracles.length; i++) {
            line = string.concat(
                line, i == 0 ? "" : ", ", '{"name": "', s.oracles[i].name, '", "price": "', s.oracles[i].price, '"}'
            );
        }
        _emit(string.concat(line, "],"));
        line = '      "markets": [';
        for (uint256 i; i < s.markets.length; i++) {
            MarketSpec memory m = s.markets[i];
            line = string.concat(
                line,
                i == 0 ? "" : ", ",
                string.concat('{"name": "', m.name, '", "loanToken": "', m.loanToken, '", "collateralToken": "'),
                string.concat(m.collateralToken, '", "oracle": "', m.oracle, '", "irm": "', m.irm),
                string.concat('", "lltv": "', m.lltv, '"}')
            );
        }
        _emit(string.concat(line, "],"));
        line = '      "balances": [';
        for (uint256 i; i < s.balances.length; i++) {
            Balance memory b = s.balances[i];
            line = string.concat(
                line,
                i == 0 ? "" : ", ",
                string.concat('{"account": "', b.account, '", "token": "', b.token, '", "amount": "', b.amount, '"}')
            );
        }
        _emit(string.concat(line, "],"));
        _emit('      "steps": [');
    }

    function _end() internal {
        _emit(pending);
        pending = "";
        _emit("      ]");
        _emit(++done == count ? "    }" : "    },");
    }

    // ---------------------------------------------------------------- steps

    /// Runs one step and records it with the state after it. Returns the revert reason ("" if none).
    function _do(string memory name, string memory action, string memory sender, string[] memory a)
        internal
        returns (string memory reason)
    {
        bytes32 h = keccak256(bytes(action));
        string memory returned = "[]";
        if (h == keccak256("warp")) {
            VM.warp(block.timestamp + VM.parseUint(a[0]));
        } else if (h == keccak256("setPrice")) {
            _oracle(a[0]).setPrice(VM.parseUint(a[1]));
        } else {
            bytes memory data = _calldata(h, _params(a[0]), a);
            VM.prank(_addr(sender));
            (bool ok, bytes memory out) = address(morpho).call(data);
            if (!ok) {
                reason = _reason(out);
            } else if (out.length == 64) {
                (uint256 x, uint256 y) = abi.decode(out, (uint256, uint256));
                returned = string.concat('["', VM.toString(x), '", "', VM.toString(y), '"]');
            }
        }
        lastRevert = reason;

        string memory line = string.concat(
            string.concat('        {"name": "', name, '", "action": "', action, '", "sender": "', sender),
            string.concat('", "args": ', _strs(a), ', "returns": ', returned, ', "revert": "', reason),
            string.concat('", "state": ', _state(), "}")
        );
        if (bytes(pending).length > 0) _emit(string.concat(pending, ","));
        pending = line;
    }

    function _calldata(bytes32 h, MarketParams memory p, string[] memory a) private view returns (bytes memory) {
        if (h == keccak256("createMarket")) return abi.encodeCall(IMorphoBase.createMarket, (p));
        if (h == keccak256("accrueInterest")) return abi.encodeCall(IMorphoBase.accrueInterest, (p));
        if (h == keccak256("setFee")) return abi.encodeCall(IMorphoBase.setFee, (p, VM.parseUint(a[1])));
        if (h == keccak256("supply")) {
            return abi.encodeCall(IMorphoBase.supply, (p, VM.parseUint(a[1]), VM.parseUint(a[2]), _addr(a[3]), ""));
        }
        if (h == keccak256("withdraw")) {
            return
                abi.encodeCall(
                    IMorphoBase.withdraw, (p, VM.parseUint(a[1]), VM.parseUint(a[2]), _addr(a[3]), _addr(a[4]))
                );
        }
        if (h == keccak256("borrow")) {
            return
                abi.encodeCall(
                    IMorphoBase.borrow, (p, VM.parseUint(a[1]), VM.parseUint(a[2]), _addr(a[3]), _addr(a[4]))
                );
        }
        if (h == keccak256("repay")) {
            return abi.encodeCall(IMorphoBase.repay, (p, VM.parseUint(a[1]), VM.parseUint(a[2]), _addr(a[3]), ""));
        }
        if (h == keccak256("supplyCollateral")) {
            return abi.encodeCall(IMorphoBase.supplyCollateral, (p, VM.parseUint(a[1]), _addr(a[2]), ""));
        }
        if (h == keccak256("withdrawCollateral")) {
            return abi.encodeCall(IMorphoBase.withdrawCollateral, (p, VM.parseUint(a[1]), _addr(a[2]), _addr(a[3])));
        }
        if (h == keccak256("liquidate")) {
            return abi.encodeCall(IMorphoBase.liquidate, (p, _addr(a[1]), VM.parseUint(a[2]), VM.parseUint(a[3]), ""));
        }
        revert("unknown action");
    }

    /// `Error(string)` gives its string; `Panic(uint256)` gives "Panic(<code in decimal>)".
    function _reason(bytes memory err) private pure returns (string memory) {
        require(err.length >= 4, "revert without reason");
        bytes4 selector = bytes4(err);
        bytes memory body = new bytes(err.length - 4);
        for (uint256 i; i < body.length; i++) {
            body[i] = err[i + 4];
        }
        if (selector == bytes4(keccak256("Error(string)"))) return abi.decode(body, (string));
        if (selector == bytes4(keccak256("Panic(uint256)"))) {
            return string.concat("Panic(", VM.toString(abi.decode(body, (uint256))), ")");
        }
        revert("unknown revert");
    }

    // ---------------------------------------------------------------- state

    function _state() private view returns (string memory s) {
        s = string.concat('{"timestamp": "', VM.toString(block.timestamp), '", "markets": [');
        for (uint256 i; i < markets.length; i++) {
            MarketParams memory p = markets[i];
            Market memory m = morpho.market(p.id());
            int256 rate = p.irm == address(0) ? int256(0) : irm.rateAtTarget(p.id());
            s = string.concat(
                s,
                i == 0 ? "" : ", ",
                string.concat(
                    '{"market": "', marketNames[i], '", "totalSupplyAssets": "', VM.toString(m.totalSupplyAssets)
                ),
                string.concat(
                    '", "totalSupplyShares": "', VM.toString(m.totalSupplyShares), '", "totalBorrowAssets": "'
                ),
                string.concat(
                        VM.toString(m.totalBorrowAssets), '", "totalBorrowShares": "', VM.toString(m.totalBorrowShares)
                    ),
                string.concat('", "lastUpdate": "', VM.toString(m.lastUpdate), '", "fee": "', VM.toString(m.fee)),
                string.concat('", "rateAtTarget": "', VM.toString(rate), '"}')
            );
        }
        s = string.concat(s, '], "positions": [');
        for (uint256 i; i < markets.length; i++) {
            for (uint256 j; j < accounts.length; j++) {
                Position memory p = morpho.position(markets[i].id(), _addr(accounts[j]));
                s = string.concat(
                    s,
                    i + j == 0 ? "" : ", ",
                    string.concat(
                        '{"market": "', marketNames[i], '", "account": "', accounts[j], '", "supplyShares": "'
                    ),
                    string.concat(VM.toString(p.supplyShares), '", "borrowShares": "', VM.toString(p.borrowShares)),
                    string.concat('", "collateral": "', VM.toString(p.collateral), '"}')
                );
            }
        }
        s = string.concat(s, '], "balances": [');
        for (uint256 t; t < tokens.length; t++) {
            for (uint256 j; j <= accounts.length; j++) {
                string memory who = j == accounts.length ? "morpho" : accounts[j];
                s = string.concat(
                    s,
                    t + j == 0 ? "" : ", ",
                    string.concat('{"account": "', who, '", "token": "', tokenNames[t], '", "amount": "'),
                    string.concat(VM.toString(tokens[t].balanceOf(_addr(who))), '"}')
                );
            }
        }
        s = string.concat(s, "]}");
    }

    // ---------------------------------------------------------------- lookups

    /// "morpho" is the Morpho contract; any other name is a fixed address derived from it.
    function _addr(string memory name) internal view returns (address) {
        if (keccak256(bytes(name)) == keccak256("morpho")) return address(morpho);
        return address(uint160(uint256(keccak256(abi.encodePacked("lensym-morpho account ", name)))));
    }

    function _params(string memory name) internal view returns (MarketParams memory) {
        for (uint256 i; i < marketNames.length; i++) {
            if (keccak256(bytes(marketNames[i])) == keccak256(bytes(name))) return markets[i];
        }
        revert(string.concat("unknown market ", name));
    }

    function _token(string memory name) private view returns (ERC20Mock) {
        for (uint256 i; i < tokenNames.length; i++) {
            if (keccak256(bytes(tokenNames[i])) == keccak256(bytes(name))) return tokens[i];
        }
        revert(string.concat("unknown token ", name));
    }

    function _oracle(string memory name) private view returns (OracleMock) {
        for (uint256 i; i < oracleNames.length; i++) {
            if (keccak256(bytes(oracleNames[i])) == keccak256(bytes(name))) return oracles[i];
        }
        revert(string.concat("unknown oracle ", name));
    }

    function _strs(string[] memory a) private pure returns (string memory s) {
        s = "[";
        for (uint256 i; i < a.length; i++) {
            s = string.concat(s, i == 0 ? '"' : ', "', a[i], '"');
        }
        s = string.concat(s, "]");
    }
}
