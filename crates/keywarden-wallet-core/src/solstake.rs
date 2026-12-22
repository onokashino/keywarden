//! Стейкинг Solana: свои счета стейка, валидаторы и три операции (отдать в стейк,
//! остановить, вывести). Счета стейка выводятся из своего адреса, поэтому кошелёк находит
//! их одним запросом, а Keywarden при подписи сам проверяет, что счёт ваш.

use crate::chains::{self, Net};
use keywarden_core::sol::{self, StakeOp};
use keywarden_core::tr;
use serde_json::{Value, json};
/// Потолок вычислений операции стейкинга, когда платится приоритет: самая тяжёлая из них
/// (создать счёт и отдать в стейк) тратит около двадцати тысяч единиц.
const UNITS: u32 = 60_000;
/// Сколько валидаторов показывать и сколько крупнейших пропустить: стейк у средних
/// полезнее сети, чем ещё один у самых больших.
const SHOWN: usize = 8;
const SKIP_LARGEST: usize = 25;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    /// стейк включится со следующей эпохи
    Activating,
    Active,
    /// остановлен, монеты освободятся с концом эпохи
    Deactivating,
    /// монеты свободны: можно вывести
    Free,
}

/// Свой счёт стейка.
#[derive(Debug, Clone, PartialEq)]
pub struct Staked {
    pub address: String,
    /// всё, что лежит на счёте, вместе с залогом
    pub lamports: u64,
    pub state: State,
    /// счёт голосования валидатора
    pub voter: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Validator {
    pub vote: String,
    /// сколько процентов награды валидатор оставляет себе
    pub commission: u64,
    pub stake: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Staking {
    pub accounts: Vec<Staked>,
    /// номер для нового счёта стейка, если свободный ещё есть
    pub free: Option<u8>,
    /// меньше этого сеть в стейк не принимает, лампортов
    pub min: u64,
    pub validators: Vec<Validator>,
}

fn bad() -> String {
    tr!("сервер ответил не так, как ожидалось").into()
}

fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

/// Свои счета стейка из ответа `getMultipleAccounts` (по порядку номеров) и первый
/// свободный номер. Счёт, с которого выведено всё, сеть удаляет: его номер снова свободен.
fn accounts_from(reply: &Value, addresses: &[String], epoch: u64) -> (Vec<Staked>, Option<u8>) {
    let mut free = None;
    let mut found = vec![];
    for (at, address) in addresses.iter().enumerate() {
        let account = &reply["value"][at];
        let parsed = &account["data"]["parsed"];
        let Some(lamports) = number(&account["lamports"]).filter(|_| parsed.is_object()) else {
            free = free.or(u8::try_from(at).ok());
            continue;
        };
        let d = &parsed["info"]["stake"]["delegation"];
        let state = match (
            number(&d["activationEpoch"]),
            number(&d["deactivationEpoch"]),
        ) {
            (Some(on), Some(u64::MAX)) if on >= epoch => State::Activating,
            (Some(_), Some(u64::MAX)) => State::Active,
            (Some(_), Some(off)) if off >= epoch => State::Deactivating,
            _ => State::Free,
        };
        found.push(Staked {
            address: address.clone(),
            lamports,
            state,
            voter: d["voter"].as_str().map(str::to_string),
        });
    }
    (found, free)
}

fn validators_from(reply: &Value) -> Vec<Validator> {
    let mut all: Vec<Validator> = reply["current"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            Some(Validator {
                vote: v["votePubkey"].as_str()?.to_string(),
                commission: v["commission"].as_u64()?,
                stake: v["activatedStake"].as_u64()?,
            })
        })
        .collect();
    all.sort_by_key(|v| std::cmp::Reverse(v.stake));
    // в маленькой сети (тестовой) пропускать некого
    let skip = if all.len() > 4 * SKIP_LARGEST {
        SKIP_LARGEST
    } else {
        0
    };
    all.into_iter()
        .skip(skip)
        // кто забирает больше десятой части награды, тому здесь не место
        .filter(|v| v.commission <= 10)
        .take(SHOWN)
        .collect()
}

pub fn load(net: &dyn Net, server: &str, from: &str) -> Result<Staking, String> {
    let owner = sol::parse_address(from)?;
    let addresses: Vec<String> = (0..sol::STAKE_ACCOUNTS)
        .map(|n| sol::address_text(&sol::stake_account(&owner, n)))
        .collect();
    let ask = |method: &str, params: Value| chains::rpc(net, from, server, method, params);
    let epoch = number(&ask("getEpochInfo", json!([]))?["epoch"]).ok_or_else(bad)?;
    let reply = ask(
        "getMultipleAccounts",
        json!([addresses, {"encoding": "jsonParsed"}]),
    )?;
    let (accounts, free) = accounts_from(&reply, &addresses, epoch);
    // без списка валидаторов стейкинг работает: адрес валидатора можно вписать самому
    let validators = ask("getVoteAccounts", json!([]))
        .map(|v| validators_from(&v))
        .unwrap_or_default();
    // минимум задаёт сеть; если сервер его не назвал, берём действующий: 1 SOL
    let min = ask("getStakeMinimumDelegation", json!([]))
        .ok()
        .and_then(|v| number(&v["value"]))
        .unwrap_or(1_000_000_000);
    Ok(Staking {
        accounts,
        free,
        min,
        validators,
    })
}

/// Сообщение операции для подписи (hex). Спрашивает у сети недавний блок.
pub fn message(
    net: &dyn Net,
    server: &str,
    from: &str,
    op: StakeOp,
    level: usize,
) -> Result<String, String> {
    let latest = chains::rpc(
        net,
        from,
        server,
        "getLatestBlockhash",
        json!([{"commitment": "finalized"}]),
    )?;
    let blockhash = sol::parse_address(latest["value"]["blockhash"].as_str().ok_or_else(bad)?)
        .map_err(|_| bad())?;
    let stake = sol::Stake {
        from: sol::parse_address(from)?,
        op,
        blockhash,
        priority: crate::acct_send::sol_priority(level, true)
            .map(|p| sol::Priority { units: UNITS, ..p }),
    };
    Ok(data_encoding::HEXLOWER.encode(&stake.message()?))
}

pub fn sol_text(lamports: u64) -> String {
    keywarden_core::evm::units_text(u128::from(lamports), 9)
}
#[cfg(test)]
mod tests {
    use super::{State, accounts_from, message, validators_from};
    use keywarden_core::sol::{self, StakeOp};
    use serde_json::{Value, json};

