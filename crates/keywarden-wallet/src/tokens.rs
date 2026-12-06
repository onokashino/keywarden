//! Токены сетей со счетами: известные, добавленные человеком по контракту и найденные на
//! адресе.
//!
//! Найденный токен сам в отправку не попадает: мусорные токены рассылают на чужие адреса
//! нарочно, и их названия подделывают под настоящие. Токен появляется в переводе только
//! после того, как человек его добавил. Keywarden при подписи чужому названию не верит и
//! показывает контракт.

use crate::chains::{self, Net};
use keywarden_core::wallet_derive::Coin;
use keywarden_core::{evm, tr, tron};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Токен, добавленный человеком: хранится в настройках кошелька.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub contract: String,
    pub symbol: String,
    pub decimals: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Origin {
    /// встроенный список
    Known,
    /// добавлен человеком
    Added,
    /// найден на адресе, у сервера есть его цена: скорее всего настоящий
    Found,
    /// найден на адресе, о нём ничего не известно
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub symbol: String,
    pub decimals: u32,
    pub contract: String,
    pub units: u128,
    pub origin: Origin,
}

/// Токены по адресам счёта: адрес и что на нём лежит.
pub type Held = Vec<(String, Vec<Row>)>;

/// Сколько найденных токенов расспрашивать о названии: каждый это два запроса.
const FOUND_LIMIT: usize = 8;

/// Строка на всё время работы: у известных токенов названия вшиты в программу, и остальной
/// код ждёт такие же. Каждая строка запоминается один раз.
pub(crate) fn intern(s: &str) -> &'static str {
    static SEEN: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(vec![]);
    let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(found) = seen.iter().find(|x| **x == s) {
        return found;
    }
    let kept: &'static str = Box::leak(s.to_string().into_boxed_str());
    seen.push(kept);
    kept
}

/// Токены сети для перевода: встроенные и добавленные.
pub fn evm_list(chain: u64, saved: &[Saved]) -> Vec<evm::Token> {
    let mut list = evm::tokens(chain).to_vec();
    for s in saved {
        if !list.iter().any(|t| t.contract == s.contract) {
            list.push(evm::Token {
                symbol: intern(&s.symbol),
                decimals: s.decimals,
                contract: intern(&s.contract),
            });
        }
    }
    list
}

pub fn tron_list(test: bool, saved: &[Saved]) -> Vec<tron::Token> {
    let mut list = tron::tokens(test).to_vec();
    for s in saved {
        if !list.iter().any(|t| t.contract == s.contract) {
            list.push(tron::Token {
                symbol: intern(&s.symbol),
                decimals: s.decimals,
                contract: intern(&s.contract),
            });
        }
    }
    list
}

fn bad() -> String {
    tr!("сервер ответил не так, как ожидалось").into()
}

/// Число из ответа контракта: последние 32 цифры слова.
fn word(hex: &str) -> Option<u128> {
    let hex = hex.trim_start_matches("0x");
    let head = hex.get(..64.min(hex.len()))?;
    if head.is_empty() {
        return None;
    }
    u128::from_str_radix(&head[head.len().saturating_sub(32)..], 16).ok()
}

/// Название из ответа контракта. Обычно это строка (смещение, длина, байты), у старых
/// токенов 32 байта с нулями в хвосте. Название пишет автор контракта, поэтому оставляем
/// только печатные знаки и обрезаем: в интерфейс уходит чужой текст.
fn abi_string(hex: &str) -> Option<String> {
    let bytes = data_encoding::HEXLOWER_PERMISSIVE
        .decode(hex.trim_start_matches("0x").as_bytes())
        .ok()?;
    let raw = if bytes.len() >= 96 {
        let len = usize::try_from(u128::from_be_bytes(bytes[48..64].try_into().ok()?)).ok()?;
        bytes.get(64..64usize.checked_add(len)?)?
    } else {
        bytes.get(..32)?
    };
    let text: String = String::from_utf8_lossy(raw)
        .chars()
        .filter(|c| c.is_ascii_graphic())
        .take(12)
        .collect();
    (!text.is_empty()).then_some(text)
}

