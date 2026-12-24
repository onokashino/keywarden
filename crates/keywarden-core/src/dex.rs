//! Обмен на DEX: вызовы контракта-роутера, которые Keywarden умеет прочитать целиком.
//!
//! Произвольный вызов контракта показать человеку нельзя: что сделают его данные, решает
//! код контракта. Здесь перечислены конкретные роутеры и конкретные функции, у которых всё
//! существенное записано в самих аргументах: что отдаётся, какой минимум придёт и кому.
//! Вызов разбирается, собирается заново и сравнивается байт в байт; что не совпало, то не
//! подписывается. Описания функций вшиты сюда, а не спрашиваются у сервера.
//!
//! Роутеры V2: Uniswap V2 в Ethereum и PancakeSwap V2 в BNB Smart Chain, функции у них
//! одни. Роутеры V3 (Uniswap V3, PancakeSwap V3): обмен через один пул, `exactInputSingle`,
//! разбор общий с SunSwap V3 (`sun::Single`).

use crate::evm::Tx;

/// Роутер обмена, которому Keywarden доверяет разбор.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Router {
    pub name: &'static str,
    pub chain: u64,
    pub address: [u8; 20],
    /// обёрнутая монета сети: через неё роутер меняет саму монету
    pub wrapped: [u8; 20],
}

pub(crate) const fn hex20(s: &str) -> [u8; 20] {
    let b = s.as_bytes();
    let mut out = [0u8; 20];
    let mut i = 0;
    while i < 20 {
        let hi = nibble(b[2 + i * 2]);
        let lo = nibble(b[3 + i * 2]);
        out[i] = hi << 4 | lo;
        i += 1;
    }
    out
}

const fn nibble(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => panic!("не hex"),
    }
}

/// Известные роутеры.
pub const ROUTERS: [Router; 2] = [
    Router {
        name: "Uniswap V2",
        chain: 1,
        address: hex20("0x7a250d5630B4cF539739dF2C5dAcb4c659F2488D"),
        wrapped: hex20("0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"),
    },
    Router {
        name: "PancakeSwap V2",
        chain: 56,
        address: hex20("0x10ED43C718714eb63d5aA57B78B54704E256024E"),
        wrapped: hex20("0xbb4CdB9CBd36B01bD1cBaEBF2De08d9173bc095c"),
    },
];

pub fn router(chain: u64, address: &[u8; 20]) -> Option<Router> {
    ROUTERS
        .into_iter()
        .find(|r| r.chain == chain && r.address == *address)
}

/// Роутер V3 и то, что нужно знать о его пулах.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct V3 {
    pub router: Router,
    /// контракт оценки (QuoterV2): им кошелёк спрашивает курс, вызовы к нему не подписываются
    pub quoter: [u8; 20],
    /// комиссии пулов, в миллионных долях: других пулов фабрика не создаёт
    pub fees: [u32; 4],
}

/// Известные роутеры V3. Адреса из документации (docs.uniswap.org, раздел v3 Ethereum
/// Deployments: SwapRouter и QuoterV2; developer.pancakeswap.finance, v3 Addresses:
/// SwapRouter (v3) и QuoterV2) и сверены с сетью: `factory()` роутера и прогон обмена.
pub const V3S: [V3; 2] = [
    V3 {
        router: Router {
            name: "Uniswap V3",
            chain: 1,
            address: hex20("0xE592427A0AEce92De3Edee1F18E0157C05861564"),
            wrapped: hex20("0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2"),
        },
        quoter: hex20("0x61fFE014bA17989E743c5F6cB21bF9697530B21e"),
        fees: [100, 500, 3000, 10_000],
    },
    V3 {
        router: Router {
            name: "PancakeSwap V3",
            chain: 56,
            address: hex20("0x1b81D678ffb9C0263b24A97847620C99d213eB14"),
            wrapped: hex20("0xbb4CdB9CBd36B01bD1cBaEBF2De08d9173bc095c"),
        },
        quoter: hex20("0xB048Bbc1Ee6b733FFfCFb9e9CeF7375518e25997"),
        fees: [100, 500, 2500, 10_000],
    },
];

/// Роутер V3 сети, если он есть.
pub fn v3_of(chain: u64) -> Option<V3> {
    V3S.into_iter().find(|v| v.router.chain == chain)
}

fn v3(chain: u64, address: &[u8; 20]) -> Option<V3> {
    V3S.into_iter()
        .find(|v| v.router.chain == chain && v.router.address == *address)
}

