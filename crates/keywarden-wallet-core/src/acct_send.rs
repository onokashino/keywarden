//! Перевод со счёта в Solana и TRON: что нужно, чтобы собрать его и проверить ответ сети.
//! Кошелёк готовит перевод, Keywarden разбирает его сам, показывает в своём окне и
//! подписывает, кошелёк отправляет подписанное в сеть.

use crate::chains::{self, Net};
use keywarden_core::swap::Memo;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_core::{sol, tron};
use serde_json::json;

/// Знаков после запятой у монеты сети.
pub fn decimals(coin: Coin) -> u32 {
    if coin == Coin::Sol { 9 } else { 6 }
}

/// Запас на комиссию TRON, sun, пока ресурсы адреса не известны. Столько же сеть берёт за
/// перевод на новый адрес: 1 TRX за его создание и до 0.1 TRX за место в блоке.
pub const TRON_RESERVE: u64 = 1_100_000;

/// Плата за приоритет Solana по уровню из формы: 0 без неё. Потолок вычислений взят с
/// запасом: перевод монеты тратит их сотни, перевод токена с созданием счёта десятки тысяч.
// ponytail: цены уровней постоянные; если их перестанет хватать, спрашивать у сети
// getRecentPrioritizationFees.
pub fn sol_priority(level: usize, token: bool) -> Option<sol::Priority> {
    let price = match level {
        1 => 10_000,
        2 => 100_000,
        _ => return None,
    };
    Some(sol::Priority {
        units: if token { 80_000 } else { 1_000 },
        price,
    })
}

/// Комиссия перевода Solana вместе с платой за приоритет, лампортов.
pub fn sol_fee(level: usize, token: bool) -> u64 {
    sol::FEE + sol_priority(level, token).map_or(0, |p| p.fee().unwrap_or(0))
}

/// Сколько уйдёт на комиссию сверх суммы (у TRON это верхняя оценка).
pub fn fee(coin: Coin) -> u64 {
    if coin == Coin::Sol {
        sol::FEE
    } else {
        TRON_RESERVE
    }
}

pub fn check_address(coin: Coin, text: &str) -> Result<(), String> {
    if coin == Coin::Sol {
        sol::parse_address(text).map(|_| ())
    } else {
        tron::parse_address(text).map(|_| ())
    }
}

/// Перевод TRX: данные транзакции для подписи (hex). Собирает их узел сети, но верить ему
/// на слово нельзя: ответ разбирается и сверяется с тем, что просили.
pub fn tron_raw(
    net: &dyn Net,
    server: &str,
    from: &str,
    to: &str,
    amount: u64,
) -> Result<String, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let reply = chains::post_json(
        net,
        from,
        &format!("{}/wallet/createtransaction", server.trim_end_matches('/')),
        json!({"owner_address": from, "to_address": to, "amount": amount, "visible": true}),
    )?;
    if let Some(error) = reply["Error"].as_str() {
        tracing::debug!("TRON: {error}");
        return Err(tr!("сеть отклонила запрос: {reason}", reason = error));
    }
    let hex = reply["raw_data_hex"].as_str().ok_or_else(bad)?;
    let raw = data_encoding::HEXLOWER_PERMISSIVE
        .decode(hex.as_bytes())
        .map_err(|_| bad())?;
    let t = tron::Transfer::parse(&raw)?;
    if t.from != tron::parse_address(from)?
        || t.to != tron::parse_address(to)?
        || t.amount != amount
    {
        return Err(tr!("сервер собрал не тот перевод: отправка остановлена").into());
    }
    Ok(hex.to_lowercase())
}

/// Аргументы вызова контракта: адрес (без служебного байта) и число, по 32 байта.
pub fn abi_address(address: &str) -> Result<String, String> {
    let a = tron::parse_address(address)?;
    Ok(format!(
        "{}{}",
        "0".repeat(24),
        data_encoding::HEXLOWER.encode(&a[1..])
    ))
}

