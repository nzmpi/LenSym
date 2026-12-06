//! Replays `contracts/morpho/vectors/market_scenarios.json` (the real Morpho and
//! AdaptiveCurveIrm at morpho-blue e9df9fba, see its README) through [`Morpho`]: after every step
//! the revert reason, the returns, and every recorded `Market`, `rateAtTarget`, `Position` and
//! token balance must match exactly.
//!
//! The model holds no wallets: token balances come from a ledger here that moves the amounts
//! the model returns, as Morpho's transfers would, so they check the returns against the
//! recorded balances. This harness, not the model, raises `not owner` (the model has no owner)
//! and `transferFrom reverted` (an account's ledger balance is short).

use std::collections::BTreeMap;
use std::path::PathBuf;

use lensym_morpho::{Error, Irm, MarketParams, Morpho, U256};
use serde_json::Value;

const FILE: &str = "../../../contracts/morpho/vectors/market_scenarios.json";

fn num(v: &Value) -> U256 {
    v.as_str().unwrap().parse().unwrap()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

/// `int256` base-10 strings as raw 256 bits (two's complement).
fn raw(v: &Value) -> U256 {
    match s(v).strip_prefix('-') {
        Some(m) => m.parse::<U256>().unwrap().wrapping_neg(),
        None => num(v),
    }
}

/// The recorded revert strings the model's error can be (README of the vectors).
fn revert_strings(e: Error) -> &'static [&'static str] {
    match e {
        Error::Math => &["Panic(17)", "Panic(18)"],
        Error::InconsistentInput => &["inconsistent input"],
        Error::InsufficientLiquidity => &["insufficient liquidity"],
        Error::InsufficientCollateral => &["insufficient collateral"],
        Error::AlreadySet => &["already set"],
        Error::MaxFeeExceeded => &["max fee exceeded"],
        Error::HealthyPosition => &["position is healthy"],
        Error::ZeroAssets => &["zero assets"],
        Error::MaxUint128Exceeded => &["max uint128 exceeded"],
        Error::MaxLltvExceeded => &["max LLTV exceeded"],
        Error::UnknownReserve => &["market not created"],
        other => panic!("not a Morpho error: {other:?}"),
    }
}

/// Compares every field of a recorded object with `actual(key)`; an unknown key fails, so
/// nothing recorded goes unchecked.
fn check_object(ctx: &str, expected: &Value, actual: impl Fn(&str) -> Option<String>) {
    for (k, v) in expected.as_object().unwrap() {
        let got = actual(k).unwrap_or_else(|| panic!("{ctx}: unchecked field {k}"));
        assert_eq!(got, s(v), "{ctx}.{k}");
    }
}

/// A token transfer a successful step makes.
struct Transfer {
    token: String,
    from: String,
    to: String,
    amount: U256,
    /// `transferFrom` by Morpho (can fail on the payer's balance), else Morpho's `transfer`.
    pull: bool,
}

struct Replay<'a> {
    model: Morpho,
    now: u64,
    accounts: Vec<&'a str>,
    tokens: Vec<&'a str>,
    oracles: BTreeMap<&'a str, U256>,
    /// Market name to its params, oracle and, once created, model id.
    markets: BTreeMap<&'a str, (MarketParams, &'a str, Option<usize>)>,
    /// (account, token) to balance; `morpho` is the contract.
    balances: BTreeMap<(String, String), U256>,
}

