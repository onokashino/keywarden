//! Обмен на DEX: курс спрашивается у самого контракта-роутера, вызов собирается здесь.
//! Собранное разбирает и показывает Keywarden (`keywarden_core::dex`): кошелёк не может
//! подсунуть ему ни чужого получателя, ни обмен без нижней границы.

use crate::chains::{self, Net};
use keywarden_core::dex::{Approval, Kind, Router, Swap};
use keywarden_core::evm::{self, Tx};
use keywarden_core::tr;
use serde_json::json;

/// Сколько секунд обмен может ждать блока: позже контракт его отменит.
const DEADLINE: u64 = 1200;

/// Нижняя граница: оценка минус допуск (в сотых долях процента). Если курс уйдёт дальше,
/// обмен не состоится.
pub fn floor(out: u128, bps: u32) -> u128 {
    out - out / 10_000 * u128::from(bps) - out % 10_000 * u128::from(bps) / 10_000
}

/// Оценка обмена и всё, что нужно для сборки вызова.
#[derive(Debug, Clone)]
pub struct Quote {
    pub kind: Kind,
    pub path: Vec<[u8; 20]>,
    pub amount_in: u128,
    /// сколько придёт по текущему курсу, комиссия пула уже учтена
    pub out: u128,
    /// роутеру уже разрешено потратить эту сумму токена (у монеты сети всегда да)
    pub allowed: bool,
    /// сколько отдаваемого есть на адресе
    pub have: u128,
    /// через какой роутер идёт обмен
    pub router: Router,
    /// комиссия пула, если роутер выбирает пул по ней (SunSwap V3)
    pub fee: Option<u32>,
}

/// Путь обмена. `None` вместо токена это монета сети; монета меняется через обёрнутую.
pub fn route(
    r: &Router,
    give: Option<[u8; 20]>,
    get: Option<[u8; 20]>,
) -> Option<(Kind, Vec<[u8; 20]>)> {
    match (give, get) {
        (None, Some(t)) if t != r.wrapped => Some((Kind::CoinForTokens, vec![r.wrapped, t])),
        (Some(t), None) if t != r.wrapped => Some((Kind::TokensForCoin, vec![t, r.wrapped])),
        (Some(a), Some(b)) if a != b => Some((
            Kind::TokensForTokens,
            if a == r.wrapped || b == r.wrapped {
                vec![a, b]
            } else {
                vec![a, r.wrapped, b]
            },
        )),
        _ => None,
    }
}

fn word(v: u128) -> String {
    format!("{v:064x}")
}

fn address_word(a: &[u8; 20]) -> String {
    format!("{:0>64}", data_encoding::HEXLOWER.encode(a))
}

/// Данные вызова `getAmountsOut(сумма, путь)`.
fn amounts_call(amount: u128, path: &[[u8; 20]]) -> String {
    let mut data = format!(
        "0xd06ca61f{}{}{}",
        word(amount),
        word(0x40),
        word(path.len() as u128)
    );
    for token in path {
        data.push_str(&address_word(token));
    }
    data
}

/// Спросить курс у роутера, остаток отдаваемого, а у токена ещё и выданное роутеру
/// разрешение. Запросов два или три: через Tor каждый идёт секунды.
pub fn quote(
    net: &dyn Net,
    server: &str,
    r: &Router,
    from: &str,
    (give, get): (Option<[u8; 20]>, Option<[u8; 20]>),
    amount_in: u128,
) -> Result<Quote, String> {
    let (kind, path) =
        route(r, give, get).ok_or_else(|| tr!("такую пару здесь не поменять").to_string())?;
    let call = |to: &[u8; 20], data: String| {
        let params = json!([{"to": evm::address_text(to), "data": data}, "latest"]);
        chains::rpc(net, from, server, "eth_call", params).and_then(|v| hex_u128(&v))
    };
    // ответ это массив сумм по шагам пути: нужная стоит последней
    let out = call(&r.address, amounts_call(amount_in, &path)).map_err(|e| {
        tr!(
            "Курс не получен, возможно такой пары нет: {reason}",
            reason = e
        )
    })?;
    if out == 0 {
        return Err(tr!("Сумма слишком мала: по курсу выходит ноль").into());
    }
    let (allowed, have) = match give {
        None => {
            let have = chains::rpc(net, from, server, "eth_getBalance", json!([from, "latest"]))
                .and_then(|v| hex_u128(&v))?;
            (true, have)
        }
        Some(token) => {
            let owner = address_word(&evm::parse_address(from)?);
            // allowance(владелец, кому разрешено) и balanceOf(владелец)
            let allowance = format!("0xdd62ed3e{owner}{}", address_word(&r.address));
            (
                call(&token, allowance)? >= amount_in,
                call(&token, format!("0x70a08231{owner}"))?,
            )
        }
    };
    Ok(Quote {
        kind,
        path,
        amount_in,
        out,
        allowed,
        have,
        router: *r,
        fee: None,
    })
}

