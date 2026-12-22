//! История сетей со счетами (Ethereum, BNB, Solana, TRON): что приходило на адрес и уходило.
//!
//! Обычная нода такой сети не отдаёт список операций адреса, поэтому историю ведут открытые
//! серверы без ключей и регистрации. У каждой сети он свой, и все спрашиваются через Tor.

use crate::chains::{self, Net};
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Одно изменение баланса адреса.
#[derive(Debug, Clone, PartialEq)]
pub struct Move {
    pub txid: String,
    /// секунды Unix; 0: сервер времени не сообщил
    pub time: i64,
    /// плюс пришло, минус ушло (у монеты сети вместе с комиссией)
    pub delta: i128,
    /// обозначение монеты или токена
    pub asset: String,
    pub decimals: u32,
    /// с кем операция; пусто, если сервер этого не сообщает
    pub peer: String,
    pub failed: bool,
}

/// Сервер истории сети. `None`: открытого сервера без ключа у сети нет.
pub fn source(coin: Coin, test: bool) -> Option<&'static str> {
    match (coin, test) {
        (Coin::Eth, false) => Some("https://eth.blockscout.com"),
        (Coin::Eth, true) => Some("https://eth-sepolia.blockscout.com"),
        (Coin::Bnb, false) => Some("https://sandbox-api.3xpl.com"),
        // публичные ноды Solana историю не хранят: её отдаёт только нода самой сети
        (Coin::Sol, false) => Some("https://api.mainnet-beta.solana.com"),
        (Coin::Sol, true) => Some("https://api.devnet.solana.com"),
        (Coin::Tron, false) => Some("https://api.trongrid.io"),
        (Coin::Tron, true) => Some("https://nile.trongrid.io"),
        _ => None,
    }
}

/// Сумма с обозначением: не больше восьми знаков после запятой, без хвостовых нулей.
pub fn amount(units: u128, decimals: u32, asset: &str) -> String {
    let Some(base) = 10u128.checked_pow(decimals) else {
        return format!("{units} {asset}");
    };
    let frac = format!("{:0width$}", units % base, width = decimals as usize);
    let frac = frac[..frac.len().min(8)].trim_end_matches('0');
    if frac.is_empty() {
        format!("{} {asset}", units / base)
    } else {
        format!("{}.{frac} {asset}", units / base)
    }
}

fn bad() -> String {
    tr!("сервер ответил не так, как ожидалось").into()
}

fn seconds(iso: &Value) -> i64 {
    iso.as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map_or(0, |t| t.timestamp())
}