impl<'a> Replay<'a> {
    fn new(scenario: &'a Value) -> Self {
        let names =
            |k: &str| -> Vec<&'a str> { scenario[k].as_array().unwrap().iter().map(s).collect() };
        let (accounts, tokens) = (names("accounts"), names("tokens"));
        let index = |list: &[&str], name: &str| list.iter().position(|&x| x == name).unwrap();
        let oracles = scenario["oracles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| (s(&o["name"]), num(&o["price"])))
            .collect();
        let markets = scenario["markets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                let irm = match s(&m["irm"]) {
                    "adaptiveCurve" => Irm::AdaptiveCurve,
                    "none" => Irm::None,
                    other => panic!("irm {other}"),
                };
                let params = MarketParams {
                    loan_token: index(&tokens, s(&m["loanToken"])),
                    collateral_token: index(&tokens, s(&m["collateralToken"])),
                    irm,
                    lltv: num(&m["lltv"]),
                    // Unused: these vectors pass the oracle price to the calls.
                    loan_decimals: 18,
                    collateral_decimals: 18,
                };
                (s(&m["name"]), (params, s(&m["oracle"]), None))
            })
            .collect();
        let balances = scenario["balances"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                let key = (s(&b["account"]).to_string(), s(&b["token"]).to_string());
                (key, num(&b["amount"]))
            })
            .collect();
        let fee_recipient = index(&accounts, s(&scenario["feeRecipient"])) as u32;
        Self {
            model: Morpho::new(fee_recipient),
            now: s(&scenario["start"]).parse().unwrap(),
            accounts,
            tokens,
            oracles,
            markets,
            balances,
        }
    }

    fn account(&self, name: &Value) -> u32 {
        self.accounts.iter().position(|&a| a == s(name)).unwrap() as u32
    }

    fn balance(&self, account: &str, token: &str) -> U256 {
        let key = (account.to_string(), token.to_string());
        self.balances.get(&key).copied().unwrap_or_default()
    }

    /// Runs one step on the model. `Ok((returns, transfers))`, or the revert string.
    fn run(&mut self, step: &Value) -> Result<(Vec<U256>, Vec<Transfer>), String> {
        let (action, sender, args) = (s(&step["action"]), s(&step["sender"]), &step["args"]);
        let arg = |i: usize| num(&args[i]);
        match action {
            "warp" => {
                self.now += u64::try_from(arg(0)).unwrap();
                return Ok((vec![], vec![]));
            }
            "setPrice" => {
                *self.oracles.get_mut(s(&args[0])).unwrap() = arg(1);
                return Ok((vec![], vec![]));
            }
            "setFee" if sender != "owner" => return Err("not owner".into()),
            _ => {}
        }
        let name = s(&args[0]);
        let (params, oracle, id) = self.markets[name];
        if action == "createMarket" {
            let id = self.model.create_market(self.now, params).map_err(err)?;
            self.markets.get_mut(name).unwrap().2 = Some(id);
            return Ok((vec![], vec![]));
        }
        let id = id.expect("market created");
        let (now, price) = (self.now, self.oracles[oracle]);
        let (loan, coll) = (
            self.tokens[params.loan_token].to_string(),
            self.tokens[params.collateral_token].to_string(),
        );
        // Authorization is not modelled: every vector acts on the sender's own position.
        let accounts = &self.accounts;
        let who = |i: usize| accounts.iter().position(|&a| a == s(&args[i])).unwrap() as u32;
        let own = |i: usize| {
            assert_eq!(s(&args[i]), sender, "{}: onBehalf/receiver", step["name"]);
            who(i)
        };
        let t = |token: &str, from: &str, to: &str, amount, pull| Transfer {
            token: token.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            amount,
            pull,
        };
        let m = &mut self.model;
        Ok(match action {
            "supply" => {
                let (a, sh) = m.supply(now, id, arg(1), arg(2), own(3)).map_err(err)?;
                (vec![a, sh], vec![t(&loan, sender, "morpho", a, true)])
            }
            "withdraw" => {
                own(4);
                let (a, sh) = m.withdraw(now, id, arg(1), arg(2), own(3)).map_err(err)?;
                (vec![a, sh], vec![t(&loan, "morpho", sender, a, false)])
            }
            "borrow" => {
                own(4);
                let (a, sh) = m
                    .borrow(now, id, arg(1), arg(2), own(3), price)
                    .map_err(err)?;
                (vec![a, sh], vec![t(&loan, "morpho", sender, a, false)])
            }
            "repay" => {
                let (a, sh) = m.repay(now, id, arg(1), arg(2), own(3)).map_err(err)?;
                (vec![a, sh], vec![t(&loan, sender, "morpho", a, true)])
            }
            "supplyCollateral" => {
                m.supply_collateral(id, arg(1), own(2)).map_err(err)?;
                (vec![], vec![t(&coll, sender, "morpho", arg(1), true)])
            }
            "withdrawCollateral" => {
                own(3);
                m.withdraw_collateral(now, id, arg(1), own(2), price)
                    .map_err(err)?;
                (vec![], vec![t(&coll, "morpho", sender, arg(1), false)])
            }
            "liquidate" => {
                let l = m
                    .liquidate(now, id, who(1), arg(2), arg(3), price)
                    .map_err(err)?;
                // Morpho L410 then L414.
                let (seized, repaid) = (l.seized_assets, l.repaid_assets);
                (
                    vec![seized, repaid],
                    vec![
                        t(&coll, "morpho", sender, seized, false),
                        t(&loan, sender, "morpho", repaid, true),
                    ],
                )
            }
            "setFee" => {
                m.set_fee(now, id, arg(1)).map_err(err)?;
                (vec![], vec![])
            }
            "accrueInterest" => {
                m.accrue_interest(now, id).map_err(err)?;
                (vec![], vec![])
            }
            other => panic!("unknown action {other}"),
        })
    }

    /// Moves `transfers` in order; on a short `transferFrom` restores the balances and fails.
    fn transfer(&mut self, transfers: &[Transfer]) -> Result<(), String> {
        let before = self.balances.clone();
        for x in transfers {
            let from = self.balance(&x.from, &x.token);
            let Some(left) = from.checked_sub(x.amount) else {
                assert!(
                    x.pull,
                    "Morpho's own transfer of {} {} is short",
                    x.amount, x.token
                );
                self.balances = before;
                return Err("transferFrom reverted".into());
            };
            self.balances
                .insert((x.from.clone(), x.token.clone()), left);
            let to = self.balance(&x.to, &x.token);
            self.balances
                .insert((x.to.clone(), x.token.clone()), to + x.amount);
        }
        Ok(())
    }

    /// Checks every recorded field of the state after step `ctx`.
    fn check_state(&self, ctx: &str, state: &Value) {
        let keys: Vec<&str> = state
            .as_object()
            .unwrap()
            .keys()
            .map(|k| k.as_str())
            .collect();
        assert_eq!(
            keys,
            ["balances", "markets", "positions", "timestamp"],
            "{ctx}: state fields"
        );
        assert_eq!(
            s(&state["timestamp"]),
            self.now.to_string(),
            "{ctx}.timestamp"
        );
        let markets = state["markets"].as_array().unwrap();
        assert_eq!(markets.len(), self.markets.len(), "{ctx}: markets");
        for rec in markets {
            let id = self.markets[s(&rec["market"])].2;
            let ctx = format!("{ctx}.{}", s(&rec["market"]));
            // Before createMarket, Morpho's storage is all zero.
            let (m, rate) = id.map_or_else(Default::default, |id| {
                (
                    self.model.market(id),
                    self.model.rate_at_target(id).into_raw(),
                )
            });
            check_object(&ctx, rec, |k| {
                Some(match k {
                    "market" => s(&rec["market"]).to_string(),
                    "totalSupplyAssets" => m.total_supply_assets.to_string(),
                    "totalSupplyShares" => m.total_supply_shares.to_string(),
                    "totalBorrowAssets" => m.total_borrow_assets.to_string(),
                    "totalBorrowShares" => m.total_borrow_shares.to_string(),
                    "lastUpdate" => m.last_update.to_string(),
                    "fee" => m.fee.to_string(),
                    // Compared as raw two's complement, so a negative value would show too.
                    "rateAtTarget" => {
                        assert_eq!(rate, raw(&rec["rateAtTarget"]), "{ctx}.rateAtTarget");
                        s(&rec["rateAtTarget"]).to_string()
                    }
                    _ => return None,
                })
            });
        }
        let positions = state["positions"].as_array().unwrap();
        assert_eq!(
            positions.len(),
            self.markets.len() * self.accounts.len(),
            "{ctx}: positions"
        );
        for rec in positions {
            let id = self.markets[s(&rec["market"])].2;
            let ctx = format!("{ctx}.{}.{}", s(&rec["market"]), s(&rec["account"]));
            let p = id.map_or_else(Default::default, |id| {
                self.model.position(id, self.account(&rec["account"]))
            });
            check_object(&ctx, rec, |k| {
                Some(match k {
                    "market" | "account" => s(&rec[k]).to_string(),
                    "supplyShares" => p.supply_shares.to_string(),
                    "borrowShares" => p.borrow_shares.to_string(),
                    "collateral" => p.collateral.to_string(),
                    _ => return None,
                })
            });
        }
        let balances = state["balances"].as_array().unwrap();
        assert_eq!(
            balances.len(),
            self.tokens.len() * (self.accounts.len() + 1),
            "{ctx}: balances"
        );
        for rec in balances {
            let ctx = format!("{ctx}.{}.{}", s(&rec["account"]), s(&rec["token"]));
            check_object(&ctx, rec, |k| {
                Some(match k {
                    "account" | "token" => s(&rec[k]).to_string(),
                    "amount" => self
                        .balance(s(&rec["account"]), s(&rec["token"]))
                        .to_string(),
                    _ => return None,
                })
            });
        }
    }
}