/// Роутер сети, если он есть.
pub fn router_of(chain: u64) -> Option<Router> {
    ROUTERS.into_iter().find(|r| r.chain == chain)
}

/// Что меняется на что.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// монета сети на токен: сумма идёт в самой транзакции
    CoinForTokens,
    /// токен на монету сети
    TokensForCoin,
    /// токен на токен
    TokensForTokens,
}

/// Обмен точной суммы на «не меньше чем».
#[derive(Debug, Clone, PartialEq)]
pub struct Swap {
    pub kind: Kind,
    /// сколько отдаётся; у `CoinForTokens` это сумма транзакции
    pub amount_in: u128,
    /// меньше этого получить нельзя: контракт сам отменит обмен
    pub min_out: u128,
    /// путь обмена: адреса токенов от отдаваемого к получаемому
    pub path: Vec<[u8; 20]>,
    /// кому придёт результат
    pub to: [u8; 20],
    /// после этого времени (секунды Unix) обмен не выполнится
    pub deadline: u64,
}

/// Слово ABI (32 байта) из числа. Эти четыре функции общие для dex, sun и swap.
pub(crate) fn word(v: u128) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[16..].copy_from_slice(&v.to_be_bytes());
    w
}

pub(crate) fn address_word(a: &[u8; 20]) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..].copy_from_slice(a);
    w
}

/// Число из слова; `None`, если оно не помещается в 128 бит (такими суммы не бывают).
pub(crate) fn number(w: &[u8]) -> Option<u128> {
    if w.len() != 32 || w[..16] != [0; 16] {
        return None;
    }
    Some(u128::from_be_bytes(w[16..].try_into().ok()?))
}

pub(crate) fn address(w: &[u8]) -> Option<[u8; 20]> {
    if w.len() != 32 || w[..12] != [0; 12] {
        return None;
    }
    w[12..].try_into().ok()
}

impl Swap {
    fn selector(kind: Kind) -> [u8; 4] {
        match kind {
            // swapExactETHForTokens(uint256,address[],address,uint256)
            Kind::CoinForTokens => [0x7f, 0xf3, 0x6a, 0xb5],
            // swapExactTokensForETH(uint256,uint256,address[],address,uint256)
            Kind::TokensForCoin => [0x18, 0xcb, 0xaf, 0xe5],
            // swapExactTokensForTokens(uint256,uint256,address[],address,uint256)
            Kind::TokensForTokens => [0x38, 0xed, 0x17, 0x39],
        }
    }

    /// Данные вызова роутера.
    pub fn data(&self) -> Vec<u8> {
        let mut head: Vec<[u8; 32]> = vec![];
        if self.kind != Kind::CoinForTokens {
            head.push(word(self.amount_in));
        }
        head.push(word(self.min_out));
        // смещение массива пути: сразу за пятью (или четырьмя) словами заголовка
        let slots = head.len() + 3;
        head.push(word(slots as u128 * 32));
        head.push(address_word(&self.to));
        head.push(word(u128::from(self.deadline)));
        let mut data = Self::selector(self.kind).to_vec();
        for w in head {
            data.extend_from_slice(&w);
        }
        data.extend_from_slice(&word(self.path.len() as u128));
        for token in &self.path {
            data.extend_from_slice(&address_word(token));
        }
        data
    }

    /// Разобрать данные вызова. Принимается только то, что собрал бы `data`.
    pub fn parse(data: &[u8], value: u128) -> Option<Self> {
        let (selector, args) = data.split_first_chunk::<4>()?;
        let kind = [
            Kind::CoinForTokens,
            Kind::TokensForCoin,
            Kind::TokensForTokens,
        ]
        .into_iter()
        .find(|k| Self::selector(*k) == *selector)?;
        if args.len() % 32 != 0 {
            return None;
        }
        let words: Vec<&[u8]> = args.chunks(32).collect();
        let mut at = 0;
        let mut next = || {
            at += 1;
            words.get(at - 1).copied()
        };
        let amount_in = match kind {
            Kind::CoinForTokens => value,
            _ => number(next()?)?,
        };
        let min_out = number(next()?)?;
        let _offset = next()?;
        let to = address(next()?)?;
        let deadline = u64::try_from(number(next()?)?).ok()?;
        let count = usize::try_from(number(next()?)?).ok()?;
        // путь в два или три шага: длиннее обычным обменам не нужно
        if !(2..=3).contains(&count) {
            return None;
        }
        let mut path = vec![];
        for _ in 0..count {
            path.push(address(next()?)?);
        }
        let swap = Self {
            kind,
            amount_in,
            min_out,
            path,
            to,
            deadline,
        };
        // монета сети идёт в транзакции только у обмена монеты; у остальных её быть не должно
        let value_fits = (kind == Kind::CoinForTokens) == (value > 0);
        (value_fits && swap.data() == data).then_some(swap)
    }
}