/// Балансы известных токенов на адресе. Токен, о котором сеть не ответила, не предлагается.
pub fn tron_tokens(
    net: &dyn Net,
    server: &str,
    from: &str,
    listed: &[tron::Token],
) -> Vec<(tron::Token, u128)> {
    let Ok(owner) = abi_address(from) else {
        return vec![];
    };
    let url = format!(
        "{}/wallet/triggerconstantcontract",
        server.trim_end_matches('/')
    );
    listed
        .iter()
        .filter_map(|token| {
            let reply = chains::post_json(
                net,
                from,
                &url,
                json!({
                    "owner_address": from,
                    "contract_address": token.contract,
                    "function_selector": "balanceOf(address)",
                    "parameter": owner,
                    "visible": true,
                }),
            )
            .ok()?;
            let word = reply["constant_result"][0].as_str()?;
            let tail = &word[word.len().saturating_sub(32)..];
            Some((*token, u128::from_str_radix(tail, 16).ok()?))
        })
        .collect()
}

/// Перевод токена TRC-20: данные транзакции для подписи (hex). Как и перевод монеты, их
/// собирает узел, а ответ разбирается и сверяется с тем, что просили.
pub fn tron_token_raw(
    net: &dyn Net,
    server: &str,
    from: &str,
    to: &str,
    contract: &str,
    amount: u128,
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
            "contract_address": contract,
            "function_selector": "transfer(address,uint256)",
            "parameter": format!("{}{amount:064x}", abi_address(to)?),
            "fee_limit": fee_limit,
            "call_value": 0,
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
    let raw = data_encoding::HEXLOWER_PERMISSIVE
        .decode(hex.as_bytes())
        .map_err(|_| bad())?;
    let t = tron::TokenTransfer::parse(&raw)?;
    if t.from != tron::parse_address(from)?
        || t.to != tron::parse_address(to)?
        || t.contract != tron::parse_address(contract)?
        || t.amount != amount
        || t.fee_limit > fee_limit
    {
        return Err(tr!("сервер собрал не тот перевод: отправка остановлена").into());
    }
    Ok(hex.to_lowercase())
}

/// Вписать пометку обмена в перевод, собранный узлом. Данные транзакции кошелёк пишет сам:
/// так же, как их потом разберёт Keywarden.
pub fn with_memo(hex: &str, memo: Memo, token: bool) -> Result<String, String> {
    let raw = data_encoding::HEXLOWER
        .decode(hex.as_bytes())
        .map_err(|e| e.to_string())?;
    let raw = if token {
        let mut t = tron::TokenTransfer::parse(&raw)?;
        t.memo = Some(memo);
        t.raw()
    } else {
        let mut t = tron::Transfer::parse(&raw)?;
        t.memo = Some(memo);
        t.raw()
    };
    Ok(data_encoding::HEXLOWER.encode(&raw))
}

/// Перевод SOL или токена (`token`: его адрес и число знаков): сообщение для подписи (hex).
/// Спрашивает у сети недавний блок.
pub fn sol_message(
    net: &dyn Net,
    server: &str,
    from: &str,
    to: &str,
    lamports: u64,
    token: Option<(&str, u32)>,
    level: usize,
) -> Result<String, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let latest = chains::rpc(
        net,
        from,
        server,
        "getLatestBlockhash",
        json!([{"commitment": "finalized"}]),
    )?;
    let blockhash = sol::parse_address(latest["value"]["blockhash"].as_str().ok_or_else(bad)?)
        .map_err(|_| bad())?;
    let (from, to) = (sol::parse_address(from)?, sol::parse_address(to)?);
    let priority = sol_priority(level, token.is_some());
    let message = match token {
        Some((mint, decimals)) => sol::TokenTransfer {
            from,
            to,
            mint: sol::parse_address(mint)?,
            amount: lamports,
            decimals: u8::try_from(decimals).map_err(|_| bad())?,
            blockhash,
            priority,
        }
        .message()?,
        None => sol::Transfer {
            from,
            to,
            lamports,
            blockhash,
            priority,
        }
        .message(),
    };
    Ok(data_encoding::HEXLOWER.encode(&message))
}