/// Транзакция по оценке: разрешение на точную сумму, если его ещё нет, иначе сам обмен.
/// Номер, цена газа и газ в ней нулевые: их спрашивает у сети `finish`.
/// `to`: кому придёт результат; `bps`: допуск курса.
pub fn call(r: &Router, q: &Quote, to: [u8; 20], bps: u32, chain_id: u64, now: u64) -> Tx {
    let base = Tx {
        nonce: 0,
        gas_price: 0,
        gas: 0,
        to: r.address,
        value: 0,
        data: vec![],
        chain_id,
    };
    if !q.allowed {
        return Tx {
            to: q.path[0],
            data: Approval {
                spender: r.address,
                amount: q.amount_in,
            }
            .data(),
            ..base
        };
    }
    let swap = Swap {
        kind: q.kind,
        amount_in: q.amount_in,
        min_out: floor(q.out, bps),
        path: q.path.clone(),
        to,
        deadline: now + DEADLINE,
    };
    Tx {
        value: if q.kind == Kind::CoinForTokens {
            q.amount_in
        } else {
            0
        },
        data: swap.data(),
        ..base
    }
}

/// Дописать то, что знает только сеть: номер перевода, цену газа и газ. Заодно сеть
/// прогоняет вызов (обмен, который не выполнится, она оценивать откажется), а здесь
/// проверяется, что монеты сети хватит на комиссию и на сумму.
pub fn finish(net: &dyn Net, server: &str, from: &str, mut tx: Tx) -> Result<Tx, String> {
    let ask = |method: &str, params| {
        chains::rpc(net, from, server, method, params).and_then(|v| hex_u128(&v))
    };
    tx.nonce = ask("eth_getTransactionCount", json!([from, "pending"]))? as u64;
    // обмен ограничен по времени: цена газа с запасом над рыночной
    tx.gas_price = ask("eth_gasPrice", json!([]))? * 125 / 100;
    let balance = ask("eth_getBalance", json!([from, "latest"]))?;
    let params = json!([{
        "from": from,
        "to": evm::address_text(&tx.to),
        "value": format!("0x{:x}", tx.value),
        "data": format!("0x{}", data_encoding::HEXLOWER.encode(&tx.data)),
    }]);
    let gas = ask("eth_estimateGas", params)?;
    tx.gas = (gas * 130 / 100) as u64;
    let fee = tx.gas_price * u128::from(tx.gas);
    if tx.value.checked_add(fee).is_none_or(|all| all > balance) {
        return Err(tr!("не хватает средств вместе с комиссией").into());
    }
    Ok(tx)
}

/// Число из ответа узла: шестнадцатеричная строка, у вызова контракта последние 32 цифры.
pub fn hex_u128(v: &serde_json::Value) -> Result<u128, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let text = v.as_str().ok_or_else(bad)?.trim_start_matches("0x");
    // длинный ответ вызова контракта: число в последних 32 цифрах
    let text = &text[text.len().saturating_sub(32)..];
    if text.is_empty() {
        return Ok(0);
    }
    u128::from_str_radix(text, 16).map_err(|_| bad())
}

#[cfg(test)]
mod tests {
    use super::{Quote, amounts_call, call, floor, quote, route};

    #[test]
    fn floor_takes_the_tolerance_off_without_overflow() {
        assert_eq!(floor(1_000_000, 50), 995_000);
        assert_eq!(floor(1_000_000, 300), 970_000);
        assert_eq!(floor(99, 100), 99);
        assert!(floor(u128::MAX, 300) < u128::MAX);
    }
    use keywarden_core::dex::{self, Call, Kind, ROUTERS};
    use keywarden_core::evm;

    const ME: [u8; 20] = [0x11; 20];
    const NOW: u64 = 1_800_000_000;

    fn usdt() -> [u8; 20] {
        evm::parse_address(evm::tokens(1)[0].contract).unwrap()
    }