/// Разрешение контракту тратить токен: `approve(кому, сколько)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Approval {
    pub spender: [u8; 20],
    pub amount: u128,
}

impl Approval {
    pub fn data(&self) -> Vec<u8> {
        let mut data = vec![0x09, 0x5e, 0xa7, 0xb3];
        data.extend_from_slice(&address_word(&self.spender));
        data.extend_from_slice(&word(self.amount));
        data
    }

    /// Разобрать вызов. Разрешение «без ограничения» (число из одних единиц) не
    /// помещается в 128 бит и потому не разбирается: такое Keywarden не подписывает.
    pub fn parse(data: &[u8]) -> Option<Self> {
        let (selector, args) = data.split_first_chunk::<4>()?;
        if *selector != [0x09, 0x5e, 0xa7, 0xb3] || args.len() != 64 {
            return None;
        }
        let a = Self {
            spender: address(&args[..32])?,
            amount: number(&args[32..])?,
        };
        (a.data() == data).then_some(a)
    }
}

/// Что это за вызов контракта, если Keywarden его понимает.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Swap(Router, Swap),
    /// обмен через один пул V3
    Single(Router, crate::sun::Single),
    /// разрешение известному роутеру тратить токен `tx.to`
    Approve(Router, Approval),
    /// отзыв разрешения (`approve` на ноль) у любого контракта: прав это только убавляет
    Revoke(Approval),
}

/// Годится ли разобранный обмен для подписи: есть нижняя граница, срок близкий, а монета
/// сети входит и выходит только через обёрнутую монету роутера (`wrapped`).
pub(crate) fn check(swap: &Swap, wrapped: &[u8; 20], now: u64) -> Result<(), String> {
    if swap.min_out == 0 || swap.amount_in == 0 {
        return Err(crate::tr!("обмен без нижней границы не подписывается").into());
    }
    // срок: уже вышедший бесполезен, слишком далёкий даёт держать обмен в запасе
    if swap.deadline <= now || swap.deadline > now + 3600 {
        return Err(crate::tr!("срок обмена вышел или слишком далёк").into());
    }
    let (first, last) = (swap.path[0], swap.path[swap.path.len() - 1]);
    let fits = match swap.kind {
        Kind::CoinForTokens => first == *wrapped && last != *wrapped,
        Kind::TokensForCoin => last == *wrapped && first != *wrapped,
        Kind::TokensForTokens => first != last,
    };
    if !fits {
        return Err(crate::tr!(
            "вызов контракта обмена не разобран: такие транзакции не подписываются"
        )
        .into());
    }
    Ok(())
}

