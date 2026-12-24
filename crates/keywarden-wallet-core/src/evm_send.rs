//! Перевод в Ethereum и BNB Smart Chain: что спросить у сети перед переводом, цена газа,
//! поиск застрявшего перевода для замены. Подписывает Keywarden.

use crate::chains::{self, Net};
use crate::dex::hex_u128;
use keywarden_core::evm::{self, Token, Tx};
use keywarden_core::tr;
use serde_json::{Value, json};

/// Газ обычного перевода монеты сети: величина задана самой сетью.
pub const PLAIN_GAS: u64 = 21_000;
/// Газ перевода токена до точной оценки: с запасом, чтобы итог в форме не занижался.
pub const TOKEN_GAS: u64 = 80_000;
/// Насколько цена газа выше рыночной на трёх скоростях, в процентах.
pub const SPEED: [u128; 3] = [100, 115, 140];

/// Что нужно знать о счёте перед переводом.
#[derive(Debug, Clone)]
pub struct Ready {
    /// номер следующего перевода с учётом тех, что ждут в очереди сети
    pub nonce: u64,
    /// номер первого перевода, который ещё не в блоке; меньше `nonce`: очередь не пуста
    pub mined: u64,
    pub gas_price: u128,
    pub balance: u128,
    /// известные токены сети и сколько их на этом адресе
    pub tokens: Vec<(Token, u128)>,
}

pub fn prepare(net: &dyn Net, server: &str, from: &str, listed: &[Token]) -> Result<Ready, String> {
    let ask = |method: &str, params: Value| chains::rpc(net, from, server, method, params);
    let owner = evm::parse_address(from)?;
    let mut tokens = vec![];
    for token in listed {
        // balanceOf(адрес)
        let data = format!(
            "0x70a08231{}{}",
            "0".repeat(24),
            data_encoding::HEXLOWER.encode(&owner)
        );
        let call = json!([{"to": token.contract, "data": data}, "latest"]);
        // токен, о котором сервер не ответил, просто не предлагается к отправке
        if let Ok(v) = ask("eth_call", call).and_then(|v| hex_u128(&v)) {
            tokens.push((*token, v));
        }
    }
    Ok(Ready {
        nonce: hex_u128(&ask("eth_getTransactionCount", json!([from, "pending"]))?)? as u64,
        mined: hex_u128(&ask("eth_getTransactionCount", json!([from, "latest"]))?)? as u64,
        gas_price: hex_u128(&ask("eth_gasPrice", json!([]))?)?,
        balance: hex_u128(&ask("eth_getBalance", json!([from, "latest"]))?)?,
        tokens,
    })
}

/// Своя цена газа из поля, в gwei. Выше рыночной в 50 раз это почти наверняка опечатка.
pub fn own_gas_price(text: &str, market: u128) -> Result<u128, String> {
    let price = evm::parse_units(text.trim().replace(',', ".").as_str(), 9)
        .map_err(|_| tr!("укажите цену газа числом, в gwei").to_string())?;
    if price == 0 {
        return Err(tr!("цена газа больше нуля").into());
    }
    if price > market.max(1_000_000_000).saturating_mul(50) {
        return Err(tr!("цена газа в 50 раз выше обычной: проверьте число").into());
    }
    Ok(price)
}

/// Цена газа для замены перевода. Сеть принимает замену, только если она дороже прежней
/// не меньше чем на десятую часть; берём с запасом и не ниже быстрой рыночной.
pub fn replace_price(old: Option<u128>, market: u128) -> u128 {
    let fast = market * SPEED[2] / 100;
    old.map_or(fast * 2, |old| fast.max(old + old / 8 + 1))
}

/// Перевод с этим номером из тех, что кошелёк отправлял сам и что ещё не в блоке.
pub fn queued(
    net: &dyn Net,
    server: &str,
    from: &str,
    hashes: &[String],
    nonce: u64,
) -> Option<(Tx, u128)> {
    hashes.iter().find_map(|hash| {
        let t = chains::rpc(net, from, server, "eth_getTransactionByHash", json!([hash])).ok()?;
        if !t["blockNumber"].is_null() || hex_u128(&t["nonce"]).ok()? as u64 != nonce {
            return None;
        }
        let price = hex_u128(&t["gasPrice"]).ok()?;
        let data = t["input"].as_str()?.trim_start_matches("0x");
        let tx = Tx {
            nonce,
            gas_price: price,
            gas: hex_u128(&t["gas"]).ok()? as u64,
            to: evm::parse_address(t["to"].as_str()?).ok()?,
            value: hex_u128(&t["value"]).ok()?,
            data: data_encoding::HEXLOWER_PERMISSIVE
                .decode(data.as_bytes())
                .ok()?,
            chain_id: 0,
        };
        // поля пришли от сервера: замену строим, только если они дают тот самый хеш,
        // который кошелёк запомнил при отправке. Иначе сервер подменил получателя
        let bytes = |name: &str| {
            data_encoding::HEXLOWER_PERMISSIVE
                .decode(t[name].as_str()?.trim_start_matches("0x").as_bytes())
                .ok()
        };
        let mine = data_encoding::HEXLOWER_PERMISSIVE
            .decode(hash.trim_start_matches("0x").as_bytes())
            .ok()?;
        let v = hex_u128(&t["v"]).ok()?;
        if tx.signed_hash(v, &bytes("r")?, &bytes("s")?)[..] != mine[..] {
            tracing::warn!("сервер вернул не ту транзакцию, что кошелёк отправлял");
            return None;
        }
        Some((tx, price))
    })
}
