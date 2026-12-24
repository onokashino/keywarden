//! Обмен внутри TRON на SunSwap (sun.io). Курс спрашивается у контрактов сети: у роутера V2
//! и у контракта оценки V3 (Quoter) по каждой комиссии пула; берётся лучший. Собранный вызов
//! разбирает и показывает Keywarden (`keywarden_core::sun`).

use crate::chains::{self, Net};
use crate::dex::{self, Quote, address_word, word};
use keywarden_core::dex::{Approval, Kind, Swap};
use keywarden_core::sun::{QUOTER, Single, V2, V3, WTRX};
use keywarden_core::swap::TRON_USDT;
use keywarden_core::{tr, tron};
use serde_json::{Value, json};

/// Комиссии пулов V3, которые стоит спрашивать: в пулах с 1% ликвидности нет.
const FEES: [u32; 3] = [100, 500, 3000];

/// Сколько секунд обмен может ждать блока: позже контракт его отменит.
const DEADLINE: u64 = 1200;

fn full(a: &[u8; 20]) -> String {
    let mut address = [0x41; 21];
    address[1..].copy_from_slice(a);
    tron::address_text(&address)
}

/// Прогнать вызов контракта в узле без отправки: ответ узла целиком.
fn dry(
    net: &dyn Net,
    server: &str,
    from: &str,
    contract: &[u8; 20],
    value: u64,
    data: &str,
) -> Result<Value, String> {
    chains::post_json(
        net,
        from,
        &format!(
            "{}/wallet/triggerconstantcontract",
            server.trim_end_matches('/')
        ),
        json!({
            "owner_address": from,
            "contract_address": full(contract),
            "data": data,
            "call_value": value,
            "visible": true,
        }),
    )
}

/// Последнее слово ответа контракта числом: у оценок нужная сумма стоит последней.
fn last_word(reply: &Value) -> Option<u128> {
    let text = reply["constant_result"][0].as_str()?;
    // отменённый вызов тоже возвращает данные: текст причины
    let failed = reply["result"]["result"].as_bool() != Some(true)
        || reply["result"]["message"].as_str().is_some();
    if failed || text.len() < 64 {
        return None;
    }
    let word = &text[text.len() - 64..];
    u128::from_str_radix(&word[32..], 16)
        .ok()
        .filter(|_| word[..32].bytes().all(|b| b == b'0'))
}

/// Оценка V2: `getAmountsOut(сумма, путь)`.
fn v2_out(net: &dyn Net, server: &str, from: &str, amount: u128, path: &[[u8; 20]]) -> u128 {
    let mut data = format!(
        "d06ca61f{}{}{}",
        word(amount),
        word(0x40),
        word(path.len() as u128)
    );
    for token in path {
        data.push_str(&address_word(token));
    }
    dry(net, server, from, &V2.address, 0, &data)
        .ok()
        .and_then(|r| last_word(&r))
        .unwrap_or(0)
}

/// Оценка V3 через пул с комиссией `fee`:
/// `quoteExactInputSingle(отдаваемое, получаемое, комиссия, сумма, 0)`. Ноль: пула нет.
fn v3_out(
    net: &dyn Net,
    server: &str,
    from: &str,
    amount: u128,
    (give, get): ([u8; 20], [u8; 20]),
    fee: u32,
) -> u128 {
    let data = format!(
        "f7729d43{}{}{}{}{}",
        address_word(&give),
        address_word(&get),
        word(u128::from(fee)),
        word(amount),
        word(0)
    );
    dry(net, server, from, &QUOTER, 0, &data)
        .ok()
        .and_then(|r| last_word(&r))
        .unwrap_or(0)
}

/// Лучшая из оценок `quotes`.
pub fn quote(
    net: &dyn Net,
    server: &str,
    from: &str,
    pair: (Option<[u8; 20]>, Option<[u8; 20]>),
    amount_in: u128,
) -> Result<Quote, String> {
    Ok(quotes(net, server, from, pair, amount_in)?.swap_remove(0))
}

