//! Обмен между сетями через THORChain. Для сети-отправителя это перевод на адрес
//! хранилища с пометкой; пометку кошелёк пишет сам, а у сервера берёт только адрес
//! хранилища и оценку курса. Keywarden перед подписью разбирает пометку заново.

use crate::chains::{self, Net};
use keywarden_core::swap::{Memo, asset};
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use serde_json::Value;

/// Открытый шлюз к нодам THORChain: без ключа и учётной записи.
pub const NODE: &str = "https://gateway.liquify.com/chain/thorchain_api";

/// Оценка обмена. Суммы в единицах 10^-8 монеты: так считает THORChain во всех сетях.
#[derive(Debug, Clone, PartialEq)]
pub struct Quote {
    /// адрес хранилища в сети-отправителе
    pub inbound: String,
    /// контракт-роутер, если сеть-отправитель его требует (Ethereum, BNB)
    pub router: Option<String>,
    pub expected: u64,
    /// меньше этого отправлять нельзя: комиссии съедят всё
    pub min_in: u64,
    /// после этого времени (секунды Unix) адрес хранилища может смениться
    pub expiry: i64,
    /// сколько примерно ждать, секунды
    pub seconds: u64,
    /// все комиссии обмена, в сотых долях процента от суммы
    pub fee_bps: u64,
}

fn parse_quote(v: &Value) -> Result<Quote, String> {
    // отказ приходит словами: слишком мало, пара остановлена
    if let Some(e) = v["message"].as_str().or(v["error"].as_str()) {
        tracing::debug!("THORChain: {e}");
        return Err(tr!("обмен сейчас невозможен: {reason}", reason = e));
    }
    let num = |v: &Value| match v {
        Value::String(s) => s.parse::<u64>().ok(),
        v => v.as_u64(),
    };
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    Ok(Quote {
        inbound: v["inbound_address"].as_str().ok_or_else(bad)?.to_string(),
        router: v["router"].as_str().map(str::to_string),
        expected: num(&v["expected_amount_out"])
            .filter(|x| *x > 0)
            .ok_or_else(bad)?,
        min_in: num(&v["recommended_min_amount_in"]).unwrap_or(0),
        expiry: v["expiry"].as_i64().ok_or_else(bad)?,
        seconds: num(&v["total_swap_seconds"]).unwrap_or(0),
        fee_bps: num(&v["fees"]["total_bps"]).unwrap_or(0),
    })
}

/// Спросить оценку: сколько `to` выйдет за `amount` отдаваемого `from` (имя в THORChain)
/// с доставкой на `dest`.
pub fn quote(
    net: &dyn Net,
    from: &str,
    to: Coin,
    amount: u64,
    dest: &str,
) -> Result<Quote, String> {
    let url = format!(
        "{NODE}/thorchain/quote/swap?from_asset={from}&to_asset={}&amount={amount}&destination={dest}",
        asset(to)
    );
    // свой адрес в запросе есть, но цепочка Tor своя: с другими запросами он не связан
    parse_quote(&chains::get_json_any(net, "swap", &url)?)
}

