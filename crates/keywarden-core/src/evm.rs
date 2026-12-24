//! Транзакции Ethereum и BNB Smart Chain: кодирование (RLP), разбор того, что прислал
//! кошелёк, подпись и вид для человека.
//!
//! Формат один, старый с защитой от повтора в другой сети (EIP-155): его принимают обе сети.
//! Из вызовов контрактов понимается только перевод токена ERC-20: остальное не подписывается,
//! потому что показать человеку, что оно делает, здесь нельзя.

use sha3::Digest as _;

/// Неподписанная транзакция.
#[derive(Debug, Clone, PartialEq)]
pub struct Tx {
    pub nonce: u64,
    /// цена газа в wei
    pub gas_price: u128,
    pub gas: u64,
    pub to: [u8; 20],
    /// сумма в wei
    pub value: u128,
    pub data: Vec<u8>,
    pub chain_id: u64,
}

/// Перевод токена ERC-20, найденный в данных транзакции.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenTransfer {
    pub to: [u8; 20],
    /// количество в минимальных единицах токена
    pub amount: u128,
}

/// Известный токен: как его показать человеку.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Token {
    pub symbol: &'static str,
    pub decimals: u32,
    pub contract: &'static str,
}

/// Номера сетей: Ethereum, BNB Smart Chain и их тестовые сети (Sepolia, BSC Testnet).
pub fn chain_id(bnb: bool, test: bool) -> u64 {
    match (bnb, test) {
        (false, false) => 1,
        (false, true) => 11_155_111,
        (true, false) => 56,
        (true, true) => 97,
    }
}

/// Токены, которые кошелёк и Keywarden называют по имени. У неизвестного токена человек
/// увидит адрес контракта и количество в минимальных единицах: чужому имени верить нельзя.
pub fn tokens(chain: u64) -> &'static [Token] {
    const ETH: &[Token] = &[
        Token {
            symbol: "USDT",
            decimals: 6,
            contract: "0xdac17f958d2ee523a2206206994597c13d831ec7",
        },
        Token {
            symbol: "USDC",
            decimals: 6,
            contract: "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48",
        },
        Token {
            symbol: "DAI",
            decimals: 18,
            contract: "0x6b175474e89094c44da98b954eedeac495271d0f",
        },
    ];
    const BNB: &[Token] = &[
        Token {
            symbol: "USDT",
            decimals: 18,
            contract: "0x55d398326f99059ff775485246999027b3197955",
        },
        Token {
            symbol: "USDC",
            decimals: 18,
            contract: "0x8ac76a51cc950d9822d68b83fe1ad97b32cd580d",
        },
    ];
    match chain {
        1 => ETH,
        56 => BNB,
        _ => &[],
    }
}

pub fn token_by_contract(chain: u64, contract: &[u8; 20]) -> Option<Token> {
    let hex = format!("0x{}", data_encoding::HEXLOWER.encode(contract));
    tokens(chain).iter().copied().find(|t| t.contract == hex)
}

/// Номер подписанной транзакции (0x…): keccak её байт.
pub fn signed_id(raw_hex: &str) -> Option<String> {
    let bytes = data_encoding::HEXLOWER_PERMISSIVE
        .decode(raw_hex.trim_start_matches("0x").as_bytes())
        .ok()?;
    Some(format!(
        "0x{}",
        data_encoding::HEXLOWER.encode(&keccak(&bytes))
    ))
}

fn keccak(data: &[u8]) -> [u8; 32] {
    sha3::Keccak256::digest(data).into()
}

/// Адрес с контрольной суммой регистра (EIP-55).
pub fn address_text(a: &[u8; 20]) -> String {
    let hex = data_encoding::HEXLOWER.encode(a);
    let h = keccak(hex.as_bytes());
    let mut out = String::from("0x");
    for (i, c) in hex.chars().enumerate() {
        let nib = (h[i / 2] >> (if i % 2 == 0 { 4 } else { 0 })) & 0xf;
        out.push(if c.is_ascii_alphabetic() && nib >= 8 {
            c.to_ascii_uppercase()
        } else {
            c
        });
    }
    out
}