fn err(e: Error) -> String {
    revert_strings(e)[0].to_string()
}

/// Every step of every scenario; returns the number of steps.
fn replay(scenario: &Value) -> usize {
    let mut r = Replay::new(scenario);
    let steps = scenario["steps"].as_array().unwrap();
    for step in steps {
        let ctx = format!("{}/{}", s(&scenario["name"]), s(&step["name"]));
        let before = r.model.clone();
        let outcome = r.run(step).and_then(|(returns, transfers)| {
            // Only a failed transfer rolls the model back; a model error must leave it unchanged.
            r.transfer(&transfers)
                .inspect_err(|_| r.model = before.clone())?;
            Ok(returns)
        });
        let expected_revert = s(&step["revert"]);
        match outcome {
            Ok(returns) => {
                assert_eq!(expected_revert, "", "{ctx}: expected a revert");
                let expected: Vec<U256> = step["returns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(num)
                    .collect();
                assert_eq!(returns, expected, "{ctx}: returns");
            }
            Err(got) => {
                // A Panic is reported as `Error::Math`: any recorded panic code matches it.
                let math = revert_strings(Error::Math);
                let same = got == expected_revert
                    || (math.contains(&got.as_str()) && math.contains(&expected_revert));
                assert!(
                    same,
                    "{ctx}: reverted {got:?}, expected {expected_revert:?}"
                );
                assert_eq!(step["returns"], Value::Array(vec![]), "{ctx}: returns");
                assert_eq!(r.model, before, "{ctx}: a revert changed the model");
            }
        }
        r.check_state(&ctx, &step["state"]);
    }
    steps.len()
}

#[test]
fn market_scenarios() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FILE);
    let json: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let scenarios = json["scenarios"].as_array().unwrap();
    assert_eq!(
        json["count"].as_u64(),
        Some(scenarios.len() as u64),
        "count"
    );
    let steps: usize = scenarios.iter().map(replay).sum();
    assert_eq!(
        (scenarios.len(), steps),
        (5, 86),
        "scenarios and steps replayed"
    );
    eprintln!(
        "market_scenarios.json: {} scenarios, {steps} steps match",
        scenarios.len()
    );
}