/// Число, которое серверы пишут то строкой, то числом.
fn number(v: &Value) -> u128 {
    match v {
        Value::String(s) => s.parse().unwrap_or(0),
        v => v.as_u64().map_or(0, u128::from),
    }
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Blockscout: переводы монеты сети и вызовы контрактов.
fn blockscout_txs(v: &Value, me: &str, asset: &str) -> Result<Vec<Move>, String> {
    let items = v["items"].as_array().ok_or_else(bad)?;
    Ok(items
        .iter()
        .filter_map(|t| {
            let from = t["from"]["hash"].as_str()?;
            let to = t["to"]["hash"].as_str().unwrap_or_default();
            let value = number(&t["value"]) as i128;
            let sent = same(from, me);
            // себе самому: баланс меняет только комиссия
            let delta = match (sent, same(to, me)) {
                (true, true) => -(number(&t["fee"]["value"]) as i128),
                (true, false) => -(value + number(&t["fee"]["value"]) as i128),
                (false, _) => value,
            };
            Some(Move {
                txid: t["hash"].as_str()?.to_string(),
                time: seconds(&t["timestamp"]),
                delta,
                asset: asset.into(),
                decimals: 18,
                peer: if sent { to } else { from }.to_string(),
                failed: t["status"].as_str() == Some("error"),
            })
        })
        .collect())
}

/// Blockscout: переводы токенов.
fn blockscout_tokens(v: &Value, me: &str) -> Result<Vec<Move>, String> {
    let items = v["items"].as_array().ok_or_else(bad)?;
    Ok(items
        .iter()
        .filter_map(|t| {
            let from = t["from"]["hash"].as_str()?;
            let to = t["to"]["hash"].as_str()?;
            let value = number(&t["total"]["value"]) as i128;
            let sent = same(from, me);
            let txid = t["transaction_hash"].as_str().or(t["tx_hash"].as_str())?;
            Some(Move {
                txid: txid.to_string(),
                time: seconds(&t["timestamp"]),
                delta: if sent { -value } else { value },
                asset: t["token"]["symbol"].as_str().unwrap_or("?").to_string(),
                decimals: number(&t["token"]["decimals"]) as u32,
                peer: if sent { to } else { from }.to_string(),
                failed: false,
            })
        })
        .collect())
}

/// 3xpl: изменения баланса по событиям. Перевод и его комиссия приходят отдельными
/// событиями одной транзакции и складываются; получателя сервер не называет.
fn threexpl(v: &Value, asset: &str) -> Result<Vec<Move>, String> {
    let events = &v["data"]["events"];
    if !events.is_object() {
        return Err(bad());
    }
    let mut by_tx: BTreeMap<String, Move> = BTreeMap::new();
    for e in ["bnb-main", "bnb-trace"]
        .iter()
        .filter_map(|m| events[*m].as_array())
        .flatten()
    {
        let (Some(txid), Some(effect)) = (e["transaction"].as_str(), e["effect"].as_str()) else {
            continue;
        };
        let m = by_tx.entry(txid.to_string()).or_insert_with(|| Move {
            txid: txid.to_string(),
            time: seconds(&e["time"]),
            delta: 0,
            asset: asset.into(),
            decimals: 18,
            peer: String::new(),
            failed: false,
        });
        m.delta += effect.parse::<i128>().unwrap_or(0);
        m.failed |= e["failed"].as_bool().unwrap_or(false);
    }
    Ok(by_tx.into_values().filter(|m| m.delta != 0).collect())
}

/// Адрес TRON из вида, в котором его хранит сеть (hex с байтом 41).
fn tron_address(hex: &str) -> String {
    data_encoding::HEXLOWER_PERMISSIVE
        .decode(hex.as_bytes())
        .map(|b| bitcoin::base58::encode_check(&b))
        .unwrap_or_default()
}

/// TronGrid: переводы TRX и комиссии прочих своих операций.
fn tron_txs(v: &Value, me: &str, asset: &str) -> Result<Vec<Move>, String> {
    let items = v["data"].as_array().ok_or_else(bad)?;
    Ok(items
        .iter()
        .filter_map(|t| {
            let contract = &t["raw_data"]["contract"][0];
            let value = &contract["parameter"]["value"];
            let owner = tron_address(value["owner_address"].as_str()?);
            let sent = owner == me;
            let fee = number(&t["ret"][0]["fee"]) as i128;
            let (delta, peer) = if contract["type"].as_str() == Some("TransferContract") {
                let to = tron_address(value["to_address"].as_str()?);
                let amount = number(&value["amount"]) as i128;
                if sent {
                    (-(amount + fee), to)
                } else {
                    (amount, owner)
                }
            } else if sent && fee > 0 {
                // вызов контракта или заморозка: из TRX ушла только комиссия
                (-fee, String::new())
            } else {
                return None;
            };
            Some(Move {
                txid: t["txID"].as_str()?.to_string(),
                time: t["block_timestamp"].as_i64().unwrap_or(0) / 1000,
                delta,
                asset: asset.into(),
                decimals: 6,
                peer,
                failed: t["ret"][0]["contractRet"]
                    .as_str()
                    .is_some_and(|r| r != "SUCCESS"),
            })
        })
        .collect())
}

/// TronGrid: переводы токенов TRC-20.
fn tron_tokens(v: &Value, me: &str) -> Result<Vec<Move>, String> {
    let items = v["data"].as_array().ok_or_else(bad)?;
    Ok(items
        .iter()
        .filter_map(|t| {
            let (from, to) = (t["from"].as_str()?, t["to"].as_str()?);
            let value = number(&t["value"]) as i128;
            let sent = from == me;
            Some(Move {
                txid: t["transaction_id"].as_str()?.to_string(),
                time: t["block_timestamp"].as_i64().unwrap_or(0) / 1000,
                delta: if sent { -value } else { value },
                asset: t["token_info"]["symbol"]
                    .as_str()
                    .unwrap_or("?")
                    .to_string(),
                decimals: number(&t["token_info"]["decimals"]) as u32,
                peer: if sent { to } else { from }.to_string(),
                failed: false,
            })
        })
        .collect())
}

/// Solana: транзакция целиком. Изменения считаются по балансам до и после, а не по
/// инструкциям: так видны и переводы внутри вызовов программ.
fn solana_tx(tx: &Value, me: &str, txid: &str, asset: &str) -> Vec<Move> {
    let meta = &tx["meta"];
    let list = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect()
    };
    // счета из таблиц адресов идут после перечисленных в самой транзакции
    let mut keys = list(&tx["transaction"]["message"]["accountKeys"]);
    keys.extend(list(&meta["loadedAddresses"]["writable"]));
    keys.extend(list(&meta["loadedAddresses"]["readonly"]));
    let change = |i: usize| {
        number(&meta["postBalances"][i]) as i128 - number(&meta["preBalances"][i]) as i128
    };
    let time = tx["blockTime"].as_i64().unwrap_or(0);
    let failed = !meta["err"].is_null();
    let mut out = vec![];
    if let Some(i) = keys.iter().position(|k| k == me) {
        let delta = change(i);
        // вторая сторона: счёт, у которого баланс изменился сильнее всех в обратную сторону
        let peer = (0..keys.len())
            .filter(|j| *j != i && change(*j).signum() == -delta.signum())
            .max_by_key(|j| change(*j).abs())
            .map(|j| keys[j].clone())
            .unwrap_or_default();
        if delta != 0 {
            out.push(Move {
                txid: txid.into(),
                time,
                delta,
                asset: asset.into(),
                decimals: 9,
                peer,
                failed,
            });
        }
    }
    // токены: остатки по каждому токену у своего адреса и у остальных
    let mut tokens: BTreeMap<(String, String), (i128, u32)> = BTreeMap::new();
    for (list, sign) in [
        (&meta["preTokenBalances"], -1),
        (&meta["postTokenBalances"], 1),
    ] {
        for b in list.as_array().into_iter().flatten() {
            let (Some(mint), Some(owner)) = (b["mint"].as_str(), b["owner"].as_str()) else {
                continue;
            };
            let entry = tokens.entry((mint.into(), owner.into())).or_default();
            entry.0 += sign * number(&b["uiTokenAmount"]["amount"]) as i128;
            entry.1 = number(&b["uiTokenAmount"]["decimals"]) as u32;
        }
    }
    for ((mint, owner), (delta, decimals)) in &tokens {
        if owner != me || *delta == 0 {
            continue;
        }
        let peer = tokens
            .iter()
            .filter(|((m, o), (d, _))| m == mint && o != me && d.signum() == -delta.signum())
            .max_by_key(|(_, (d, _))| d.abs())
            .map(|((_, o), _)| o.clone())
            .unwrap_or_default();
        out.push(Move {
            txid: txid.into(),
            time,
            delta: *delta,
            // названия токена в транзакции нет: показываем начало его адреса
            asset: mint.chars().take(6).collect(),
            decimals: *decimals,
            peer,
            failed,
        });
    }
    out
}