/// Умеет ли сервер истории этой сети показать токены адреса; иначе только по контракту.
pub fn finds(coin: Coin) -> bool {
    matches!(coin, Coin::Eth | Coin::Tron | Coin::Sol)
}

/// Вызов контракта без изменений в сети: ответ словом hex.
fn call(
    net: &dyn Net,
    coin: Coin,
    server: &str,
    key: &str,
    contract: &str,
    (evm_data, tron_selector, tron_parameter): (&str, &str, &str),
) -> Result<String, String> {
    if coin == Coin::Tron {
        let url = format!(
            "{}/wallet/triggerconstantcontract",
            server.trim_end_matches('/')
        );
        let reply = chains::post_json(
            net,
            key,
            &url,
            json!({
                // вызов без изменений подходит от любого адреса
                "owner_address": contract,
                "contract_address": contract,
                "function_selector": tron_selector,
                "parameter": tron_parameter,
                "visible": true,
            }),
        )?;
        return reply["constant_result"][0]
            .as_str()
            .map(str::to_string)
            .ok_or_else(bad);
    }
    let reply = chains::rpc(
        net,
        key,
        server,
        "eth_call",
        json!([{"to": contract, "data": evm_data}, "latest"]),
    )?;
    reply.as_str().map(str::to_string).ok_or_else(bad)
}

/// Аргумент «адрес» для вызова контракта: 32 байта.
fn abi_owner(coin: Coin, address: &str) -> Result<String, String> {
    let bytes = if coin == Coin::Tron {
        tron::parse_address(address)?[1..].to_vec()
    } else {
        evm::parse_address(address)?.to_vec()
    };
    Ok(format!(
        "{}{}",
        "0".repeat(24),
        data_encoding::HEXLOWER.encode(&bytes)
    ))
}

/// Адрес контракта в том виде, в каком его сравнивает остальной код.
pub fn normal_contract(coin: Coin, text: &str) -> Result<String, String> {
    let text = text.trim();
    if coin == Coin::Tron {
        Ok(tron::address_text(&tron::parse_address(text)?))
    } else {
        evm::parse_address(text)?;
        Ok(text.to_lowercase())
    }
}

/// Спросить у контракта, что это за токен. Ошибка: по адресу не токен.
pub fn describe(net: &dyn Net, coin: Coin, server: &str, contract: &str) -> Result<Saved, String> {
    let contract = normal_contract(coin, contract)?;
    let not_token = || tr!("по этому адресу нет токена").to_string();
    let symbol = call(
        net,
        coin,
        server,
        &contract,
        &contract,
        ("0x95d89b41", "symbol()", ""),
    )
    .map_err(|_| not_token())?;
    let decimals = call(
        net,
        coin,
        server,
        &contract,
        &contract,
        ("0x313ce567", "decimals()", ""),
    )
    .map_err(|_| not_token())?;
    let decimals = word(&decimals).filter(|d| *d <= 36).ok_or_else(not_token)?;
    Ok(Saved {
        contract,
        symbol: abi_string(&symbol).ok_or_else(not_token)?,
        decimals: decimals as u32,
    })
}

fn balance(
    net: &dyn Net,
    coin: Coin,
    server: &str,
    address: &str,
    contract: &str,
) -> Result<u128, String> {
    let owner = abi_owner(coin, address)?;
    let reply = call(
        net,
        coin,
        server,
        address,
        contract,
        (&format!("0x70a08231{owner}"), "balanceOf(address)", &owner),
    )?;
    word(&reply).ok_or_else(bad)
}

/// Blockscout: токены адреса. Цена есть только у токенов, которыми торгуют.
fn blockscout_found(v: &Value) -> Result<Vec<Row>, String> {
    Ok(v["items"]
        .as_array()
        .ok_or_else(bad)?
        .iter()
        .filter_map(|i| {
            let t = &i["token"];
            let contract = t["address_hash"].as_str().or(t["address"].as_str())?;
            Some(Row {
                symbol: abi_symbol(t["symbol"].as_str()?),
                decimals: t["decimals"].as_str()?.parse().ok()?,
                contract: contract.to_lowercase(),
                units: i["value"].as_str()?.parse().ok()?,
                origin: if t["exchange_rate"].is_null() {
                    Origin::Unknown
                } else {
                    Origin::Found
                },
            })
        })
        .collect())
}