/// Разобрать транзакцию как обмен или разрешение для обмена. Получатель результата может быть любым: кто его получит, обязан показать вызывающий. `now`: текущее время, секунды Unix.
pub fn review(tx: &Tx, now: u64) -> Result<Option<Call>, String> {
    if let Some(r) = router(tx.chain_id, &tx.to) {
        let Some(swap) = Swap::parse(&tx.data, tx.value) else {
            return Err(crate::tr!(
                "вызов контракта обмена не разобран: такие транзакции не подписываются"
            )
            .into());
        };
        check(&swap, &r.wrapped, now)?;
        return Ok(Some(Call::Swap(r, swap)));
    }
    if let Some(v) = v3(tx.chain_id, &tx.to) {
        let Some(single) = crate::sun::Single::parse(&tx.data) else {
            return Err(crate::tr!(
                "вызов контракта обмена не разобран: такие транзакции не подписываются"
            )
            .into());
        };
        crate::sun::check_single(&single, tx.value, &v.router.wrapped, &v.fees, now)?;
        return Ok(Some(Call::Single(v.router, single)));
    }
    if tx.value == 0
        && let Some(a) = Approval::parse(&tx.data)
    {
        if a.amount == 0 {
            return Ok(Some(Call::Revoke(a)));
        }
        // разрешать тратить токен можно только известному роутеру
        let known =
            router(tx.chain_id, &a.spender).or(v3(tx.chain_id, &a.spender).map(|v| v.router));
        let Some(r) = known else {
            return Err(crate::tr!("разрешение тратить токен просит неизвестный контракт").into());
        };
        return Ok(Some(Call::Approve(r, a)));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: [u8; 20] = [0x11; 20];
    const USDT: [u8; 20] = hex20("0xdAC17F958D2ee523a2206206994597C13D831ec7");
    const NOW: u64 = 1_800_000_000;

    fn router() -> Router {
        ROUTERS[0]
    }

    fn tx(to: [u8; 20], value: u128, data: Vec<u8>) -> Tx {
        Tx {
            nonce: 1,
            gas_price: 1_000_000_000,
            gas: 200_000,
            to,
            value,
            data,
            chain_id: 1,
        }
    }

    fn single(v: &V3, fee: u32) -> crate::sun::Single {
        crate::sun::Single {
            token_in: v.router.wrapped,
            token_out: USDT,
            fee,
            to: ME,
            deadline: NOW + 1200,
            amount_in: 10u128.pow(18),
            min_out: 1_400_000_000,
            unwrap: false,
        }
    }

    #[test]
    fn v3_swap_is_read_only_on_its_own_router_and_pools() {
        let (uni, cake) = (V3S[0], V3S[1]);
        let s = single(&uni, 500);
        let reviewed = review(&tx(uni.router.address, s.amount_in, s.data()), NOW).unwrap();
        assert_eq!(reviewed, Some(Call::Single(uni.router, s.clone())));
        // пула с комиссией 0,25% у Uniswap нет: такой вызов не подписывается
        let odd = single(&uni, 2500);
        assert!(review(&tx(uni.router.address, odd.amount_in, odd.data()), NOW).is_err());
        // а у PancakeSwap в своей сети есть
        let own = single(&cake, 2500);
        let mut there = tx(cake.router.address, own.amount_in, own.data());
        there.chain_id = 56;
        assert_eq!(
            review(&there, NOW).unwrap(),
            Some(Call::Single(cake.router, own))
        );
        // монета сети входит суммой транзакции: без неё или с другой суммой это отказ
        assert!(review(&tx(uni.router.address, 0, s.data()), NOW).is_err());
        assert!(review(&tx(uni.router.address, 5, s.data()), NOW).is_err());
        // обмен без нижней границы и с вышедшим сроком не подписывается
        let mut free = s.clone();
        free.min_out = 0;
        assert!(review(&tx(uni.router.address, free.amount_in, free.data()), NOW).is_err());
        assert!(review(&tx(uni.router.address, s.amount_in, s.data()), NOW + 4000).is_err());
        // разрешение тратить токен роутеру V3 читается, чужому контракту нет
        let approve = Approval {
            spender: uni.router.address,
            amount: 7,
        };
        assert_eq!(
            review(&tx(USDT, 0, approve.data()), NOW).unwrap(),
            Some(Call::Approve(uni.router, approve))
        );
    }

    fn coin_for_usdt() -> Swap {
        Swap {
            kind: Kind::CoinForTokens,
            amount_in: 10u128.pow(18),
            min_out: 1_600_000_000,
            path: vec![router().wrapped, USDT],
            to: ME,
            deadline: NOW + 1200,
        }
    }

    #[test]
    fn router_addresses_pass_their_checksum() {
        // регистр букв в адресе это его контрольная сумма: опечатка в цифре её ломает
        let written = [
            (
                "0x7a250d5630B4cF539739dF2C5dAcb4c659F2488D",
                "0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2",
            ),
            (
                "0x10ED43C718714eb63d5aA57B78B54704E256024E",
                "0xbb4CdB9CBd36B01bD1cBaEBF2De08d9173bc095c",
            ),
        ];
        for (r, (address, wrapped)) in ROUTERS.iter().zip(written) {
            assert_eq!(
                crate::evm::parse_address(address),
                Ok(r.address),
                "{}",
                r.name
            );
            assert_eq!(
                crate::evm::parse_address(wrapped),
                Ok(r.wrapped),
                "{}",
                r.name
            );
        }
    }

    #[test]
    fn known_selectors_and_a_real_call_layout() {
        use sha3::Digest as _;
        // номер функции это начало хеша её описания: сверяем вшитые числа с описаниями
        let selector = |text: &str| -> [u8; 4] {
            sha3::Keccak256::digest(text.as_bytes())[..4]
                .try_into()
                .unwrap()
        };
        for (kind, text) in [
            (
                Kind::CoinForTokens,
                "swapExactETHForTokens(uint256,address[],address,uint256)",
            ),
            (
                Kind::TokensForCoin,
                "swapExactTokensForETH(uint256,uint256,address[],address,uint256)",
            ),
            (
                Kind::TokensForTokens,
                "swapExactTokensForTokens(uint256,uint256,address[],address,uint256)",
            ),
        ] {
            assert_eq!(Swap::selector(kind), selector(text), "{text}");
        }
        let approve = Approval {
            spender: ME,
            amount: 1,
        }
        .data();
        assert_eq!(approve[..4], selector("approve(address,uint256)"));
        let data = coin_for_usdt().data();
        // selector + 4 слова заголовка + длина + 2 адреса
        assert_eq!(data.len(), 4 + 32 * 7);
        // смещение пути: четыре слова
        assert_eq!(data[4 + 32 + 31], 0x80);
        assert_eq!(Swap::parse(&data, 10u128.pow(18)).unwrap(), coin_for_usdt());
    }

    #[test]
    fn swap_needs_a_floor_and_a_near_deadline_and_keeps_its_recipient() {
        let r = router();
        let good = coin_for_usdt();
        let ok = review(&tx(r.address, good.amount_in, good.data()), NOW).unwrap();
        assert_eq!(ok, Some(Call::Swap(r, good.clone())));
        // получатель может быть чужим: разбор его не прячет, показать его обязан демон
        let away = Swap {
            to: [0x22; 20],
            ..good.clone()
        };
        assert_eq!(
            review(&tx(r.address, away.amount_in, away.data()), NOW).unwrap(),
            Some(Call::Swap(r, away))
        );
        for bad in [
            Swap {
                min_out: 0,
                ..good.clone()
            },
            Swap {
                deadline: NOW - 1,
                ..good.clone()
            },
            Swap {
                deadline: NOW + 86_400,
                ..good.clone()
            },
            // монета сети должна входить через обёрнутую монету роутера
            Swap {
                path: vec![USDT, USDT],
                ..good.clone()
            },
        ] {
            let t = tx(r.address, bad.amount_in, bad.data());
            assert!(review(&t, NOW).is_err(), "{bad:?}");
        }
        // сумма в транзакции у обмена токена, лишние байты, другая функция роутера
        let token = Swap {
            kind: Kind::TokensForCoin,
            amount_in: 5_000_000,
            path: vec![USDT, r.wrapped],
            ..good.clone()
        };
        assert!(
            review(&tx(r.address, 0, token.data()), NOW)
                .unwrap()
                .is_some()
        );
        assert!(review(&tx(r.address, 1, token.data()), NOW).is_err());
        let mut long = good.data();
        long.extend_from_slice(&[0; 32]);
        assert!(review(&tx(r.address, good.amount_in, long), NOW).is_err());
        assert!(review(&tx(r.address, 0, vec![0xde, 0xad, 0xbe, 0xef]), NOW).is_err());
    }

    #[test]
    fn approval_only_for_a_known_router_and_never_unlimited() {
        let r = router();
        let a = Approval {
            spender: r.address,
            amount: 5_000_000,
        };
        let ok = review(&tx(USDT, 0, a.data()), NOW).unwrap();
        assert_eq!(ok, Some(Call::Approve(r, a.clone())));
        // неизвестный контракт
        let stranger = Approval {
            spender: [0x33; 20],
            amount: 5_000_000,
        };
        assert!(review(&tx(USDT, 0, stranger.data()), NOW).is_err());
        // отзыв (разрешение на ноль) годится у любого контракта: прав он только убавляет
        let revoke = Approval {
            spender: [0x33; 20],
            amount: 0,
        };
        assert_eq!(
            review(&tx(USDT, 0, revoke.data()), NOW).unwrap(),
            Some(Call::Revoke(revoke.clone()))
        );
        // с монетами в придачу это уже не отзыв
        assert!(!matches!(
            review(&tx(USDT, 1, revoke.data()), NOW),
            Ok(Some(Call::Revoke(_)))
        ));
        // «без ограничения»: все биты единицы; это не разрешение, а чужой вызов
        let mut unlimited = a.data();
        let n = unlimited.len();
        unlimited[n - 32..].copy_from_slice(&[0xff; 32]);
        assert!(Approval::parse(&unlimited).is_none());
        assert_eq!(review(&tx(USDT, 0, unlimited), NOW).unwrap(), None);
        // обычный перевод токена сюда не относится
        assert_eq!(
            review(&tx(USDT, 0, Tx::token_data(&[0x22; 20], 5)), NOW).unwrap(),
            None
        );
    }
}