/// Спросить курс у V2 и у пулов V3: все найденные маршруты, лучший первым. У каждого свой
/// остаток отдаваемого и своё разрешение роутеру. `None` вместо токена это TRX. Оценки идут
/// разом: через Tor каждый запрос занимает секунды.
pub fn quotes(
    net: &dyn Net,
    server: &str,
    from: &str,
    (give, get): (Option<[u8; 20]>, Option<[u8; 20]>),
    amount_in: u128,
) -> Result<Vec<Quote>, String> {
    let (kind, path) = dex::route(&V2, give, get)
        .ok_or_else(|| tr!("такую пару здесь не поменять").to_string())?;
    let pair = (give.unwrap_or(WTRX), get.unwrap_or(WTRX));
    let (v2, v3) = std::thread::scope(|s| {
        let v2 = s.spawn(|| v2_out(net, server, from, amount_in, &path));
        let v3: Vec<_> = FEES
            .map(|fee| s.spawn(move || (v3_out(net, server, from, amount_in, pair, fee), fee)))
            .into_iter()
            .collect();
        (
            v2.join().unwrap_or(0),
            v3.into_iter()
                .filter_map(|t| t.join().ok())
                .max()
                .unwrap_or((0, 0)),
        )
    });
    if v2 == 0 && v3.0 == 0 {
        return Err(tr!("Курс не получен: возможно, такой пары нет или сумма слишком мала").into());
    }
    let mut found = vec![];
    if v2 > 0 {
        found.push((V2, None, path, v2));
    }
    if v3.0 > 0 {
        found.push((V3, Some(v3.1), vec![pair.0, pair.1], v3.0));
    }
    found.sort_by_key(|route| std::cmp::Reverse(route.3));
    let mut routes = vec![];
    let mut blocked = None;
    for (router, fee, path, out) in found {
        let (allowed, have) = match give {
            None => (true, u128::from(balance(net, server, from)?)),
            Some(token) => {
                let me = tron::parse_address(from)?;
                let owner = address_word(me[1..].try_into().expect("20 байт"));
                let ask = |data: String| {
                    dry(net, server, from, &token, 0, &data).and_then(|r| {
                        last_word(&r)
                            .ok_or_else(|| tr!("сервер ответил не так, как ожидалось").to_string())
                    })
                };
                // allowance(владелец, кому разрешено) и balanceOf(владелец)
                let allowance = ask(format!("dd62ed3e{owner}{}", address_word(&router.address)))?;
                // USDT не даёт сменить ненулевое разрешение: сначала его надо истратить.
                // Маршрут через этот роутер сейчас закрыт, второй остаётся
                if full(&token) == TRON_USDT && allowance > 0 && allowance < amount_in {
                    blocked = Some(
                        tr!(
                            "Контракту обмена уже разрешена меньшая сумма: {amount} USDT. Обменяйте её, тогда можно будет разрешить новую",
                            amount = keywarden_core::evm::units_text(allowance, 6)
                        )
                        .to_string(),
                    );
                    continue;
                }
                (allowance >= amount_in, ask(format!("70a08231{owner}"))?)
            }
        };
        routes.push(Quote {
            kind,
            path,
            amount_in,
            out,
            allowed,
            have,
            router,
            fee,
        });
    }
    if routes.is_empty() {
        return Err(blocked.unwrap_or_else(|| {
            tr!("Курс не получен: возможно, такой пары нет или сумма слишком мала").to_string()
        }));
    }
    Ok(routes)
}

/// Сколько `spender` может потратить токена `token` с адреса `from` (TRON). `None`: без
/// предела, `Some(0)`: разрешения нет.
pub fn allowance(
    net: &dyn Net,
    server: &str,
    from: &str,
    token: &[u8; 20],
    spender: &[u8; 20],
) -> Result<Option<u128>, String> {
    let owner = tron::parse_address(from)?;
    let owner: [u8; 20] = owner[1..].try_into().expect("20 байт");
    let data = crate::approvals::allowance_data(&owner, spender);
    let reply = dry(net, server, from, token, 0, &data)?;
    let failed = reply["result"]["result"].as_bool() != Some(true);
    let text = reply["constant_result"][0].as_str().filter(|_| !failed);
    crate::approvals::word_amount(text.unwrap_or_default())
}

/// Сколько sun на адресе.
pub fn balance(net: &dyn Net, server: &str, from: &str) -> Result<u64, String> {
    let account = chains::post_json(
        net,
        from,
        &format!("{}/wallet/getaccount", server.trim_end_matches('/')),
        json!({"address": from, "visible": true}),
    )?;
    // у адреса, которого сеть ещё не видела, ответ пустой
    Ok(account["balance"].as_u64().unwrap_or(0))
}

/// Вызов по оценке: какому контракту, сколько sun приложить и данные. Разрешение на точную
/// сумму, если его ещё нет, иначе сам обмен. `to`: кому придёт результат; `bps`: допуск курса.
pub fn call(q: &Quote, to: [u8; 20], bps: u32, now: u64) -> ([u8; 20], u64, Vec<u8>) {
    if !q.allowed {
        let approval = Approval {
            spender: q.router.address,
            amount: q.amount_in,
        };
        return (q.path[0], 0, approval.data());
    }
    let value = if q.kind == Kind::CoinForTokens {
        u64::try_from(q.amount_in).unwrap_or(u64::MAX)
    } else {
        0
    };
    let (min_out, deadline) = (dex::floor(q.out, bps), now + DEADLINE);
    let data = match q.fee {
        Some(fee) => Single {
            token_in: q.path[0],
            token_out: q.path[1],
            fee,
            to,
            deadline,
            amount_in: q.amount_in,
            min_out,
            unwrap: q.kind == Kind::TokensForCoin,
        }
        .data(),
        None => Swap {
            kind: q.kind,
            amount_in: q.amount_in,
            min_out,
            path: q.path.clone(),
            to,
            deadline,
        }
        .data(),
    };
    (q.router.address, value, data)
}