/// Чужое название: только печатные знаки, не длиннее 12.
fn abi_symbol(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_graphic())
        .take(12)
        .collect()
}

/// TronGrid: контракты токенов на адресе и остатки.
fn tron_found(v: &Value) -> Vec<(String, u128)> {
    v["data"][0]["trc20"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pair| {
            let (contract, units) = pair.as_object()?.iter().next()?;
            Some((contract.clone(), units.as_str()?.parse().ok()?))
        })
        .filter(|(_, units)| *units > 0)
        .collect()
}

/// Solana: токены адреса. Названия в сети нет, известные подписаны по списку.
fn solana_found(v: &Value) -> Result<Vec<Row>, String> {
    const KNOWN: &[(&str, &str)] = &[
        ("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", "USDC"),
        ("Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB", "USDT"),
    ];
    Ok(v["value"]
        .as_array()
        .ok_or_else(bad)?
        .iter()
        .filter_map(|a| {
            let info = &a["account"]["data"]["parsed"]["info"];
            let mint = info["mint"].as_str()?;
            let known = KNOWN.iter().find(|(m, _)| *m == mint);
            Some(Row {
                symbol: known
                    .map_or_else(|| mint.chars().take(6).collect(), |(_, s)| s.to_string()),
                decimals: info["tokenAmount"]["decimals"].as_u64()? as u32,
                contract: mint.to_string(),
                units: info["tokenAmount"]["amount"].as_str()?.parse().ok()?,
                origin: if known.is_some() {
                    Origin::Known
                } else {
                    Origin::Unknown
                },
            })
        })
        .filter(|r| r.units > 0)
        .collect())
}

/// Токены адреса: встроенные и добавленные с остатками, затем найденные сетью.
pub fn load(
    net: &dyn Net,
    coin: Coin,
    test: bool,
    server: &str,
    address: &str,
    saved: &[Saved],
    finder: Option<&str>,
) -> Result<Vec<Row>, String> {
    let finder = finder.filter(|_| finds(coin));
    if coin == Coin::Sol {
        let server = finder.ok_or(tr!("Запросы к серверам истории выключены в настройках"))?;
        return solana_found(&chains::rpc(
            net,
            address,
            server,
            "getTokenAccountsByOwner",
            json!([
                address,
                {"programId": "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"},
                {"encoding": "jsonParsed"}
            ]),
        )?);
    }
    let listed: Vec<(String, u32, String, Origin)> = if coin == Coin::Tron {
        let known = tron::tokens(test).len();
        tron_list(test, saved)
            .iter()
            .enumerate()
            .map(|(i, t)| {
                (
                    t.symbol.to_string(),
                    t.decimals,
                    t.contract.to_string(),
                    i < known,
                )
            })
            .map(|(s, d, c, k)| (s, d, c, if k { Origin::Known } else { Origin::Added }))
            .collect()
    } else {
        let chain = evm::chain_id(coin == Coin::Bnb, test);
        let known = evm::tokens(chain).len();
        evm_list(chain, saved)
            .iter()
            .enumerate()
            .map(|(i, t)| {
                (
                    t.symbol.to_string(),
                    t.decimals,
                    t.contract.to_string(),
                    i < known,
                )
            })
            .map(|(s, d, c, k)| (s, d, c, if k { Origin::Known } else { Origin::Added }))
            .collect()
    };
    let mut rows = vec![];
    for (symbol, decimals, contract, origin) in listed {
        // токен, о котором сеть не ответила, показываем с нулём: добавленный не должен пропадать
        let units = balance(net, coin, server, address, &contract).unwrap_or(0);
        rows.push(Row {
            symbol,
            decimals,
            contract,
            units,
            origin,
        });
    }
    // найденное сетью: дополнение, его отказ список не ломает
    let Some(finder) = finder else {
        return Ok(rows);
    };
    let has = |rows: &[Row], contract: &str| rows.iter().any(|r| r.contract == contract);
    if coin == Coin::Eth {
        let url = format!("{finder}/api/v2/addresses/{address}/tokens?type=ERC-20");
        if let Ok(found) = chains::get_json(net, address, &url).and_then(|v| blockscout_found(&v)) {
            for row in found {
                if !has(&rows, &row.contract) && row.units > 0 {
                    rows.push(row);
                }
            }
        }
    } else if let Ok(v) = chains::get_json(net, address, &format!("{finder}/v1/accounts/{address}"))
    {
        for (contract, units) in tron_found(&v).into_iter().take(FOUND_LIMIT) {
            if has(&rows, &contract) {
                continue;
            }
            if let Ok(t) = describe(net, coin, server, &contract) {
                rows.push(Row {
                    symbol: t.symbol,
                    decimals: t.decimals,
                    contract,
                    units,
                    origin: Origin::Unknown,
                });
            }
        }
    }
    Ok(rows)
}