/// Разобрать адрес. Если в нём есть и большие, и маленькие буквы, проверяется контрольная
/// сумма: опечатка в таком адресе не пройдёт.
pub fn parse_address(text: &str) -> Result<[u8; 20], String> {
    let bad = || crate::tr!("адрес получателя не распознан").to_string();
    let hex = text.trim().strip_prefix("0x").ok_or_else(bad)?;
    let bytes = data_encoding::HEXLOWER_PERMISSIVE
        .decode(hex.as_bytes())
        .map_err(|_| bad())?;
    let a: [u8; 20] = bytes.try_into().map_err(|_| bad())?;
    let mixed =
        hex.chars().any(|c| c.is_ascii_uppercase()) && hex.chars().any(|c| c.is_ascii_lowercase());
    if mixed && address_text(&a)[2..] != *hex {
        return Err(crate::tr!("в адресе опечатка: контрольная сумма не сходится").into());
    }
    Ok(a)
}

// --- RLP: только то, что нужно транзакции (список строк байт) ---

fn rlp_length(len: usize, short: u8) -> Vec<u8> {
    if len < 56 {
        return vec![short + len as u8];
    }
    let be = len.to_be_bytes();
    let be = &be[be.iter().position(|b| *b != 0).unwrap_or(be.len() - 1)..];
    let mut out = vec![short + 55 + be.len() as u8];
    out.extend_from_slice(be);
    out
}

fn rlp_bytes(b: &[u8]) -> Vec<u8> {
    if b.len() == 1 && b[0] < 0x80 {
        return b.to_vec();
    }
    let mut out = rlp_length(b.len(), 0x80);
    out.extend_from_slice(b);
    out
}

/// Число без ведущих нулей; ноль это пустая строка.
fn rlp_uint(v: u128) -> Vec<u8> {
    let be = v.to_be_bytes();
    rlp_bytes(&be[be.iter().position(|b| *b != 0).unwrap_or(be.len())..])
}

fn rlp_list(items: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = items.concat();
    let mut out = rlp_length(body.len(), 0xc0);
    out.extend_from_slice(&body);
    out
}

/// Разобрать список строк байт. Вложенные списки и лишние байты в конце это ошибка.
fn rlp_items(data: &[u8]) -> Option<Vec<&[u8]>> {
    let (&first, rest) = data.split_first()?;
    let (len, rest) = match first {
        0xc0..=0xf7 => ((first - 0xc0) as usize, rest),
        0xf8..=0xff => {
            let n = (first - 0xf7) as usize;
            let (len, rest) = (rest.get(..n)?, rest.get(n..)?);
            (len.iter().fold(0usize, |a, b| (a << 8) | *b as usize), rest)
        }
        _ => return None,
    };
    if rest.len() != len {
        return None;
    }
    let mut body = rest;
    let mut items = vec![];
    while let Some((&b, tail)) = body.split_first() {
        let (item, tail) = match b {
            0x00..=0x7f => (&body[..1], tail),
            0x80..=0xb7 => {
                let n = (b - 0x80) as usize;
                (tail.get(..n)?, tail.get(n..)?)
            }
            0xb8..=0xbf => {
                let n = (b - 0xb7) as usize;
                let len = tail
                    .get(..n)?
                    .iter()
                    .fold(0usize, |a, b| (a << 8) | *b as usize);
                let tail = tail.get(n..)?;
                (tail.get(..len)?, tail.get(len..)?)
            }
            _ => return None,
        };
        items.push(item);
        body = tail;
    }
    Some(items)
}

fn uint(item: &[u8]) -> Option<u128> {
    // каноническая запись: без ведущих нулей и не длиннее 16 байт
    if item.len() > 16 || item.first() == Some(&0) {
        return None;
    }
    Some(item.iter().fold(0u128, |a, b| (a << 8) | u128::from(*b)))
}

impl Tx {
    /// То, что подписывается: поля транзакции и номер сети (EIP-155).
    pub fn payload(&self) -> Vec<u8> {
        rlp_list(&[
            rlp_uint(u128::from(self.nonce)),
            rlp_uint(self.gas_price),
            rlp_uint(u128::from(self.gas)),
            rlp_bytes(&self.to),
            rlp_uint(self.value),
            rlp_bytes(&self.data),
            rlp_uint(u128::from(self.chain_id)),
            rlp_uint(0),
            rlp_uint(0),
        ])
    }