/// Сколько энергии сеть потратит на вызов. Заодно сеть его прогоняет: вызов, который не
/// выполнится (курс ушёл, не хватает токена), она так и назовёт.
pub fn energy(
    net: &dyn Net,
    server: &str,
    from: &str,
    contract: &[u8; 20],
    value: u64,
    data: &[u8],
) -> Result<u64, String> {
    let hex = data_encoding::HEXLOWER.encode(data);
    let reply = dry(net, server, from, contract, value, &hex)?;
    let failed = reply["result"]["result"].as_bool() != Some(true)
        || reply["result"]["message"].as_str().is_some();
    match reply["energy_used"].as_u64() {
        Some(energy) if energy > 0 && !failed => Ok(energy),
        _ => {
            tracing::debug!("TRON: {}", reply["result"]);
            Err(tr!("Сеть не выполнит этот обмен: спросите курс заново").into())
        }
    }
}

/// Данные транзакции для подписи (hex). Как и переводы, их собирает узел, а ответ
/// разбирается и сверяется с тем, что просили.
pub fn raw(
    net: &dyn Net,
    server: &str,
    from: &str,
    contract: &[u8; 20],
    value: u64,
    data: &[u8],
    fee_limit: u64,
) -> Result<String, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let reply = chains::post_json(
        net,
        from,
        &format!(
            "{}/wallet/triggersmartcontract",
            server.trim_end_matches('/')
        ),
        json!({
            "owner_address": from,
            "contract_address": full(contract),
            "data": data_encoding::HEXLOWER.encode(data),
            "fee_limit": fee_limit,
            "call_value": value,
            "visible": true,
        }),
    )?;
    if reply["result"]["result"].as_bool() != Some(true) {
        let reason = reply["result"]["message"].as_str().unwrap_or_default();
        tracing::debug!("TRON: {reply}");
        return Err(tr!("сеть отклонила запрос: {reason}", reason = reason));
    }
    let hex = reply["transaction"]["raw_data_hex"]
        .as_str()
        .ok_or_else(bad)?;
    let bytes = data_encoding::HEXLOWER_PERMISSIVE
        .decode(hex.as_bytes())
        .map_err(|_| bad())?;
    let t = tron::Trigger::parse(&bytes)?;
    if t.from != tron::parse_address(from)?
        || t.contract[1..] != contract[..]
        || t.value != value
        || t.data != data
        || t.fee_limit > fee_limit
    {
        return Err(tr!("сервер собрал не ту операцию: отправка остановлена").into());
    }
    Ok(hex.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use keywarden_core::sun;

    const ME: [u8; 20] = [0x11; 20];
    const NOW: u64 = 1_800_000_000;

    fn usdt() -> [u8; 20] {
        tron::parse_address(TRON_USDT).unwrap()[1..]
            .try_into()
            .unwrap()
    }

    fn quoted(give: Option<[u8; 20]>, get: Option<[u8; 20]>, fee: Option<u32>) -> Quote {
        let (kind, path) = dex::route(&V2, give, get).unwrap();
        Quote {
            kind,
            path: match fee {
                Some(_) => vec![give.unwrap_or(WTRX), get.unwrap_or(WTRX)],
                None => path,
            },
            amount_in: 100_000_000,
            out: 350_000_000,
            allowed: true,
            have: 100_000_000,
            router: if fee.is_some() { V3 } else { V2 },
            fee,
        }
    }

    #[test]
    fn built_calls_are_exactly_what_keywarden_agrees_to_sign() {
        for fee in [None, Some(500)] {
            let router = if fee.is_some() { V3 } else { V2 };
            // разрешения ещё нет: первым идёт вызов самого токена, на точную сумму
            let q = Quote {
                allowed: false,
                ..quoted(Some(usdt()), None, fee)
            };
            let (contract, value, data) = call(&q, ME, 100, NOW);
            assert_eq!((contract, value), (usdt(), 0));
            match sun::review(&contract, 0, &data, NOW) {
                Ok(sun::Call::Approve(r, a)) => {
                    assert_eq!((r, a.amount), (router, 100_000_000))
                }
                other => panic!("{other:?}"),
            }
            // токен на TRX и TRX на токен: вызов роутера, TRX идёт суммой транзакции
            for (give, get) in [(Some(usdt()), None), (None, Some(usdt()))] {
                let (contract, value, data) = call(&quoted(give, get, fee), ME, 100, NOW);
                assert_eq!(contract, router.address);
                assert_eq!(value, if give.is_none() { 100_000_000 } else { 0 });
                let reviewed = sun::review(&contract, u128::from(value), &data, NOW).unwrap();
                let (to, min_out) = match reviewed {
                    sun::Call::Swap(s) => (s.to, s.min_out),
                    sun::Call::Single(s) => {
                        assert_eq!(s.unwrap, get.is_none());
                        (s.to, s.min_out)
                    }
                    other => panic!("{other:?}"),
                };
                assert_eq!((to, min_out), (ME, 346_500_000));
            }
        }
    }

    #[test]
    fn contract_replies_are_read_from_the_last_word_and_reverts_are_not_numbers() {
        let ok = json!({"result": {"result": true},
            "constant_result": [format!("{}{}", word(1), word(28_513_923))]});
        assert_eq!(last_word(&ok), Some(28_513_923));
        let reverted = json!({"result": {"result": true, "message": "REVERT opcode executed"},
            "constant_result": [""]});
        assert_eq!(last_word(&reverted), None);
        let failed = json!({"result": {"code": "CONTRACT_VALIDATE_ERROR"},
            "constant_result": [word(5)]});
        assert_eq!(last_word(&failed), None);
    }

    struct Direct;
    impl Net for Direct {
        fn agent(&self, _: &str) -> Option<ureq::Agent> {
            Some(ureq::agent())
        }
        fn socks(&self, _: &str) -> Option<crate::tor::Socks> {
            None
        }
    }

    /// Живая сеть: `cargo test -p keywarden-wallet sun:: -- --ignored --nocapture`.
    /// Контракты называют ту же фабрику и тот же обёрнутый TRX, что вшиты в Keywarden;
    /// TRX меняется на USDT в обе стороны, а сеть соглашается выполнить собранные вызовы.
    #[test]
    #[ignore]
    fn real_contracts_quote_and_accept_the_built_calls() {
        use keywarden_core::wallet_derive::Coin;
        let server = chains::default_server(Coin::Tron, false);
        // чужой адрес с TRX: при прогоне сеть подпись не сверяет
        let rich = "TFcGRibu5hZYa3ma17SD7ZVvGnB5XSXJ9t";
        let wrapped = data_encoding::HEXLOWER.encode(&WTRX);
        for (contract, selector) in [
            (V2.address, "ad5c4648"), // WETH()
            (V3.address, "4aa4a4fc"), // WETH9()
            (QUOTER, "4aa4a4fc"),
        ] {
            let reply = dry(&Direct, server, rich, &contract, 0, selector).unwrap();
            let text = reply["constant_result"][0].as_str().unwrap();
            assert!(text.ends_with(&wrapped), "{}", full(&contract));
        }
        let trx = 100_000_000;
        let v2 = v2_out(&Direct, server, rich, trx, &[WTRX, usdt()]);
        let v3 = v3_out(&Direct, server, rich, trx, (WTRX, usdt()), 500);
        println!("100 TRX: V2 {v2} V3 {v3}");
        // TRX стоит больше цента и меньше десяти долларов
        for out in [v2, v3] {
            assert!((1_000_000..1_000_000_000).contains(&out), "{out}");
        }
        let q = quote(&Direct, server, rich, (None, Some(usdt())), trx).unwrap();
        assert_eq!(q.out, v2.max(v3));
        println!("лучший: {} {:?}", q.router.name, q.fee);
        let me: [u8; 20] = tron::parse_address(rich).unwrap()[1..].try_into().unwrap();
        let now = chrono::Utc::now().timestamp() as u64;
        // оба роутера: вызов собирается, сеть его прогоняет, а узел собирает ту же транзакцию
        for (router, fee, out) in [(V2, None, v2), (V3, Some(500), v3)] {
            let q = Quote {
                router,
                fee,
                out,
                path: vec![WTRX, usdt()],
                ..q.clone()
            };
            let (contract, value, data) = call(&q, me, 100, now);
            let energy = energy(&Direct, server, rich, &contract, value, &data).unwrap();
            println!("{}: энергия {energy}", router.name);
            let hex = raw(&Direct, server, rich, &contract, value, &data, energy * 200).unwrap();
            let bytes = data_encoding::HEXLOWER.decode(hex.as_bytes()).unwrap();
            assert!(matches!(
                tron::Action::parse(&bytes, now),
                Ok(tron::Action::Swap(..))
            ));
        }
        // обратно: USDT на TRX, оценка есть у обоих
        let back = quote(&Direct, server, rich, (Some(usdt()), None), 100_000_000);
        println!(
            "100 USDT: {:?}",
            back.map(|q| (q.router.name, q.out, q.allowed))
        );
    }
}
