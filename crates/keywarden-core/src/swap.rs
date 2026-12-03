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

/// USDT в TRON: единственный токен этой сети, который принимает THORChain.
pub const TRON_USDT: &str = "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t";

/// Имя отдаваемого в THORChain: монета сети или (`token`) USDT в TRON.
pub fn source(coin: Coin, token: bool) -> String {
    if token {
        format!("TRON.USDT-{}", TRON_USDT.to_uppercase())
    } else {
        asset(coin).to_string()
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

/// Контракты-роутеры THORChain в сетях EVM (номер сети и адрес). Монета сети уходит в
/// обмен не переводом на хранилище, а вызовом роутера: он передаёт её хранилищу и
/// записывает пометку. Адреса вшиты: по устаревшему роутеру обмен бы не состоялся.
pub const EVM_ROUTERS: [(u64, [u8; 20]); 2] = [
    (
        1,
        crate::dex::hex20("0xD37BbE5744D730a1d98d8DC97c42F0Ca46aD7146"),
    ),
    (
        56,
        crate::dex::hex20("0xb30ec53f98ff5947ede720d32ac2da7e52a5f56b"),
    ),
];

pub fn evm_router(chain: u64) -> Option<[u8; 20]> {
    EVM_ROUTERS
        .into_iter()
        .find_map(|(c, a)| (c == chain).then_some(a))
}

/// Обмен монеты сети EVM: вызов роутера `depositWithExpiry(хранилище, 0, сумма, пометка,
/// срок)`. Нулевой адрес вместо токена значит монету сети; токены так не меняются.
#[derive(Debug, Clone, PartialEq)]
pub struct Deposit {
    pub vault: [u8; 20],
    /// сумма в минимальных единицах сети; она же сумма транзакции
    pub amount: u128,
    pub memo: Memo,
    /// после этого времени (секунды Unix) роутер обмен не примет
    pub expiry: u64,
}

fn word(v: u128) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[16..].copy_from_slice(&v.to_be_bytes());
    w
}

impl Deposit {
    fn selector() -> [u8; 4] {
        use sha3::Digest as _;
        let hash =
            sha3::Keccak256::digest("depositWithExpiry(address,address,uint256,string,uint256)");
        [hash[0], hash[1], hash[2], hash[3]]
    }

    /// Данные вызова роутера.
    pub fn data(&self) -> Vec<u8> {
        let memo = self.memo.text();
        let mut vault = [0u8; 32];
        vault[12..].copy_from_slice(&self.vault);
        let mut data = Self::selector().to_vec();
        for w in [
            vault,
            [0; 32],
            word(self.amount),
            // смещение текста пометки: сразу за пятью словами заголовка
            word(5 * 32),
            word(u128::from(self.expiry)),
            word(memo.len() as u128),
        ] {
            data.extend_from_slice(&w);
        }
        data.extend_from_slice(memo.as_bytes());
        data.resize(data.len().next_multiple_of(32) + 4, 0);
        data
    }

    /// Разобрать данные вызова. Принимается только то, что собрал бы `data`, и только
    /// когда сумма в вызове равна сумме транзакции.
    pub fn parse(data: &[u8], value: u128) -> Option<Self> {
        let (selector, args) = data.split_first_chunk::<4>()?;
        if *selector != Self::selector() || args.len() < 6 * 32 {
            return None;
        }
        let number = |at: usize| -> Option<u128> {
            let w = args.get(at * 32..at * 32 + 32)?;
            if w[..16] != [0; 16] {
                return None;
            }
            Some(u128::from_be_bytes(w[16..].try_into().ok()?))
        };
        let vault = args.get(..32)?;
        let len = usize::try_from(number(5)?)
            .ok()
            .filter(|l| *l <= MAX_MEMO)?;
        let text = std::str::from_utf8(args.get(6 * 32..6 * 32 + len)?).ok()?;
        let deposit = Self {
            vault: vault[12..].try_into().ok()?,
            amount: number(2)?,
            memo: Memo::parse(text).ok()?,
            expiry: u64::try_from(number(4)?).ok()?,
        };
        (deposit.amount == value && deposit.data() == data).then_some(deposit)
    }
}

/// Разобрать транзакцию EVM как обмен через THORChain. `now`: текущее время, секунды Unix.
/// `Ok(None)`: транзакция не к роутеру THORChain.
pub fn review(tx: &crate::evm::Tx, now: u64) -> Result<Option<Deposit>, String> {
    if evm_router(tx.chain_id) != Some(tx.to) {
        return Ok(None);
    }
    let refused = || {
        crate::tr!("вызов контракта обмена не разобран: такие транзакции не подписываются")
            .to_string()
    };
    let deposit = Deposit::parse(&tx.data, tx.value).ok_or_else(refused)?;
    if deposit.amount == 0 {
        return Err(refused());
    }
    if deposit.expiry <= now || deposit.expiry > now + 3600 {
        return Err(crate::tr!("срок обмена вышел или слишком далёк").into());
    }
    Ok(Some(deposit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evm_deposit_roundtrips_and_only_the_native_coin_is_accepted() {
        const NOW: u64 = 1_800_000_000;
        let deposit = Deposit {
            vault: [0x22; 20],
            amount: 10u128.pow(17),
            memo: Memo {
                coin: Coin::Btc,
                dest: "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu".into(),
                limit: 150_000,
            },
            expiry: NOW + 900,
        };
        let data = deposit.data();
        // номер функции, шесть слов и пометка, добитая до целого слова
        assert_eq!(data[..4], [0x44, 0xbc, 0x93, 0x7b]);
        assert_eq!((data.len() - 4) % 32, 0);
        assert_eq!(Deposit::parse(&data, deposit.amount), Some(deposit.clone()));
        let tx = |to, value, data| crate::evm::Tx {
            nonce: 0,
            gas_price: 1,
            gas: 100_000,
            to,
            value,
            data,
            chain_id: 1,
        };
        let router = evm_router(1).unwrap();
        assert_eq!(
            review(&tx(router, deposit.amount, data.clone()), NOW),
            Ok(Some(deposit.clone()))
        );
        // не к роутеру: это не обмен, решает остальной разбор
        assert_eq!(
            review(&tx([9; 20], deposit.amount, data.clone()), NOW),
            Ok(None)
        );
        // сумма транзакции не та, что в вызове; срок вышел или слишком далёк
        assert!(review(&tx(router, deposit.amount + 1, data.clone()), NOW).is_err());
        assert!(review(&tx(router, deposit.amount, data.clone()), NOW + 900).is_err());
        assert!(review(&tx(router, deposit.amount, data.clone()), NOW - 3600).is_err());
        // вместо монеты сети указан токен: такое не разбирается
        let mut token = data.clone();
        token[4 + 32 + 31] = 1;
        assert!(review(&tx(router, deposit.amount, token), NOW).is_err());
        // хвост за пометкой не нулевой
        let mut tail = data;
        *tail.last_mut().unwrap() = 1;
        assert!(review(&tx(router, deposit.amount, tail), NOW).is_err());
    }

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