    /// Разобрать то, что прислал кошелёк. Создание контракта (без получателя) и всё
    /// нестандартное отвергается.
    pub fn parse(payload: &[u8]) -> Result<Self, String> {
        let bad = || crate::tr!("транзакция не разобрана").to_string();
        let items = rlp_items(payload).ok_or_else(bad)?;
        let [nonce, gas_price, gas, to, value, data, chain, r, s] = items.as_slice() else {
            return Err(bad());
        };
        if !r.is_empty() || !s.is_empty() {
            return Err(bad());
        }
        let small = |i: &[u8]| uint(i).and_then(|v| u64::try_from(v).ok()).ok_or_else(bad);
        let tx = Self {
            nonce: small(nonce)?,
            gas_price: uint(gas_price).ok_or_else(bad)?,
            gas: small(gas)?,
            to: (*to).try_into().map_err(|_| bad())?,
            value: uint(value).ok_or_else(bad)?,
            data: data.to_vec(),
            chain_id: small(chain)?,
        };
        // подписывается ровно то, что разобрано и показано
        if tx.payload() != payload {
            return Err(bad());
        }
        Ok(tx)
    }

    /// Наибольшая комиссия сети: весь газ по заявленной цене.
    pub fn max_fee(&self) -> Option<u128> {
        self.gas_price.checked_mul(u128::from(self.gas))
    }

    /// Перевод токена ERC-20, если данные транзакции это вызов `transfer(адрес, количество)`.
    pub fn token_transfer(&self) -> Option<TokenTransfer> {
        let [0xa9, 0x05, 0x9c, 0xbb, args @ ..] = self.data.as_slice() else {
            return None;
        };
        if args.len() != 64 || args[..12] != [0; 12] || args[32..48] != [0; 16] {
            return None;
        }
        Some(TokenTransfer {
            to: args[12..32].try_into().ok()?,
            amount: u128::from_be_bytes(args[48..64].try_into().ok()?),
        })
    }

    /// Данные вызова `transfer(адрес, количество)` токена ERC-20.
    pub fn token_data(to: &[u8; 20], amount: u128) -> Vec<u8> {
        let mut data = vec![0xa9, 0x05, 0x9c, 0xbb];
        data.extend_from_slice(&[0; 12]);
        data.extend_from_slice(to);
        data.extend_from_slice(&[0; 16]);
        data.extend_from_slice(&amount.to_be_bytes());
        data
    }

    /// Подписать и собрать готовую к отправке транзакцию.
    /// Хеш подписанной транзакции по её полям и подписи (как их отдаёт
    /// `eth_getTransactionByHash`): так кошелёк проверяет, что сервер вернул именно ту
    /// транзакцию, которую он отправлял, а не подменил получателя или данные.
    pub fn signed_hash(&self, v: u128, r: &[u8], s: &[u8]) -> [u8; 32] {
        let strip = |b: &[u8]| b[b.iter().position(|x| *x != 0).unwrap_or(b.len())..].to_vec();
        keccak(&rlp_list(&[
            rlp_uint(u128::from(self.nonce)),
            rlp_uint(self.gas_price),
            rlp_uint(u128::from(self.gas)),
            rlp_bytes(&self.to),
            rlp_uint(self.value),
            rlp_bytes(&self.data),
            rlp_uint(v),
            rlp_bytes(&strip(r)),
            rlp_bytes(&strip(s)),
        ]))
    }

    pub fn sign(&self, secret: &[u8; 32]) -> Result<Vec<u8>, String> {
        let key = k256::ecdsa::SigningKey::from_slice(secret)
            .map_err(|_| crate::tr!("неверный приватный ключ").to_string())?;
        let hash = keccak(&self.payload());
        let (mut sig, mut recovery) = key
            .sign_prehash_recoverable(&hash)
            .map_err(|e| e.to_string())?;
        // сеть принимает только «нижнюю» из двух равноценных подписей
        if let Some(low) = sig.normalize_s() {
            sig = low;
            recovery = k256::ecdsa::RecoveryId::from_byte(recovery.to_byte() ^ 1)
                .ok_or(crate::tr!("неверный приватный ключ"))?;
        }
        let v = u128::from(recovery.to_byte()) + 35 + 2 * u128::from(self.chain_id);
        let bytes = sig.to_bytes();
        let strip = |b: &[u8]| b[b.iter().position(|x| *x != 0).unwrap_or(b.len())..].to_vec();
        Ok(rlp_list(&[
            rlp_uint(u128::from(self.nonce)),
            rlp_uint(self.gas_price),
            rlp_uint(u128::from(self.gas)),
            rlp_bytes(&self.to),
            rlp_uint(self.value),
            rlp_bytes(&self.data),
            rlp_uint(v),
            rlp_bytes(&strip(&bytes[..32])),
            rlp_bytes(&strip(&bytes[32..])),
        ]))
    }
}

