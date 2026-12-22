//! Обмен внутри TRON на SunSwap (sun.io): вызовы роутеров, которые Keywarden умеет прочитать
//! целиком, как и на DEX в Ethereum (`dex`).
//!
//! SunSwap V2 повторяет Uniswap V2: функции и их данные те же, разбор общий. SunSwap V3
//! повторяет Uniswap V3: понимается обмен через один пул (`exactInputSingle`). Токен на TRX
//! в V3 идёт двумя вызовами в одной транзакции: обмен на обёрнутый TRX в пользу самого
//! роутера и его разворачивание получателю.
//!
//! Адреса из документации sun.io (docs.sun.io, github.com/sun-protocol), без байта 0x41.

use crate::dex::{self, Approval, Router, Swap, hex20};

/// Номер сети TRON в счёте сетей EVM: у роутеров здесь он только для порядка.
const CHAIN: u64 = 728_126_428;

/// Обёрнутый TRX: через него роутеры меняют саму монету.
pub const WTRX: [u8; 20] = hex20("0x891cdb91d149f23b1a45d9c5ca78a88d0cb44c18");

pub const V2: Router = Router {
    name: "SunSwap V2",
    chain: CHAIN,
    address: hex20("0xe95812d8d5b5412d2b9f3a4d5a87ca15c5c51f33"),
    wrapped: WTRX,
};

pub const V3: Router = Router {
    name: "SunSwap V3",
    chain: CHAIN,
    address: hex20("0x9bc8fbecba5d240b977b6fd4e9ac25b0012ef843"),
    wrapped: WTRX,
};

/// Контракт оценки обмена V3 (Quoter): им кошелёк спрашивает курс, вызовы к нему не
/// подписываются.
pub const QUOTER: [u8; 20] = hex20("0x75b377bbee16c0866c2d6f2c3e2e649617ed14dd");

/// Комиссии пулов V3, в миллионных долях: других пулов фабрика не создаёт.
pub const FEES: [u32; 4] = [100, 500, 3000, 10_000];

/// Обмен V3 через один пул: точная сумма на «не меньше чем».
#[derive(Debug, Clone, PartialEq)]
pub struct Single {
    /// TRX здесь записан обёрнутым (`WTRX`)
    pub token_in: [u8; 20],
    pub token_out: [u8; 20],
    /// комиссия пула, по ней роутер находит сам пул
    pub fee: u32,
    pub to: [u8; 20],
    pub deadline: u64,
    pub amount_in: u128,
    pub min_out: u128,
    /// получатель получает TRX, а не обёрнутый TRX
    pub unwrap: bool,
}

fn word(v: u128) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[16..].copy_from_slice(&v.to_be_bytes());
    w
}

fn address_word(a: &[u8; 20]) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..].copy_from_slice(a);
    w
}

fn number(w: &[u8]) -> Option<u128> {
    (w.len() == 32 && w[..16] == [0; 16])
        .then(|| u128::from_be_bytes(w[16..].try_into().expect("16")))
}

fn address(w: &[u8]) -> Option<[u8; 20]> {
    (w.len() == 32 && w[..12] == [0; 12]).then(|| w[12..].try_into().expect("20"))
}

// exactInputSingle((address,address,uint24,address,uint256,uint256,uint256,uint160))
const SINGLE: [u8; 4] = [0x41, 0x4b, 0xf3, 0x89];
// multicall(bytes[])
const MULTICALL: [u8; 4] = [0xac, 0x96, 0x50, 0xd8];
// unwrapWETH9(uint256,address)
const UNWRAP: [u8; 4] = [0x49, 0x40, 0x4b, 0x7c];

/// Длина вызова `exactInputSingle`: номер функции и восемь слов.
const SINGLE_LEN: usize = 4 + 8 * 32;
const UNWRAP_LEN: usize = 4 + 2 * 32;