/// Токены каждого адреса счёта. Адреса спрашиваются разом: через Tor по очереди долго.
pub fn load_all(
    net: &dyn Net,
    coin: Coin,
    test: bool,
    server: &str,
    addresses: &[String],
    saved: &[Saved],
    finder: Option<&str>,
) -> Result<Held, String> {
    std::thread::scope(|scope| {
        let jobs: Vec<_> = addresses
            .iter()
            .map(|a| scope.spawn(move || load(net, coin, test, server, a, saved, finder)))
            .collect();
        addresses
            .iter()
            .zip(jobs)
            .map(|(a, job)| Ok((a.clone(), job.join().map_err(|_| bad())??)))
            .collect()
    })
}

/// Сумма по адресам: один токен одной строкой, порядок как у первого адреса.
pub fn total(parts: &[(String, Vec<Row>)]) -> Vec<Row> {
    let mut rows: Vec<Row> = vec![];
    for row in parts.iter().flat_map(|(_, rows)| rows) {
        match rows.iter_mut().find(|r| r.contract == row.contract) {
            Some(r) => r.units += row.units,
            None => rows.push(row.clone()),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_add_up_one_token_across_addresses() {
        let row = |contract: &str, units| Row {
            symbol: contract.to_uppercase(),
            decimals: 6,
            contract: contract.into(),
            units,
            origin: Origin::Known,
        };
        let parts = vec![
            ("a".to_string(), vec![row("usdt", 100), row("usdc", 0)]),
            (
                "b".to_string(),
                vec![row("usdt", 25), row("usdc", 0), row("junk", 7)],
            ),
        ];
        let sum = total(&parts);
        assert_eq!(
            sum.iter()
                .map(|r| (&r.contract[..], r.units))
                .collect::<Vec<_>>(),
            [("usdt", 125), ("usdc", 0), ("junk", 7)]
        );
    }

    #[test]
    fn contract_names_are_cleaned_and_cut() {
        // строка: смещение 0x20, длина 4, "USDT"
        let dynamic = format!("0x{:064x}{:064x}{}{}", 0x20, 4, "55534454", "0".repeat(56));
        assert_eq!(abi_string(&dynamic).unwrap(), "USDT");
        // старый вид: 32 байта с нулями в хвосте
        let fixed = format!("0x4d4b52{}", "0".repeat(58));
        assert_eq!(abi_string(&fixed).unwrap(), "MKR");
        // длина больше ответа: не название
        let lying = format!("0x{:064x}{:064x}", 0x20, 4000);
        assert!(abi_string(&lying).is_none());
        assert!(abi_string("0x").is_none());
        assert_eq!(
            abi_symbol("USDT\u{202e} (real)\nlong-long-name"),
            "USDT(real)lo"
        );
    }

    #[test]
    fn decimals_word() {
        assert_eq!(word(&format!("0x{:064x}", 18)), Some(18));
        assert_eq!(word("0x"), None);
    }

    #[test]
    fn added_token_joins_the_list_once() {
        let saved = [
            Saved {
                contract: "0x00000000000000000000000000000000000000aa".into(),
                symbol: "MINE".into(),
                decimals: 9,
            },
            // встроенный токен второй раз не добавляется
            Saved {
                contract: evm::tokens(1)[0].contract.into(),
                symbol: "FAKE".into(),
                decimals: 1,
            },
        ];
        let list = evm_list(1, &saved);
        assert_eq!(list.len(), evm::tokens(1).len() + 1);
        assert_eq!(list.last().unwrap().symbol, "MINE");
        assert_eq!(list[0].symbol, evm::tokens(1)[0].symbol);
    }

    #[test]
    fn contracts_are_normalised_or_refused() {
        assert_eq!(
            normal_contract(Coin::Eth, " 0xdAC17F958D2ee523a2206206994597C13D831ec7 ").unwrap(),
            "0xdac17f958d2ee523a2206206994597c13d831ec7"
        );
        assert!(normal_contract(Coin::Eth, "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t").is_err());
        assert!(normal_contract(Coin::Tron, "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t").is_ok());
    }

    #[test]
    fn found_tokens_without_a_price_are_marked_unknown() {
        let v = json!({"items": [
            {"value": "1500000", "token": {"address_hash": "0xAb", "symbol": "USDC",
                "decimals": "6", "exchange_rate": "1.0"}},
            {"value": "9", "token": {"address_hash": "0xcd", "symbol": "Visit site.io",
                "decimals": "0", "exchange_rate": null}},
        ]});
        let rows = blockscout_found(&v).unwrap();
        assert_eq!(
            (rows[0].origin, rows[0].contract.as_str()),
            (Origin::Found, "0xab")
        );
        assert_eq!(
            (rows[1].origin, rows[1].symbol.as_str()),
            (Origin::Unknown, "Visitsite.io")
        );
        assert_eq!(
            tron_found(&json!({"data": [{"trc20": [{"TA": "5"}, {"TB": "0"}]}]})),
            vec![("TA".to_string(), 5)]
        );
    }

    #[test]
    fn solana_tokens_are_named_from_the_known_list() {
        let v = json!({"value": [{"account": {"data": {"parsed": {"info": {
            "mint": "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
            "tokenAmount": {"amount": "16914249", "decimals": 6}}}}}}]});
        let rows = solana_found(&v).unwrap();
        assert_eq!((rows[0].symbol.as_str(), rows[0].units), ("USDC", 16914249));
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

    /// Живые сети: `cargo test -p keywarden-wallet tokens::live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn contracts_describe_themselves_and_addresses_list_tokens() {
        for (coin, contract, symbol, decimals) in [
            (
                Coin::Eth,
                "0xdAC17F958D2ee523a2206206994597C13D831ec7",
                "USDT",
                6,
            ),
            // название 32 байтами, не строкой
            (
                Coin::Eth,
                "0x9f8F72aA9304c8B593d555F12eF6589cC3A579A2",
                "MKR",
                18,
            ),
            (
                Coin::Bnb,
                "0x0E09FaBB73Bd3Ade0a17ECC321fD13a19e81cE82",
                "Cake",
                18,
            ),
            (Coin::Tron, "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t", "USDT", 6),
        ] {
            let t = describe(&Direct, coin, chains::default_server(coin, false), contract).unwrap();
            assert_eq!((t.symbol.as_str(), t.decimals), (symbol, decimals));
        }
        // обычный адрес, не контракт токена
        let server = chains::default_server(Coin::Eth, false);
        assert!(
            describe(
                &Direct,
                Coin::Eth,
                server,
                "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045"
            )
            .is_err()
        );
        for (coin, address) in [
            (Coin::Eth, "0x7e2dE15693687bB6303A38cAB9d52eDb5871951f"),
            (Coin::Bnb, "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045"),
            (Coin::Tron, "TNPdqto8HiuMzoG7Vv9wyyYhWzCojLeHAF"),
            (Coin::Sol, "GbLFK6xMfCRdJEWwGkK86KFZ92PeVDHNoy2xXhZKqk1w"),
        ] {
            let rows = load(
                &Direct,
                coin,
                false,
                chains::default_server(coin, false),
                address,
                &[],
                crate::activity::source(coin, false),
            )
            .unwrap();
            println!("{}: {}", coin.id(), rows.len());
            for r in rows.iter().take(12) {
                println!(
                    "  {:?} {} {}",
                    r.origin,
                    crate::activity::amount(r.units, r.decimals, &r.symbol),
                    r.contract
                );
            }
            assert!(!rows.is_empty());
        }
    }
}