/// Проверка перевода сетью без отправки: сеть сама скажет, пройдёт ли он (диагностика).
pub fn sol_simulate(
    net: &dyn Net,
    server: &str,
    from: &str,
    to: &str,
    lamports: u64,
    token: Option<(&str, u32)>,
    level: usize,
) -> Result<String, String> {
    let message = sol_message(net, server, from, to, lamports, token, level)?;
    let message = data_encoding::HEXLOWER
        .decode(message.as_bytes())
        .map_err(|e| e.to_string())?;
    // подпись пустая: сеть её при такой проверке не сверяет
    let mut tx = vec![1];
    tx.extend_from_slice(&[0; 64]);
    tx.extend_from_slice(&message);
    let reply = chains::rpc(
        net,
        from,
        server,
        "simulateTransaction",
        json!([data_encoding::BASE64.encode(&tx), {"encoding": "base64", "sigVerify": false}]),
    )?;
    Ok(match &reply["value"]["err"] {
        serde_json::Value::Null => "ok".into(),
        e => e.to_string(),
    })
}

#[cfg(test)]
mod live {
    // не `use super::*`: вместе с ним приходит #[test] из gpui и подменяет обычный
    use super::sol_simulate;
    use crate::chains::Net;

    struct Direct;
    impl Net for Direct {
        fn agent(&self, _: &str) -> Option<ureq::Agent> {
            Some(ureq::agent())
        }
        fn socks(&self, _: &str) -> Option<crate::tor::Socks> {
            None
        }
    }

    /// Настоящая сеть проверяет собранные переводы без подписи и без отправки:
    /// `cargo test -p keywarden-wallet acctui::live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn solana_accepts_token_transfers_and_priority() {
        let server = "https://api.mainnet-beta.solana.com";
        // чужой адрес с USDC и SOL: подпись при такой проверке сеть не сверяет
        let from = "F1guLKi5uwqD2iaTupsoHnwBmSVbLhovmdSvER6XrMVB";
        let usdc = Some(("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", 6));
        // получатель без счёта USDC: счёт создаётся тем же переводом
        let fresh = "vines1vzrYbzLMRdu58ou5XTby4qAqVRLmqo36NKPTg";
        for (to, token, level) in [(fresh, usdc, 0), (fresh, usdc, 2), (fresh, None, 1)] {
            let verdict = sol_simulate(&Direct, server, from, to, 1000, token, level).unwrap();
            println!("{to} token={} level={level}: {verdict}", token.is_some());
            assert_eq!(verdict, "ok");
        }
        // неверное число знаков сеть отвергает: поэтому Keywarden может показывать сумму целиком
        let wrong = Some(("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", 9));
        assert_ne!(
            sol_simulate(&Direct, server, from, fresh, 1000, wrong, 0).unwrap(),
            "ok"
        );
    }

    /// Живая сеть: перевод, собранный узлом TRON, с вписанной пометкой остаётся тем, что
    /// Keywarden разберёт как обмен. Отправитель чужой: узел подпись не спрашивает.
    #[test]
    #[ignore]
    fn tron_node_transfers_take_the_memo() {
        use super::{tron_raw, tron_token_raw, with_memo};
        use crate::chains;
        use keywarden_core::swap::Memo;
        use keywarden_core::swap::TRON_USDT;
        use keywarden_core::tron::Action;
        use keywarden_core::wallet_derive::Coin;
        let server = chains::default_server(Coin::Tron, false);
        let (from, to) = (
            "TFcGRibu5hZYa3ma17SD7ZVvGnB5XSXJ9t",
            "TNPdqto8HiuMzoG7Vv9wyyYhWzCojLeHAF",
        );
        let memo = Memo {
            coin: Coin::Btc,
            dest: "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu".into(),
            limit: 150_000,
        };
        let parsed = |hex: String| {
            Action::parse(&data_encoding::HEXLOWER.decode(hex.as_bytes()).unwrap(), 0).unwrap()
        };
        let raw = tron_raw(&Direct, server, from, to, 5_000_000).unwrap();
        let Action::Trx(t) = parsed(with_memo(&raw, memo.clone(), false).unwrap()) else {
            panic!()
        };
        assert_eq!((t.amount, t.memo), (5_000_000, Some(memo.clone())));
        let raw =
            tron_token_raw(&Direct, server, from, to, TRON_USDT, 5_000_000, 30_000_000).unwrap();
        let Action::Token(t) = parsed(with_memo(&raw, memo.clone(), true).unwrap()) else {
            panic!()
        };
        assert_eq!((t.amount, t.memo), (5_000_000, Some(memo)));
    }
}