    #[test]
    fn own_stake_accounts_and_their_states() {
        let stake = |on: &str, off: &str| {
            json!({"lamports": 1_002_282_880u64, "data": {"parsed": {"type": "delegated", "info": {
                "stake": {"delegation": {"voter": "Vote111", "stake": "1000000000",
                    "activationEpoch": on, "deactivationEpoch": off}}}}}})
        };
        let max = u64::MAX.to_string();
        let reply = json!({"value": [
            stake("500", &max),
            stake("400", &max),
            Value::Null,
            stake("400", "500"),
            stake("400", "450"),
            // счёт создан, но в стейк не отдан: монеты свободны
            {"lamports": 5_000_000, "data": {"parsed": {"type": "initialized", "info": {}}}},
        ]});
        let addresses: Vec<String> = (0..6).map(|n| format!("a{n}")).collect();
        let (found, free) = accounts_from(&reply, &addresses, 500);
        assert_eq!(free, Some(2));
        let states: Vec<State> = found.iter().map(|a| a.state).collect();
        assert_eq!(
            states,
            [
                State::Activating,
                State::Active,
                State::Deactivating,
                State::Free,
                State::Free
            ]
        );
        assert_eq!(found[2].address, "a3");
        assert_eq!(found[0].voter.as_deref(), Some("Vote111"));
        assert_eq!(found[4].voter, None);
    }

    #[test]
    fn validators_skip_the_largest_and_the_greedy() {
        let list: Vec<Value> = (0..120u64)
            .map(|n| {
                json!({"votePubkey": format!("v{n}"), "activatedStake": 1000 - n,
                    "commission": if n == 26 { 100 } else { 5 }})
            })
            .collect();
        let found = validators_from(&json!({"current": list}));
        let names: Vec<&str> = found.iter().map(|v| v.vote.as_str()).collect();
        assert_eq!(
            names,
            ["v25", "v27", "v28", "v29", "v30", "v31", "v32", "v33"]
        );
        // в маленькой сети показываются и крупнейшие
        let few = validators_from(&json!({"current": list[..30]}));
        assert_eq!(few[0].vote, "v0");
    }

    struct Direct;
    impl crate::chains::Net for Direct {
        fn agent(&self, _: &str) -> Option<ureq::Agent> {
            Some(ureq::agent())
        }
        fn socks(&self, _: &str) -> Option<crate::tor::Socks> {
            None
        }
    }