    fn quoted(kind: Kind, path: Vec<[u8; 20]>, allowed: bool) -> Quote {
        Quote {
            kind,
            path,
            amount_in: 5_000_000,
            out: 2_000_000_000_000_000,
            allowed,
            have: 5_000_000,
            router: ROUTERS[0],
            fee: None,
        }
    }

    #[test]
    fn routes_go_through_the_wrapped_coin() {
        let r = ROUTERS[0];
        let (usdt, dai) = (usdt(), [0x22; 20]);
        assert_eq!(
            route(&r, None, Some(usdt)),
            Some((Kind::CoinForTokens, vec![r.wrapped, usdt]))
        );
        assert_eq!(
            route(&r, Some(usdt), Some(dai)),
            Some((Kind::TokensForTokens, vec![usdt, r.wrapped, dai]))
        );
        // монету на её же обёртку и токен на себя здесь не меняют
        assert_eq!(route(&r, None, Some(r.wrapped)), None);
        assert_eq!(route(&r, Some(usdt), Some(usdt)), None);
        assert_eq!(route(&r, None, None), None);
    }

    #[test]
    fn built_calls_are_exactly_what_keywarden_agrees_to_sign() {
        let r = ROUTERS[0];
        let (kind, path) = route(&r, Some(usdt()), None).unwrap();
        // разрешения ещё нет: первой идёт транзакция к самому токену, на точную сумму
        let approve = call(&r, &quoted(kind, path.clone(), false), ME, 100, 1, NOW);
        assert_eq!(approve.to, usdt());
        match dex::review(&approve, NOW) {
            Ok(Some(Call::Approve(_, a))) => assert_eq!(a.amount, 5_000_000),
            other => panic!("{other:?}"),
        }
        let swap = call(&r, &quoted(kind, path, true), ME, 100, 1, NOW);
        match dex::review(&swap, NOW) {
            Ok(Some(Call::Swap(_, s))) => {
                assert_eq!(s.min_out, 1_980_000_000_000_000);
                assert_eq!(s.to, ME);
            }
            other => panic!("{other:?}"),
        }
        // монета сети идёт суммой транзакции
        let (kind, path) = route(&r, None, Some(usdt())).unwrap();
        let swap = call(&r, &quoted(kind, path, true), ME, 100, 1, NOW);
        assert_eq!(swap.value, 5_000_000);
        assert!(matches!(dex::review(&swap, NOW), Ok(Some(Call::Swap(..)))));
    }

    #[test]
    fn amounts_call_layout() {
        let data = amounts_call(1, &[[0xaa; 20], [0xbb; 20]]);
        assert!(data.starts_with("0xd06ca61f"));
        // номер функции, сумма, смещение, длина и два адреса
        assert_eq!(data.len(), 2 + 8 + 64 * 5);
        assert!(data.ends_with(&"bb".repeat(20)));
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

    /// Живые сети: `cargo test -p keywarden-wallet dex -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_routers_name_their_wrapped_coin_and_quote_it_for_usdt() {
        use keywarden_core::wallet_derive::Coin;
        let from = evm::address_text(&ME);
        for (r, coin) in ROUTERS.iter().zip([Coin::Eth, Coin::Bnb]) {
            let server = crate::chains::default_server(coin, false);
            // WETH(): обёрнутую монету роутер называет сам, вшитый адрес обязан совпасть
            let reply = crate::chains::rpc(
                &Direct,
                &from,
                server,
                "eth_call",
                serde_json::json!([{"to": evm::address_text(&r.address), "data": "0xad5c4648"}, "latest"]),
            )
            .unwrap();
            let wrapped = data_encoding::HEXLOWER.encode(&r.wrapped);
            assert!(reply.as_str().unwrap().ends_with(&wrapped), "{}", r.name);
            let token = evm::tokens(r.chain)[0];
            let usdt = evm::parse_address(token.contract).unwrap();
            let q = quote(
                &Direct,
                server,
                r,
                &from,
                (None, Some(usdt)),
                10u128.pow(18),
            )
            .unwrap();
            println!(
                "{}: 1 = {} USDT",
                r.name,
                evm::units_text(q.out, token.decimals)
            );
            // монета сети стоит больше ста долларов и меньше ста тысяч
            let dollar = 10u128.pow(token.decimals);
            assert!(q.out > 100 * dollar && q.out < 100_000 * dollar);
            assert!(q.allowed);
        }
    }
}
