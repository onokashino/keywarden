//! Балансы по сетям. Запросы блокирующие и идут только через клиент из `tor`.
//!
//! Серверы по умолчанию публичные: они видят адреса, о которых их спрашивают, но не IP.

use keywarden_core::tr;
use keywarden_core::wallet_derive::{Coin, Script, parse_xpub};
use serde_json::{Value, json};

pub fn symbol(coin: Coin) -> &'static str {
    match coin {
        Coin::Btc => "BTC",
        Coin::Ltc => "LTC",
        Coin::Doge => "DOGE",
        Coin::Eth => "ETH",
        Coin::Bnb => "BNB",
        Coin::Sol => "SOL",
        Coin::Tron => "TRX",
    }
}

fn decimals(coin: Coin) -> u32 {
    match coin {
        Coin::Btc | Coin::Ltc | Coin::Doge => 8,
        Coin::Eth | Coin::Bnb => 18,
        Coin::Sol => 9,
        Coin::Tron => 6,
    }
}

/// Вид адреса, которым кошелёк пользуется в этой сети.
pub fn script(coin: Coin) -> Script {
    if coin.has_scripts() {
        Script::Segwit
    } else {
        Script::Legacy
    }
}

/// Сумма в целых монетах: не больше восьми знаков после запятой, без хвостовых нулей.
pub fn amount(units: u128, coin: Coin) -> String {
    let d = decimals(coin);
    let base = 10u128.pow(d);
    let frac = format!("{:0width$}", units % base, width = d as usize);
    let frac = frac[..frac.len().min(8)].trim_end_matches('0');
    if frac.is_empty() {
        format!("{} {}", units / base, symbol(coin))
    } else {
        format!("{}.{frac} {}", units / base, symbol(coin))
    }
}

/// Что известно о кошельке в одной сети.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub units: u128,
    /// куда принимать: у сетей с xpub первый адрес, на который ещё не приходило
    pub receive: String,
}

/// Состояние одного адреса: баланс и была ли на нём хоть одна операция.
type Lookup<'a> = &'a (dyn Fn(&str) -> Result<(u128, bool), String> + Sync);

const BATCH: u32 = 10;

/// Обход адресов аккаунта (приём и сдача) до `gap` подряд неиспользованных.
fn scan(coin: Coin, xpub: &str, gap: u32, lookup: Lookup) -> Result<Found, String> {
    let key = parse_xpub(xpub)?;
    let mut units = 0u128;
    let mut receive = None;
    for chain in 0..2 {
        let mut unused = 0;
        let mut start = 0;
        while unused < gap {
            let addresses = (start..start + BATCH)
                .map(|i| key.address(coin, script(coin), chain, i))
                .collect::<Result<Vec<_>, _>>()?;
            // адреса пачки спрашиваем разом: через Tor каждый запрос идёт секунду и дольше
            let states = std::thread::scope(|s| {
                let jobs: Vec<_> = addresses.iter().map(|a| s.spawn(|| lookup(a))).collect();
                jobs.into_iter()
                    .map(|j| j.join().unwrap_or_else(|_| Err(tr!("сбой запроса").into())))
                    .collect::<Result<Vec<_>, String>>()
            })?;
            for (address, (balance, used)) in addresses.into_iter().zip(states) {
                units += balance;
                if used {
                    unused = 0;
                } else {
                    unused += 1;
                    if chain == 0 && receive.is_none() {
                        receive = Some(address);
                    }
                }
            }
            start += BATCH;
        }
    }
    Ok(Found {
        units,
        receive: receive.unwrap_or_default(),
    })
}

/// Клиент для запроса: разные ключи дают разные цепочки Tor. `None`, если Tor пропал.
pub type Agents<'a> = &'a (dyn Fn(&str) -> Option<ureq::Agent> + Sync);

fn http_error(e: ureq::Error) -> String {
    tracing::debug!("запрос не удался: {e}");
    match e {
        ureq::Error::Status(429, _) => {
            tr!("сервер просит подождать: слишком много запросов").into()
        }
        ureq::Error::Status(code, _) => tr!("сервер ответил ошибкой {code}", code = code),
        ureq::Error::Transport(_) => tr!("нет связи через Tor").into(),
    }
}