impl Single {
    /// Сам обмен. С разворачиванием результат получает роутер (нулевой адрес у него значит
    /// «мне самому»), а получателю его отдаёт следующий вызов.
    fn single(&self) -> Vec<u8> {
        let recipient = if self.unwrap { [0; 20] } else { self.to };
        let mut data = SINGLE.to_vec();
        for w in [
            address_word(&self.token_in),
            address_word(&self.token_out),
            word(u128::from(self.fee)),
            address_word(&recipient),
            word(u128::from(self.deadline)),
            word(self.amount_in),
            word(self.min_out),
            // без ограничения цены: его роль играет нижняя граница
            [0; 32],
        ] {
            data.extend_from_slice(&w);
        }
        data
    }

    /// Данные вызова роутера.
    pub fn data(&self) -> Vec<u8> {
        let single = self.single();
        if !self.unwrap {
            return single;
        }
        let mut unwrap = UNWRAP.to_vec();
        unwrap.extend_from_slice(&word(self.min_out));
        unwrap.extend_from_slice(&address_word(&self.to));
        // multicall(bytes[]): смещение массива, его длина, смещения двух вызовов и сами вызовы
        let padded = |len: usize| len.next_multiple_of(32);
        let mut data = MULTICALL.to_vec();
        for w in [0x20, 2, 0x40, 0x40 + 32 + padded(SINGLE_LEN)] {
            data.extend_from_slice(&word(w as u128));
        }
        for call in [single, unwrap] {
            data.extend_from_slice(&word(call.len() as u128));
            data.extend_from_slice(&call);
            data.resize(4 + padded(data.len() - 4), 0);
        }
        data
    }

    /// Разобрать данные вызова. Принимается только то, что собрал бы `data`.
    pub fn parse(data: &[u8]) -> Option<Self> {
        let (selector, args) = data.split_first_chunk::<4>()?;
        let unwrap = *selector == MULTICALL;
        // у multicall обмен лежит за четырьмя словами заголовка и словом своей длины
        let single = if unwrap {
            args.get(5 * 32..5 * 32 + SINGLE_LEN)?
        } else {
            data
        };
        let (selector, words) = single.split_first_chunk::<4>()?;
        if *selector != SINGLE || words.len() != 8 * 32 {
            return None;
        }
        let at = |i: usize| &words[i * 32..i * 32 + 32];
        let to = if unwrap {
            let start = 5 * 32 + SINGLE_LEN.next_multiple_of(32) + 32;
            let call = args.get(start..start + UNWRAP_LEN)?;
            address(&call[4 + 32..])?
        } else {
            address(at(3))?
        };
        let swap = Self {
            token_in: address(at(0))?,
            token_out: address(at(1))?,
            fee: u32::try_from(number(at(2))?).ok()?,
            to,
            deadline: u64::try_from(number(at(4))?).ok()?,
            amount_in: number(at(5))?,
            min_out: number(at(6))?,
            unwrap,
        };
        (swap.data() == data).then_some(swap)
    }
}

/// Годится ли разобранный обмен V3 для подписи: есть нижняя граница, срок близкий, пул из
/// известных, а монета сети входит суммой транзакции под видом обёрнутой (`wrapped`) и
/// выходит только развёрнутой. Правило общее для SunSwap V3 и роутеров V3 в сетях EVM.
pub(crate) fn check_single(
    s: &Single,
    value: u128,
    wrapped: &[u8; 20],
    fees: &[u32],
    now: u64,
) -> Result<(), String> {
    if s.min_out == 0 || s.amount_in == 0 {
        return Err(crate::tr!("обмен без нижней границы не подписывается").into());
    }
    if s.deadline <= now || s.deadline > now + 3600 {
        return Err(crate::tr!("срок обмена вышел или слишком далёк").into());
    }
    let coin_in = value > 0;
    let fits = fees.contains(&s.fee)
        && s.token_in != s.token_out
        && coin_in == (s.token_in == *wrapped)
        && (!coin_in || value == s.amount_in)
        && s.unwrap == (s.token_out == *wrapped);
    if fits {
        Ok(())
    } else {
        Err(
            crate::tr!("вызов контракта обмена не разобран: такие транзакции не подписываются")
                .into(),
        )
    }
}