/// Сколько последних транзакций Solana разбирать: каждая это отдельный запрос.
const SOLANA_LAST: usize = 20;

/// Последние операции адреса, новые сверху.
pub fn load(
    net: &dyn Net,
    coin: Coin,
    test: bool,
    server: &str,
    address: &str,
) -> Result<Vec<Move>, String> {
    let server = server.trim_end_matches('/');
    let t = if test { "t" } else { "" };
    let asset = format!("{t}{}", chains::symbol(coin));
    let get = |path: String| chains::get_json(net, address, &format!("{server}{path}"));
    let mut moves = match coin {
        Coin::Eth => {
            let mut m = blockscout_txs(
                &get(format!("/api/v2/addresses/{address}/transactions"))?,
                address,
                &asset,
            )?;
            m.extend(blockscout_tokens(
                &get(format!(
                    "/api/v2/addresses/{address}/token-transfers?type=ERC-20"
                ))?,
                address,
            )?);
            m
        }
        Coin::Bnb => threexpl(
            &get(format!(
                "/bnb/address/{address}?data=events&from=bnb-main,bnb-trace&limit=100"
            ))?,
            &asset,
        )?,
        Coin::Tron => {
            let mut m = tron_txs(
                &get(format!("/v1/accounts/{address}/transactions?limit=50"))?,
                address,
                &asset,
            )?;
            m.extend(tron_tokens(
                &get(format!(
                    "/v1/accounts/{address}/transactions/trc20?limit=50"
                ))?,
                address,
            )?);
            m
        }
        Coin::Sol => {
            let list = chains::rpc(
                net,
                address,
                server,
                "getSignaturesForAddress",
                json!([address, {"limit": SOLANA_LAST}]),
            )?;
            let sigs: Vec<&str> = list
                .as_array()
                .ok_or_else(bad)?
                .iter()
                .filter_map(|s| s["signature"].as_str())
                .collect();
            // публичный узел на длинную очередь запросов отвечает отказом (429), а по одному
            // через Tor выходит долго: спрашиваем по четыре разом и один раз повторяем отказ
            let ask = |sig: &str| {
                let params =
                    json!([sig, {"encoding": "json", "maxSupportedTransactionVersion": 1}]);
                chains::rpc(net, address, server, "getTransaction", params.clone()).or_else(|_| {
                    std::thread::sleep(std::time::Duration::from_millis(900));
                    chains::rpc(net, address, server, "getTransaction", params)
                })
            };
            let mut m = vec![];
            let mut failed = None;
            for group in sigs.chunks(4) {
                let replies: Vec<_> = std::thread::scope(|s| {
                    let asked: Vec<_> = group.iter().map(|sig| s.spawn(|| ask(sig))).collect();
                    asked.into_iter().map(|t| t.join()).collect()
                });
                for (sig, reply) in group.iter().zip(replies) {
                    match reply {
                        Ok(Ok(tx)) => m.extend(solana_tx(&tx, address, sig, &asset)),
                        Ok(Err(e)) => failed = Some(e),
                        Err(_) => failed = Some(bad()),
                    }
                }
            }
            // часть операций без ответа лучше пустого экрана; совсем без ответов это ошибка
            if let (true, Some(e)) = (m.is_empty() && !sigs.is_empty(), failed) {
                return Err(e);
            }
            m
        }
        _ => return Err(bad()),
    };
    moves.sort_by_key(|m| std::cmp::Reverse(m.time));
    Ok(moves)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";

    #[test]
    fn amounts_keep_token_decimals() {
        assert_eq!(amount(1_500_000, 6, "USDT"), "1.5 USDT");
        assert_eq!(amount(2, 0, "X"), "2 X");
        assert_eq!(amount(7, 99, "X"), "7 X");
    }

    #[test]
    fn blockscout_counts_the_fee_only_on_own_spends() {
        let v = json!({"items": [
            {"hash": "0xa", "timestamp": "2026-11-29T20:11:35.000000Z", "value": "500",
             "fee": {"value": "7"}, "status": "ok",
             "from": {"hash": "0x7e2dE15693687bB6303A38cAB9d52eDb5871951f"},
             "to": {"hash": ME}},
            {"hash": "0xb", "timestamp": "2026-11-28T20:11:35.000000Z", "value": "100",
             "fee": {"value": "7"}, "status": "error",
             "from": {"hash": ME.to_lowercase()}, "to": null},
        ]});
        let m = blockscout_txs(&v, ME, "ETH").unwrap();
        assert_eq!((m[0].delta, m[0].failed), (500, false));
        assert_eq!(m[0].peer, "0x7e2dE15693687bB6303A38cAB9d52eDb5871951f");
        assert_eq!(m[0].time, 1795983095);
        assert_eq!((m[1].delta, m[1].failed), (-107, true));
        assert!(blockscout_txs(&json!({"message": "busy"}), ME, "ETH").is_err());
    }

    #[test]
    fn blockscout_token_transfer_takes_symbol_and_decimals_from_the_token() {
        let v = json!({"items": [{
            "transaction_hash": "0xc", "timestamp": "2026-11-30T01:46:11.000000Z",
            "from": {"hash": "0x9008D19f58AAbD9eD0D60971565AA8510560ab41"}, "to": {"hash": ME},
            "total": {"value": "2500000000"}, "token": {"symbol": "vc", "decimals": "9"},
        }]});
        let m = blockscout_tokens(&v, ME).unwrap();
        assert_eq!(
            amount(m[0].delta as u128, m[0].decimals, &m[0].asset),
            "2.5 vc"
        );
    }

    #[test]
    fn threexpl_sums_the_events_of_one_transaction() {
        let v = json!({"data": {"events": {"bnb-main": [
            {"transaction": "0x1", "time": "2026-09-17T13:52:48.000000Z", "effect": "-1000", "failed": false},
            {"transaction": "0x1", "time": "2026-09-17T13:52:48.000000Z", "effect": "-21", "failed": false},
            {"transaction": "0x2", "time": "2026-10-25T12:27:12.000000Z", "effect": "+0", "failed": false},
        ], "bnb-trace": null}}});
        let m = threexpl(&v, "BNB").unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].delta, -1021);
        assert!(threexpl(&json!({"data": "limit"}), "BNB").is_err());
    }

    #[test]
    fn tron_transfer_and_fee_only_operation() {
        let me = tron_address("4188403ac26730e33164eeac403291b48f300b782f");
        assert_eq!(me, "TNPdqto8HiuMzoG7Vv9wyyYhWzCojLeHAF");
        let v = json!({"data": [
            {"txID": "a", "block_timestamp": 1791436788000i64,
             "ret": [{"contractRet": "SUCCESS", "fee": 0}],
             "raw_data": {"contract": [{"type": "TransferContract", "parameter": {"value": {
                 "amount": 2, "owner_address": "4192689ecfbfcdffa3444961571f2b822d3967d0aa",
                 "to_address": "4188403ac26730e33164eeac403291b48f300b782f"}}}]}},
            {"txID": "b", "block_timestamp": 1791436789000i64,
             "ret": [{"contractRet": "OUT_OF_ENERGY", "fee": 345000}],
             "raw_data": {"contract": [{"type": "TriggerSmartContract", "parameter": {"value": {
                 "owner_address": "4188403ac26730e33164eeac403291b48f300b782f"}}}]}},
        ]});
        let m = tron_txs(&v, &me, "TRX").unwrap();
        assert_eq!((m[0].delta, m[0].time), (2, 1791436788));
        assert_eq!((m[1].delta, m[1].failed), (-345000, true));
    }

    #[test]
    fn solana_reads_native_and_token_changes_from_balances() {
        let tx = json!({"blockTime": 5, "transaction": {"message": {"accountKeys": ["A", "B"]}},
            "meta": {"err": null, "preBalances": [100, 10, 0], "postBalances": [40, 65, 0],
                "loadedAddresses": {"writable": ["C"], "readonly": []},
                "preTokenBalances": [
                    {"mint": "MintMintMint", "owner": "A", "uiTokenAmount": {"amount": "900", "decimals": 2}}],
                "postTokenBalances": [
                    {"mint": "MintMintMint", "owner": "A", "uiTokenAmount": {"amount": "400", "decimals": 2}},
                    {"mint": "MintMintMint", "owner": "C", "uiTokenAmount": {"amount": "500", "decimals": 2}}]}});
        let m = solana_tx(&tx, "A", "sig", "SOL");
        assert_eq!((m[0].delta, m[0].peer.as_str()), (-60, "B"));
        assert_eq!((m[1].delta, m[1].peer.as_str()), (-500, "C"));
        assert_eq!(m[1].asset, "MintMi");
        // чужая транзакция, где адрес только упомянут: изменений нет
        assert!(solana_tx(&tx, "Z", "sig", "SOL").is_empty());
    }
}