/// Запрос с повторами. Каждая попытка идёт новой цепочкой: отказ сервера выходному узлу
/// (лимит запросов, блокировка) или обрыв цепочки лечатся другим узлом.
fn attempt(
    agents: Agents,
    key: &str,
    request: impl Fn(&ureq::Agent) -> Result<ureq::Response, ureq::Error>,
) -> Result<Value, String> {
    const TRIES: u32 = 4;
    let mut last = unexpected();
    for n in 0..TRIES {
        let agent = agents(&format!("{key}#{n}")).ok_or(tr!("нет связи через Tor"))?;
        match request(&agent) {
            Ok(r) => return r.into_json().map_err(|e| e.to_string()),
            Err(ureq::Error::Status(code, _)) if !matches!(code, 403 | 429 | 500..=599) => {
                return Err(tr!("сервер ответил ошибкой {code}", code = code));
            }
            Err(e) => last = http_error(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(400 * u64::from(n + 1)));
    }
    Err(last)
}

// ошибка ureq большая, но живёт только до разбора в `attempt`
#[allow(clippy::result_large_err)]
fn get(agents: Agents, key: &str, url: &str) -> Result<Value, String> {
    attempt(agents, key, |a| a.get(url).call())
}

#[allow(clippy::result_large_err)]
fn post(agents: Agents, key: &str, url: &str, body: Value) -> Result<Value, String> {
    attempt(agents, key, |a| a.post(url).send_json(body.clone()))
}

fn unexpected() -> String {
    tr!("сервер ответил не так, как ожидалось").into()
}

/// Esplora (Bitcoin, Litecoin): подтверждённое и ещё не подтверждённое вместе.
fn esplora(v: &Value) -> Result<(u128, bool), String> {
    let mut units = 0i128;
    let mut used = false;
    for part in ["chain_stats", "mempool_stats"] {
        let n = |k: &str| v[part][k].as_u64().ok_or_else(unexpected);
        units += n("funded_txo_sum")? as i128 - n("spent_txo_sum")? as i128;
        used |= n("tx_count")? > 0;
    }
    Ok((units.max(0) as u128, used))
}

fn blockcypher(v: &Value) -> Result<(u128, bool), String> {
    let n = |k: &str| v[k].as_u64().ok_or_else(unexpected);
    Ok((n("final_balance")? as u128, n("final_n_tx")? > 0))
}

fn evm(v: &Value) -> Result<u128, String> {
    let hex = v["result"].as_str().ok_or_else(unexpected)?;
    u128::from_str_radix(hex.trim_start_matches("0x"), 16).map_err(|_| unexpected())
}

fn solana(v: &Value) -> Result<u128, String> {
    v["result"]["value"]
        .as_u64()
        .map(u128::from)
        .ok_or_else(unexpected)
}

/// У адреса TRON без единой операции ответ пустой: это ноль, а не ошибка.
fn tron(v: &Value) -> Result<u128, String> {
    match &v["balance"] {
        Value::Null if v.is_object() => Ok(0),
        b => b.as_u64().map(u128::from).ok_or_else(unexpected),
    }
}

/// Баланс и адрес для получения. `xpub` есть у всех сетей, кроме Solana.
/// О каждом адресе сервер спрашивается отдельной цепочкой Tor: связать адреса одного
/// кошелька между собой он не может.
pub fn find(
    agents: Agents,
    coin: Coin,
    xpub: Option<&str>,
    address: &str,
) -> Result<Found, String> {
    let single = |units| Found {
        units,
        receive: address.to_string(),
    };
    let rpc = |url: &str, method: &str, params: Value| {
        post(
            agents,
            address,
            url,
            json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
        )
    };
    let xpub = || xpub.ok_or_else(unexpected);
    match coin {
        Coin::Btc => scan(coin, xpub()?, 20, &|a| {
            esplora(&get(
                agents,
                a,
                &format!("https://blockstream.info/api/address/{a}"),
            )?)
        }),
        Coin::Ltc => scan(coin, xpub()?, 20, &|a| {
            esplora(&get(
                agents,
                a,
                &format!("https://litecoinspace.org/api/address/{a}"),
            )?)
        }),
        // у бесплатного сервера Dogecoin жёсткий лимит запросов: обход короче
        Coin::Doge => scan(coin, xpub()?, 10, &|a| {
            blockcypher(&get(
                agents,
                a,
                &format!("https://api.blockcypher.com/v1/doge/main/addrs/{a}/balance"),
            )?)
        }),
        Coin::Eth => evm(&rpc(
            "https://ethereum-rpc.publicnode.com",
            "eth_getBalance",
            json!([address, "latest"]),
        )?)
        .map(single),
        Coin::Bnb => evm(&rpc(
            "https://bsc-rpc.publicnode.com",
            "eth_getBalance",
            json!([address, "latest"]),
        )?)
        .map(single),
        Coin::Sol => solana(&rpc(
            "https://solana-rpc.publicnode.com",
            "getBalance",
            json!([address]),
        )?)
        .map(single),
        Coin::Tron => tron(&post(
            agents,
            address,
            "https://tron-rpc.publicnode.com/wallet/getaccount",
            json!({"address": address, "visible": true}),
        )?)
        .map(single),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // BIP84, фраза «abandon ... about»
    const XPUB: &str = "xpub6CatWdiZiodmUeTDp8LT5or8nmbKNcuyvz7WyksVFkKB4RHwCD3XyuvPEbvqAQY3rAPshWcMLoP2fMFMKHPJ4ZeZXYVUhLv1VMrjPC7PW6V";

    fn address(chain: u32, i: u32) -> String {
        parse_xpub(XPUB)
            .unwrap()
            .address(Coin::Btc, Script::Segwit, chain, i)
            .unwrap()
    }

    #[test]
    fn amounts() {
        assert_eq!(amount(0, Coin::Btc), "0 BTC");
        assert_eq!(amount(123_456_789, Coin::Btc), "1.23456789 BTC");
        assert_eq!(amount(150_000_000, Coin::Doge), "1.5 DOGE");
        assert_eq!(amount(1_500_000, Coin::Tron), "1.5 TRX");
        // 18 знаков у эфира обрезаются до восьми
        assert_eq!(
            amount(1_234_567_891_234_567_891, Coin::Eth),
            "1.23456789 ETH"
        );
        assert_eq!(amount(2_000_000_000, Coin::Sol), "2 SOL");
    }

    #[test]
    fn empty_wallet_asks_one_gap_per_chain() {
        let asked = Mutex::new(Vec::new());
        let found = scan(Coin::Btc, XPUB, 20, &|a| {
            asked.lock().unwrap().push(a.to_string());
            Ok((0, false))
        })
        .unwrap();
        assert_eq!(asked.lock().unwrap().len(), 40);
        assert_eq!(
            found,
            Found {
                units: 0,
                receive: address(0, 0)
            }
        );
        assert_eq!(found.receive, "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu");
    }

    #[test]
    fn scan_sums_both_chains_and_skips_used_receive_addresses() {
        let (r0, r1, r25, c3) = (address(0, 0), address(0, 1), address(0, 25), address(1, 3));
        let found = scan(Coin::Btc, XPUB, 20, &|a| {
            Ok(match a {
                a if a == r0 => (0, true),
                a if a == r1 => (500, true),
                // после пропуска в 23 адреса: находится, потому что пачки идут по десять
                a if a == r25 => (7, true),
                a if a == c3 => (1_000, true),
                _ => (0, false),
            })
        })
        .unwrap();
        assert_eq!(found.units, 1_507);
        assert_eq!(found.receive, address(0, 2));
    }

    #[test]
    fn a_failed_request_fails_the_scan() {
        assert!(scan(Coin::Btc, XPUB, 20, &|_| Err("нет связи".into())).is_err());
    }

    #[test]
    fn replies() {
        let e = json!({"chain_stats": {"funded_txo_sum": 900, "spent_txo_sum": 400, "tx_count": 3},
                       "mempool_stats": {"funded_txo_sum": 0, "spent_txo_sum": 100, "tx_count": 1}});
        assert_eq!(esplora(&e), Ok((400, true)));
        assert!(esplora(&json!({"error": "x"})).is_err());
        assert_eq!(
            blockcypher(&json!({"final_balance": 5, "final_n_tx": 0})),
            Ok((5, false))
        );
        assert_eq!(
            evm(&json!({"result": "0xde0b6b3a7640000"})),
            Ok(1_000_000_000_000_000_000)
        );
        assert!(evm(&json!({"error": {"code": -32000}})).is_err());
        assert_eq!(
            solana(&json!({"result": {"value": 39_869_364u64}})),
            Ok(39_869_364)
        );
        assert_eq!(
            tron(&json!({"balance": 14_494_935_477u64})),
            Ok(14_494_935_477)
        );
        assert_eq!(tron(&json!({})), Ok(0));
        assert!(tron(&json!("oops")).is_err());
    }
}
