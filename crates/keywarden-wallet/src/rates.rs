//! Курсы монет к обычным деньгам: сколько стоит то, что лежит в кошельке.
//!
//! Один запрос на все семь сетей сразу, без ключа и через Tor: по нему нельзя понять, какие
//! монеты есть у человека и сколько. Выключается в настройках.

use crate::chains::{self, Net};
use keywarden_core::wallet_derive::Coin;
use serde_json::Value;
use std::collections::HashMap;

/// Деньги, в которых можно показывать суммы: код, знак.
pub const FIATS: [(&str, &str); 3] = [("usd", "$"), ("eur", "€"), ("rub", "₽")];

const SOURCE: &str = "https://api.coingecko.com/api/v3/simple/price";

fn id(coin: Coin) -> &'static str {
    match coin {
        Coin::Btc => "bitcoin",
        Coin::Ltc => "litecoin",
        Coin::Doge => "dogecoin",
        Coin::Eth => "ethereum",
        Coin::Bnb => "binancecoin",
        Coin::Sol => "solana",
        Coin::Tron => "tron",
    }
}

/// Цена одной целой монеты каждой сети.
pub type Rates = HashMap<Coin, f64>;

fn parse(v: &Value, fiat: &str) -> Rates {
    Coin::ALL
        .into_iter()
        .filter_map(|c| Some((c, v[id(c)][fiat].as_f64().filter(|p| *p > 0.0)?)))
        .collect()
}

pub fn load(net: &dyn Net, fiat: &str) -> Result<Rates, String> {
    let ids: Vec<&str> = Coin::ALL.into_iter().map(id).collect();
    let url = format!("{SOURCE}?ids={}&vs_currencies={fiat}", ids.join(","));
    let rates = parse(&chains::get_json(net, "rates", &url)?, fiat);
    if rates.is_empty() {
        return Err(keywarden_core::tr!("сервер ответил не так, как ожидалось").into());
    }
    Ok(rates)
}

/// Сумма словами: «≈ $1 234.56». Мелочь меньше цента показывается как «< $0.01».
pub fn text(units: u128, decimals: u32, price: f64, fiat: &str) -> String {
    let sign = FIATS
        .iter()
        .find(|(c, _)| *c == fiat)
        .map_or("", |(_, s)| s);
    let value = units as f64 / 10f64.powi(decimals as i32) * price;
    if value > 0.0 && value < 0.01 {
        return format!("< {sign}0.01");
    }
    let cents = (value * 100.0).round() as u128;
    // тысячи разделяются пробелом: так читается в обоих языках
    let whole = (cents / 100).to_string();
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(' ');
        }
        grouped.push(c);
    }
    format!("≈ {sign}{grouped}.{:02}", cents % 100)
}

#[cfg(test)]
mod tests {
    use super::{parse, text};
    use keywarden_core::wallet_derive::Coin;
    use serde_json::json;

    #[test]
    fn prices_are_read_per_coin_and_missing_ones_are_skipped() {
        let v = json!({"bitcoin": {"usd": 58069, "eur": 53323}, "tron": {"usd": 0.29548},
            "solana": {"usd": 0}});
        let usd = parse(&v, "usd");
        assert_eq!(usd[&Coin::Btc], 58069.0);
        assert_eq!(usd[&Coin::Tron], 0.29548);
        assert!(!usd.contains_key(&Coin::Sol) && !usd.contains_key(&Coin::Eth));
        assert_eq!(parse(&v, "eur").len(), 1);
        assert!(parse(&json!({"status": "busy"}), "usd").is_empty());
    }

    #[test]
    fn sums_are_grouped_and_rounded_to_cents() {
        assert_eq!(text(150_000_000, 8, 58069.0, "usd"), "≈ $87 103.50");
        assert_eq!(text(1, 8, 58069.0, "usd"), "< $0.01");
        assert_eq!(text(0, 8, 58069.0, "eur"), "≈ €0.00");
        assert_eq!(text(2_500_000, 6, 24.33, "rub"), "≈ ₽60.83");
        assert_eq!(
            text(10u128.pow(18) * 1234, 18, 1000.0, "usd"),
            "≈ $1 234 000.00"
        );
    }
}