/// Пометка для перевода: что получить, куда и не меньше скольки.
/// `bps`: на сколько ниже оценки может оказаться итог, в сотых долях процента. Курс
/// меняется, пока перевод идёт до хранилища.
pub fn memo(to: Coin, dest: &str, q: &Quote, bps: u32) -> Memo {
    Memo {
        coin: to,
        dest: dest.to_string(),
        limit: (u128::from(q.expected) * u128::from(10_000 - bps.min(5_000)) / 10_000) as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quote_is_read_and_refusals_come_as_words() {
        let v = json!({"inbound_address": "bc1qvault", "expected_amount_out": "35734608",
            "recommended_min_amount_in": "6246", "expiry": 1796072239i64,
            "total_swap_seconds": 606, "fees": {"total_bps": 24}});
        let q = parse_quote(&v).unwrap();
        assert_eq!(
            (q.expected, q.min_in, q.seconds, q.fee_bps),
            (35734608, 6246, 606, 24)
        );
        // нижняя граница на три процента ниже оценки
        let m = memo(
            Coin::Eth,
            "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
            &q,
            300,
        );
        assert_eq!(m.limit, 34662569);
        assert!(Memo::parse(&m.text()).is_ok());
        assert!(parse_quote(&json!({"code": 3, "message": "amount less than min"})).is_err());
        assert!(
            parse_quote(&json!({"inbound_address": "x", "expected_amount_out": "0", "expiry": 1}))
                .is_err()
        );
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

    /// Живой шлюз: `cargo test -p keywarden-wallet swap::live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn every_pair_from_bitcoin_gets_a_quote() {
        for (to, dest) in [
            (Coin::Eth, "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045"),
            (Coin::Bnb, "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045"),
            (Coin::Sol, "HAgk14JpMQLgt6rVgv7cBQFJWFto5Dqxi472uT3DKpqk"),
            (Coin::Tron, "TNPdqto8HiuMzoG7Vv9wyyYhWzCojLeHAF"),
        ] {
            let q = quote(&Direct, asset(Coin::Btc), to, 1_000_000, dest).unwrap();
            println!(
                "{} expected {} min_in {} fee_bps {} secs {}",
                to.id(),
                q.expected,
                q.min_in,
                q.fee_bps,
                q.seconds
            );
            assert!(crate::send::recipient(&q.inbound, Coin::Btc, false).is_ok());
            assert!(memo(to, dest, &q, 300).text().len() <= keywarden_core::swap::MAX_MEMO);
        }
    }

    /// Живой шлюз: TRX и USDT из TRON меняются, а хранилище это адрес TRON.
    #[test]
    #[ignore]
    fn tron_coin_and_usdt_get_a_quote() {
        use keywarden_core::swap::source;
        let dest = "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu";
        for token in [false, true] {
            let from = source(Coin::Tron, token);
            let q = quote(&Direct, &from, Coin::Btc, 100_000_000_000, dest).unwrap();
            println!("{from}: expected {} min_in {}", q.expected, q.min_in);
            assert!(q.router.is_none());
            assert!(keywarden_core::tron::parse_address(&q.inbound).is_ok());
        }
    }

    /// Живая сеть: перевод, собранный узлом TRON, с вписанной пометкой остаётся тем, что
    /// Keywarden разберёт как обмен. Отправитель чужой: узел подпись не спрашивает.
    #[test]
    #[ignore]
    fn tron_node_transfers_take_the_memo() {
        use crate::acctui::{tron_raw, tron_token_raw, with_memo};
        use keywarden_core::swap::TRON_USDT;
        use keywarden_core::tron::Action;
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

    /// Живая сеть: оценка обмена из Ethereum и BNB называет тот же роутер, что вшит в
    /// Keywarden, а сама сеть соглашается выполнить собранный вызов.
    #[test]
    #[ignore]
    fn evm_swaps_go_through_the_pinned_router() {
        use keywarden_core::evm;
        use keywarden_core::swap::{Deposit, evm_router};
        // чужой адрес с монетами: сеть при оценке газа подпись не сверяет
        let from = "0xF977814e90dA44bFA03b6295A0616a897441aceC";
        let dest = "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu";
        for (coin, chain) in [(Coin::Eth, 1), (Coin::Bnb, 56)] {
            let amount = 100_000_000;
            let q = quote(&Direct, asset(coin), Coin::Btc, amount, dest).unwrap();
            let router = evm_router(chain).unwrap();
            assert_eq!(
                q.router.as_deref().and_then(|r| evm::parse_address(r).ok()),
                Some(router)
            );
            let value = u128::from(amount) * 10u128.pow(10);
            let deposit = Deposit {
                vault: evm::parse_address(&q.inbound).unwrap(),
                amount: value,
                memo: memo(Coin::Btc, dest, &q, 300),
                expiry: chrono::Utc::now().timestamp() as u64 + 900,
            };
            let tx = evm::Tx {
                nonce: 0,
                gas_price: 0,
                gas: 0,
                to: router,
                value,
                data: deposit.data(),
                chain_id: chain,
            };
            let server = chains::default_server(coin, false);
            let tx = crate::dex::finish(&Direct, server, from, tx).unwrap();
            println!("{coin:?}: gas {} expected {}", tx.gas, q.expected);
            assert!(tx.gas > 21_000);
        }
    }
}