    fn simulate(server: &str, from: &str, op: StakeOp, level: usize) -> Value {
        let message = message(&Direct, server, from, op, level).unwrap();
        let message = data_encoding::HEXLOWER.decode(message.as_bytes()).unwrap();
        // подпись пустая: сеть её при такой проверке не сверяет
        let mut tx = vec![1];
        tx.extend_from_slice(&[0; 64]);
        tx.extend_from_slice(&message);
        crate::chains::rpc(
            &Direct,
            from,
            server,
            "simulateTransaction",
            json!([data_encoding::BASE64.encode(&tx), {"encoding": "base64", "sigVerify": false}]),
        )
        .unwrap()["value"]
            .clone()
    }

    /// Живая сеть: `cargo test -p keywarden-wallet solstake -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn the_real_network_accepts_every_staking_operation() {
        let server = "https://api.mainnet-beta.solana.com";
        // чужой адрес: подпись при такой проверке сеть не сверяет
        let from = "F1guLKi5uwqD2iaTupsoHnwBmSVbLhovmdSvER6XrMVB";
        let staking = super::load(&Direct, server, from).unwrap();
        println!(
            "{:?} free={:?} min={}",
            staking.accounts, staking.free, staking.min
        );
        assert_eq!(staking.validators.len(), 8);
        assert_eq!(staking.min, 1_000_000_000);
        let vote = sol::parse_address(&staking.validators[0].vote).unwrap();
        // остановка и вывод: на настоящих чужих счетах стейка, от имени их владельцев
        let ask = |method: &str, params: Value| {
            crate::chains::rpc(&Direct, from, server, method, params).unwrap()
        };
        let epoch = ask("getEpochInfo", json!([]))["epoch"].as_u64().unwrap();
        let found = ask(
            "getProgramAccounts",
            json!(["Stake11111111111111111111111111111111111111", {"encoding": "jsonParsed",
                "filters": [{"memcmp": {"offset": 124, "bytes": staking.validators[0].vote}}]}]),
        );
        let (mut stopped, mut withdrawn, mut delegated) = (false, false, false);
        for a in found.as_array().unwrap() {
            let info = &a["account"]["data"]["parsed"]["info"];
            let auth = &info["meta"]["authorized"];
            let (Some(staker), Some(withdrawer)) =
                (auth["staker"].as_str(), auth["withdrawer"].as_str())
            else {
                continue;
            };
            let stake = sol::parse_address(a["pubkey"].as_str().unwrap()).unwrap();
            let off: u64 = info["stake"]["delegation"]["deactivationEpoch"]
                .as_str()
                .and_then(|e| e.parse().ok())
                .unwrap_or(0);
            let balance = |who: &str| ask("getBalance", json!([who]))["value"].as_u64();
            let funded = |who: &str| balance(who) > Some(10_000);
            // новый стейк: от имени любого адреса, у которого хватает монет
            if !delegated && balance(staker) > Some(2_000_000_000) {
                for level in [0, 2] {
                    let op = StakeOp::Delegate {
                        number: 0,
                        lamports: staking.min + sol::STAKE_RENT,
                        vote,
                    };
                    let v = simulate(server, staker, op, level);
                    println!(
                        "delegate level={level}: {} units={}",
                        v["err"], v["unitsConsumed"]
                    );
                    assert!(v["err"].is_null(), "{v}");
                }
                delegated = true;
            }
            if off == u64::MAX && !stopped && funded(staker) {
                let v = simulate(server, staker, StakeOp::Deactivate { stake }, 0);
                println!("deactivate: {} units={}", v["err"], v["unitsConsumed"]);
                assert!(v["err"].is_null(), "{v}");
                stopped = true;
            }
            if off < epoch && !withdrawn && funded(withdrawer) {
                let lamports = a["account"]["lamports"].as_u64().unwrap();
                let v = simulate(server, withdrawer, StakeOp::Withdraw { stake, lamports }, 0);
                println!("withdraw: {} units={}", v["err"], v["unitsConsumed"]);
                assert!(v["err"].is_null(), "{v}");
                withdrawn = true;
            }
            if stopped && withdrawn && delegated {
                break;
            }
        }
        assert!(
            stopped,
            "не нашлось работающего стейка для проверки остановки"
        );
        assert!(
            delegated,
            "не нашлось адреса с монетами для проверки нового стейка"
        );
        println!("withdraw checked: {withdrawn}");
    }
}
