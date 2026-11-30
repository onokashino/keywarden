//! Обмен между сетями через THORChain: с точки зрения сети-отправителя это обычный перевод
//! на адрес хранилища с пометкой, что и куда вернуть.
//!
//! Пометка это текст вида `=:ETH.ETH:0xадрес:нижняя_граница`. Keywarden разбирает её сам и
//! показывает человеку, что он получит и куда: без этого перевод с непонятными данными он
//! не подпишет. Пометка без нижней границы не принимается: по ней обмен прошёл бы по
//! любому курсу.

use crate::wallet_derive::Coin;

/// Что написано в пометке обмена.
#[derive(Debug, Clone, PartialEq)]
pub struct Memo {
    /// что получить
    pub coin: Coin,
    /// на какой адрес
    pub dest: String,
    /// не меньше скольки, в единицах 10^-8 монеты (так считает THORChain во всех сетях)
    pub limit: u64,
}

/// Имя монеты сети в THORChain.
pub fn asset(coin: Coin) -> &'static str {
    match coin {
        Coin::Btc => "BTC.BTC",
        Coin::Ltc => "LTC.LTC",
        Coin::Doge => "DOGE.DOGE",
        Coin::Eth => "ETH.ETH",
        Coin::Bnb => "BSC.BNB",
        Coin::Sol => "SOL.SOL",
        Coin::Tron => "TRON.TRX",
    }
}

impl Memo {
    /// Текст пометки. Имя монеты пишется полностью: сокращения THORChain здесь не нужны.
    pub fn text(&self) -> String {
        format!("=:{}:{}:{}", asset(self.coin), self.dest, self.limit)
    }

    /// Разобрать пометку. Принимается только то, что написал бы `text`: монета сети из
    /// семи известных, адрес, который годится этой сети, и нижняя граница больше нуля.
    pub fn parse(text: &str) -> Result<Self, String> {
        let bad = || crate::tr!("пометка обмена не разобрана").to_string();
        let mut parts = text.split(':');
        if parts.next() != Some("=") {
            return Err(bad());
        }
        let name = parts.next().ok_or_else(bad)?;
        let coin = Coin::ALL
            .into_iter()
            .find(|c| asset(*c) == name)
            .ok_or_else(bad)?;
        let dest = parts.next().ok_or_else(bad)?.to_string();
        let limit: u64 = parts.next().ok_or_else(bad)?.parse().map_err(|_| bad())?;
        let memo = Self { coin, dest, limit };
        // адрес должен быть адресом той сети, монету которой просят
        let fits = crate::wallet::address_networks(&memo.dest).contains(&coin.id());
        if parts.next().is_some() || !fits || limit == 0 || memo.text() != text {
            return Err(bad());
        }
        Ok(memo)
    }
}

/// Самая длинная пометка, которая помещается в данные перевода Bitcoin.
pub const MAX_MEMO: usize = 80;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memo_roundtrips_and_refuses_what_it_would_not_write() {
        let memo = Memo {
            coin: Coin::Eth,
            dest: "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045".into(),
            limit: 35_000_000,
        };
        let text = memo.text();
        assert_eq!(
            text,
            "=:ETH.ETH:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045:35000000"
        );
        assert!(text.len() <= MAX_MEMO);
        assert_eq!(Memo::parse(&text).unwrap(), memo);
        for wrong in [
            // без нижней границы, с нулевой, с лишним полем (партнёрская комиссия)
            "=:ETH.ETH:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045",
            "=:ETH.ETH:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045:0",
            "=:ETH.ETH:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045:35000000:t:50",
            // сокращение, чужой токен, адрес другой сети, не обмен
            "=:e:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045:35000000",
            "=:ETH.USDT-0xdac17f958d2ee523a2206206994597c13d831ec7:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045:1",
            "=:ETH.ETH:bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu:35000000",
            "+:ETH.ETH:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045:35000000",
            "",
        ] {
            assert!(Memo::parse(wrong).is_err(), "{wrong}");
        }
        // самый длинный случай: адрес Solana
        let sol = Memo {
            coin: Coin::Sol,
            dest: "HAgk14JpMQLgt6rVgv7cBQFJWFto5Dqxi472uT3DKpqk".into(),
            limit: u64::MAX,
        };
        assert!(sol.text().len() <= MAX_MEMO);
        assert_eq!(Memo::parse(&sol.text()).unwrap(), sol);
    }
}