/// Что это за вызов контракта, если Keywarden его понимает.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    /// обмен на SunSwap V2
    Swap(Swap),
    /// обмен на SunSwap V3
    Single(Single),
    /// разрешение роутеру тратить токен, которому адресован вызов
    Approve(Router, Approval),
}

/// Разобрать вызов контракта `contract` с приложенными `value` sun как обмен на SunSwap или
/// разрешение для него. `now`: текущее время, секунды Unix. Чужие вызовы это отказ: в TRON
/// Keywarden других вызовов контрактов не подписывает.
pub fn review(contract: &[u8; 20], value: u128, data: &[u8], now: u64) -> Result<Call, String> {
    let refused = || {
        crate::tr!("вызов контракта обмена не разобран: такие транзакции не подписываются")
            .to_string()
    };
    if *contract == V2.address {
        let swap = Swap::parse(data, value).ok_or_else(refused)?;
        dex::check(&swap, &WTRX, now)?;
        return Ok(Call::Swap(swap));
    }
    if *contract == V3.address {
        let s = Single::parse(data).ok_or_else(refused)?;
        check_single(&s, value, &WTRX, &FEES, now)?;
        return Ok(Call::Single(s));
    }
    let approval = Approval::parse(data)
        .filter(|_| value == 0)
        .ok_or_else(refused)?;
    // разрешать тратить токен можно только известному роутеру
    let router = [V2, V3]
        .into_iter()
        .find(|r| r.address == approval.spender)
        .ok_or_else(|| {
            crate::tr!("разрешение тратить токен просит неизвестный контракт").to_string()
        })?;
    if approval.amount == 0 {
        return Err(crate::tr!("разрешение на ноль токенов").into());
    }
    Ok(Call::Approve(router, approval))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dex::Kind;
    use crate::tron;

    const ME: [u8; 20] = [0x11; 20];
    const NOW: u64 = 1_800_000_000;

    fn usdt() -> [u8; 20] {
        tron::parse_address(crate::swap::TRON_USDT).unwrap()[1..]
            .try_into()
            .unwrap()
    }

    fn coin_for_usdt() -> Single {
        Single {
            token_in: WTRX,
            token_out: usdt(),
            fee: 500,
            to: ME,
            deadline: NOW + 1200,
            amount_in: 100_000_000,
            min_out: 28_000_000,
            unwrap: false,
        }
    }

    fn usdt_for_coin() -> Single {
        Single {
            token_in: usdt(),
            token_out: WTRX,
            unwrap: true,
            ..coin_for_usdt()
        }
    }

    #[test]
    fn addresses_are_the_published_ones() {
        // адреса вшиты байтами: сверяем с тем, как они написаны в документации sun.io
        for (bytes, text) in [
            (V2.address, "TXF1xDbVGdxFGbovmmmXvBGu8ZiE3Lq4mR"),
            (V3.address, "TQAvWQpT9H916GckwWDJNhYZvQMkuRL7PN"),
            (WTRX, "TNUC9Qb1rRpS5CbWLmNMxXBjyFoydXjWFR"),
            (QUOTER, "TLhZ48yfHygMLM2uZr87zJJusHjGen97gh"),
        ] {
            let mut full = [0x41; 21];
            full[1..].copy_from_slice(&bytes);
            assert_eq!(tron::address_text(&full), text);
        }
    }

    #[test]
    fn selectors_match_their_descriptions() {
        use sha3::Digest as _;
        let selector = |text: &str| -> [u8; 4] {
            sha3::Keccak256::digest(text.as_bytes())[..4]
                .try_into()
                .unwrap()
        };
        assert_eq!(
            SINGLE,
            selector(
                "exactInputSingle((address,address,uint24,address,uint256,uint256,uint256,uint160))"
            )
        );
        assert_eq!(MULTICALL, selector("multicall(bytes[])"));
        assert_eq!(UNWRAP, selector("unwrapWETH9(uint256,address)"));
    }

    #[test]
    fn v3_swaps_roundtrip_and_the_coin_goes_in_wrapped_and_out_unwrapped() {
        let buy = coin_for_usdt();
        assert_eq!(buy.data().len(), SINGLE_LEN);
        assert_eq!(
            review(&V3.address, 100_000_000, &buy.data(), NOW),
            Ok(Call::Single(buy.clone()))
        );
        let sell = usdt_for_coin();
        let data = sell.data();
        // заголовок multicall, обмен со своей длиной и разворачивание со своей, всё по словам
        assert_eq!(data.len(), 4 + 4 * 32 + 32 + 288 + 32 + 96);
        assert_eq!(
            review(&V3.address, 0, &data, NOW),
            Ok(Call::Single(sell.clone()))
        );
        // получатель обмена внутри multicall это сам роутер, человеку TRX отдаёт второй вызов
        assert_eq!(data[4 + 5 * 32 + 4 + 3 * 32..][..32], [0; 32]);

        // сумма транзакции не та, что в вызове, или её нет вовсе
        assert!(review(&V3.address, 1, &buy.data(), NOW).is_err());
        assert!(review(&V3.address, 0, &buy.data(), NOW).is_err());
        // TRX приложен к обмену токена
        assert!(review(&V3.address, 5, &data, NOW).is_err());
        for bad in [
            Single {
                min_out: 0,
                ..buy.clone()
            },
            Single {
                deadline: NOW + 86_400,
                ..buy.clone()
            },
            Single {
                fee: 501,
                ..buy.clone()
            },
            // результат остался бы обёрнутым TRX
            Single {
                unwrap: false,
                ..sell.clone()
            },
            // разворачивать нечего: на выходе не TRX
            Single {
                token_in: [0x22; 20],
                unwrap: true,
                ..buy.clone()
            },
        ] {
            let value = if bad.token_in == WTRX {
                bad.amount_in
            } else {
                0
            };
            assert!(
                review(&V3.address, value, &bad.data(), NOW).is_err(),
                "{bad:?}"
            );
        }
        // разворачивание в пользу другого адреса, чем показанный, или с другой границей
        let mut other = data.clone();
        let n = other.len();
        other[n - 1 - 28] ^= 1;
        assert!(Single::parse(&other).is_some_and(|s| s.to != sell.to));
        let mut floor = data.clone();
        floor[n - 1 - 28 - 32] ^= 1;
        assert!(Single::parse(&floor).is_none());
        // хвост за последним вызовом
        let mut long = data;
        long.extend_from_slice(&[0; 32]);
        assert!(review(&V3.address, 0, &long, NOW).is_err());
    }

    #[test]
    fn v2_swaps_go_through_the_shared_reader() {
        let swap = Swap {
            kind: Kind::TokensForCoin,
            amount_in: 100_000_000,
            min_out: 340_000_000,
            path: vec![usdt(), WTRX],
            to: ME,
            deadline: NOW + 1200,
        };
        assert_eq!(
            review(&V2.address, 0, &swap.data(), NOW),
            Ok(Call::Swap(swap.clone()))
        );
        let through_other = Swap {
            path: vec![usdt(), [0x22; 20]],
            ..swap.clone()
        };
        assert!(review(&V2.address, 0, &through_other.data(), NOW).is_err());
        // вызов V2 в адрес роутера V3 не разбирается
        assert!(review(&V3.address, 0, &swap.data(), NOW).is_err());
    }

    #[test]
    fn approval_only_for_the_two_routers_and_nothing_else_is_signed() {
        let a = Approval {
            spender: V3.address,
            amount: 5_000_000,
        };
        assert_eq!(
            review(&usdt(), 0, &a.data(), NOW),
            Ok(Call::Approve(V3, a.clone()))
        );
        let stranger = Approval {
            spender: [0x33; 20],
            amount: 5_000_000,
        };
        assert!(review(&usdt(), 0, &stranger.data(), NOW).is_err());
        assert!(review(&usdt(), 1, &a.data(), NOW).is_err());
        assert!(review(&usdt(), 0, &[0xde, 0xad, 0xbe, 0xef], NOW).is_err());
    }
}