/// Адрес, которому принадлежит приватный ключ.
pub fn address_of(secret: &[u8; 32]) -> Result<[u8; 20], String> {
    use k256::elliptic_curve::sec1::ToEncodedPoint as _;
    let key = k256::SecretKey::from_slice(secret)
        .map_err(|_| crate::tr!("неверный приватный ключ").to_string())?;
    let point = key.public_key().to_encoded_point(false);
    Ok(keccak(&point.as_bytes()[1..])[12..]
        .try_into()
        .expect("20 байт"))
}

/// Количество в целых единицах: `decimals` знаков после запятой, без хвостовых нулей.
pub fn units_text(amount: u128, decimals: u32) -> String {
    let base = 10u128.pow(decimals);
    let frac = format!("{:0width$}", amount % base, width = decimals as usize);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        (amount / base).to_string()
    } else {
        format!("{}.{frac}", amount / base)
    }
}

/// «1.5» в минимальные единицы. Без чисел с плавающей точкой: в деньгах округлять нельзя.
pub fn parse_units(text: &str, decimals: u32) -> Result<u128, String> {
    let t = text.trim().replace(',', ".");
    let bad = || crate::tr!("сумма: число вроде 0.0015").to_string();
    let (whole, frac) = t.split_once('.').unwrap_or((t.as_str(), ""));
    if (whole.is_empty() && frac.is_empty())
        || frac.len() > decimals as usize
        || !whole
            .chars()
            .chain(frac.chars())
            .all(|c| c.is_ascii_digit())
    {
        return Err(bad());
    }
    let whole: u128 = if whole.is_empty() {
        0
    } else {
        whole.parse().map_err(|_| bad())?
    };
    let frac: u128 = format!("{frac:0<width$}", width = decimals as usize)
        .parse()
        .unwrap_or(0);
    whole
        .checked_mul(10u128.pow(decimals))
        .and_then(|w| w.checked_add(frac))
        .ok_or_else(bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        data_encoding::HEXLOWER.encode(b)
    }

    /// Пример из EIP-155: ключ из байтов 0x46, перевод 1 ETH в сети 1.
    fn example() -> (Tx, [u8; 32]) {
        (
            Tx {
                nonce: 9,
                gas_price: 20_000_000_000,
                gas: 21_000,
                to: [0x35; 20],
                value: 1_000_000_000_000_000_000,
                data: vec![],
                chain_id: 1,
            },
            [0x46; 32],
        )
    }

    #[test]
    fn eip155_example_is_encoded_and_signed() {
        let (tx, key) = example();
        assert_eq!(
            hex(&tx.payload()),
            "ec098504a817c800825208943535353535353535353535353535353535353535880de0b6b3a764000080018080"
        );
        assert_eq!(
            hex(&keccak(&tx.payload())),
            "daf5a779ae972f972197303d7b574746c7ef83eadac0f2791ad23db92e4c8e53"
        );
        let raw = tx.sign(&key).unwrap();
        // начало готовой транзакции из примера: те же поля и v = 37
        assert!(hex(&raw).starts_with(
            "f86c098504a817c800825208943535353535353535353535353535353535353535880de0b6b3a76400008025a0"
        ));
        // подпись принадлежит владельцу ключа: адрес восстанавливается из неё
        let items = rlp_items(&raw).unwrap();
        let v = uint(items[6]).unwrap();
        assert!(v == 37 || v == 38);
        // хеш по полям и подписи (как их отдаёт сервер) совпадает с хешем отправленных байт
        assert_eq!(tx.signed_hash(v, items[7], items[8]), keccak(&raw));
        let swapped = Tx {
            to: [0x11; 20],
            ..tx.clone()
        };
        assert_ne!(swapped.signed_hash(v, items[7], items[8]), keccak(&raw));
        let mut sig = [0u8; 64];
        sig[32 - items[7].len()..32].copy_from_slice(items[7]);
        sig[64 - items[8].len()..].copy_from_slice(items[8]);
        let recovered = k256::ecdsa::VerifyingKey::recover_from_prehash(
            &keccak(&tx.payload()),
            &k256::ecdsa::Signature::from_slice(&sig).unwrap(),
            k256::ecdsa::RecoveryId::from_byte((v - 37) as u8).unwrap(),
        )
        .unwrap();
        let who: [u8; 20] = keccak(&recovered.to_encoded_point(false).as_bytes()[1..])[12..]
            .try_into()
            .unwrap();
        assert_eq!(who, address_of(&key).unwrap());
        assert_eq!(
            address_text(&who),
            "0x9d8A62f656a8d1615C1294fd71e9CFb3E4855A4F"
        );
    }

    #[test]
    fn parse_accepts_only_what_it_can_show() {
        let (tx, _) = example();
        assert_eq!(Tx::parse(&tx.payload()).unwrap(), tx);
        // лишний байт, обрезанные данные, уже подписанная транзакция
        let mut longer = tx.payload();
        longer.push(0);
        assert!(Tx::parse(&longer).is_err());
        assert!(Tx::parse(&tx.payload()[..20]).is_err());
        assert!(Tx::parse(&tx.sign(&[0x46; 32]).unwrap()).is_err());
        // создание контракта: получателя нет
        let payload = rlp_list(&[
            rlp_uint(1),
            rlp_uint(1),
            rlp_uint(21_000),
            rlp_bytes(&[]),
            rlp_uint(0),
            rlp_bytes(&[]),
            rlp_uint(1),
            rlp_uint(0),
            rlp_uint(0),
        ]);
        assert!(Tx::parse(&payload).is_err());
        assert_eq!(tx.max_fee(), Some(420_000_000_000_000));
    }

    #[test]
    fn token_transfer_is_recognised() {
        let (mut tx, _) = example();
        tx.to = parse_address("0xdAC17F958D2ee523a2206206994597C13D831ec7").unwrap();
        tx.value = 0;
        tx.data = Tx::token_data(&[0x11; 20], 12_500_000);
        let t = Tx::parse(&tx.payload()).unwrap().token_transfer().unwrap();
        assert_eq!((t.to, t.amount), ([0x11; 20], 12_500_000));
        let token = token_by_contract(1, &tx.to).unwrap();
        assert_eq!(
            (token.symbol, units_text(t.amount, token.decimals)),
            ("USDT", "12.5".into())
        );
        // тот же контракт в другой сети не известен; другой вызов это не перевод
        assert!(token_by_contract(56, &tx.to).is_none());
        tx.data[0] = 0x09;
        assert!(tx.token_transfer().is_none());
        tx.data = vec![];
        assert!(tx.token_transfer().is_none());
    }

    #[test]
    fn addresses_check_their_checksum() {
        let a = parse_address("0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed").unwrap();
        assert_eq!(
            address_text(&a),
            "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed"
        );
        assert!(parse_address("0x5aaeb6053f3e94c9b9a09f33669435e7ef1beaed").is_ok());
        // одна буква не в том регистре: опечатка
        assert!(parse_address("0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAeD").is_err());
        assert!(parse_address("5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed").is_err());
        assert!(parse_address("0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAe").is_err());
    }

    #[test]
    fn units() {
        assert_eq!(parse_units("1.5", 18), Ok(1_500_000_000_000_000_000));
        assert_eq!(parse_units("0,000001", 6), Ok(1));
        assert_eq!(parse_units("12", 0), Ok(12));
        assert!(parse_units("0.0000001", 6).is_err());
        assert!(parse_units("", 6).is_err());
        assert!(parse_units("1e3", 6).is_err());
        assert_eq!(units_text(1_500_000_000_000_000_000, 18), "1.5");
        assert_eq!(units_text(0, 6), "0");
    }

    #[test]
    fn long_rlp_strings_and_lists() {
        // данные длиннее 55 байт и список длиннее 55 байт: длина пишется отдельно
        let (mut tx, _) = example();
        tx.data = vec![7; 200];
        assert_eq!(Tx::parse(&tx.payload()).unwrap(), tx);
    }
}