#[cfg(test)]
mod live {
    use super::*;

    struct Direct;
    impl Net for Direct {
        fn agent(&self, _: &str) -> Option<ureq::Agent> {
            Some(ureq::agent())
        }
        fn socks(&self, _: &str) -> Option<crate::tor::Socks> {
            None
        }
    }

    /// Живые серверы истории: `cargo test -p keywarden-wallet live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn public_history_servers_answer() {
        for (coin, test, address) in [
            (
                Coin::Eth,
                false,
                "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
            ),
            (
                Coin::Eth,
                true,
                "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
            ),
            (
                Coin::Bnb,
                false,
                "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
            ),
            (Coin::Tron, false, "TNPdqto8HiuMzoG7Vv9wyyYhWzCojLeHAF"),
            (
                Coin::Sol,
                false,
                "GbLFK6xMfCRdJEWwGkK86KFZ92PeVDHNoy2xXhZKqk1w",
            ),
        ] {
            let moves = load(&Direct, coin, test, source(coin, test).unwrap(), address).unwrap();
            println!("{} test={test}: {}", coin.id(), moves.len());
            for m in moves.iter().take(4) {
                let sign = if m.delta < 0 { "-" } else { "+" };
                let sum = amount(m.delta.unsigned_abs(), m.decimals, &m.asset);
                println!(
                    "  {} {sign}{sum} peer={} failed={}",
                    m.time, m.peer, m.failed
                );
            }
            assert!(!moves.is_empty());
        }
    }
}
