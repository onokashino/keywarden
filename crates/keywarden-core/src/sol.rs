//! Переводы Solana: сообщение транзакции, его разбор и подпись.
//!
//! Понимаются две операции: перевод монеты сети (системная программа, Transfer) и перевод
//! токена SPL на счёт токена получателя (TransferChecked, перед ним создание этого счёта,
//! если его ещё нет). К обеим можно добавить плату за приоритет. Всё остальное не
//! подписывается: показать человеку, что делает произвольная программа Solana, здесь нельзя.

/// Что переводится: с какого адреса, на какой, сколько лампортов (1 SOL = 10^9).
#[derive(Debug, Clone, PartialEq)]
pub struct Transfer {
    pub from: [u8; 32],
    pub to: [u8; 32],
    pub lamports: u64,
    /// недавний блок: с ним транзакция действительна около минуты
    pub blockhash: [u8; 32],
    pub priority: Option<Priority>,
}

/// Плата за приоритет: сеть берёт её сверх обычной комиссии и раньше включает транзакцию.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Priority {
    /// потолок вычислений транзакции, в единицах
    pub units: u32,
    /// цена единицы в миллионных долях лампорта
    pub price: u64,
}

impl Priority {
    /// Сколько лампортов это стоит. Сеть больше 1.4 млн единиц на транзакцию не даёт.
    pub fn fee(&self) -> Result<u64, String> {
        if self.units > 1_400_000 {
            return Err(crate::tr!("плата за приоритет больше, чем бывает").into());
        }
        u64::from(self.units)
            .checked_mul(self.price)
            .map(|micro| micro.div_ceil(1_000_000))
            .ok_or_else(|| crate::tr!("плата за приоритет больше, чем бывает").to_string())
    }
}

/// Перевод токена SPL. Счета токена отправителя и получателя здесь не хранятся: они
/// вычисляются из адресов и токена, поэтому подменить их в сообщении нельзя.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenTransfer {
    pub from: [u8; 32],
    /// адрес получателя (владелец), не его счёт токена
    pub to: [u8; 32],
    pub mint: [u8; 32],
    /// количество в минимальных единицах токена
    pub amount: u64,
    /// число знаков токена: сеть сверяет его с настоящим и иначе перевод не выполнит
    pub decimals: u8,
    pub blockhash: [u8; 32],
    pub priority: Option<Priority>,
}

/// Что просят подписать.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Sol(Transfer),
    Token(TokenTransfer),
}

/// Сколько сеть берёт за создание счёта токена получателю, лампортов. Списывается с
/// отправителя, только если такого счёта у получателя ещё нет.
pub const TOKEN_ACCOUNT_RENT: u64 = 2_039_280;

fn id(text: &str) -> [u8; 32] {
    parse_address(text).expect("вшитый адрес программы")
}

fn token_program() -> [u8; 32] {
    id("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA")
}

fn ata_program() -> [u8; 32] {
    id("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL")
}

fn budget_program() -> [u8; 32] {
    id("ComputeBudget111111111111111111111111111111")
}

/// Счёт токена, принадлежащий адресу: его адрес выводится из владельца и токена и ключа
/// не имеет (первая точка вне кривой).
pub fn token_account(owner: &[u8; 32], mint: &[u8; 32]) -> Result<[u8; 32], String> {
    use sha2::Digest as _;
    let (token, ata) = (token_program(), ata_program());
    (0..=255u8)
        .rev()
        .find_map(|bump| {
            let mut h = sha2::Sha256::new();
            for part in [&owner[..], &token[..], &mint[..], &[bump][..], &ata[..]] {
                h.update(part);
            }
            h.update(b"ProgramDerivedAddress");
            let hash: [u8; 32] = h.finalize().into();
            // годится только адрес, который не является открытым ключом
            ed25519_dalek::VerifyingKey::from_bytes(&hash)
                .is_err()
                .then_some(hash)
        })
        .ok_or_else(|| crate::tr!("транзакция не разобрана").to_string())
}

/// Одна инструкция: программа, её счета (и можно ли в них писать) и данные.
struct Ix {
    program: [u8; 32],
    accounts: Vec<([u8; 32], bool)>,
    data: Vec<u8>,
}

fn budget(priority: Option<Priority>) -> Vec<Ix> {
    let Some(p) = priority else { return vec![] };
    let ix = |tag: u8, value: &[u8]| Ix {
        program: budget_program(),
        accounts: vec![],
        data: [&[tag], value].concat(),
    };
    vec![ix(2, &p.units.to_le_bytes()), ix(3, &p.price.to_le_bytes())]
}

/// Собрать сообщение: плательщик подписывает один, остальные счета идут в порядке первого
/// упоминания, сначала изменяемые, потом только для чтения (программы среди них).
fn compile(payer: &[u8; 32], ixs: &[Ix], blockhash: &[u8; 32]) -> Vec<u8> {
    let mut writable: Vec<[u8; 32]> = vec![];
    let mut readonly: Vec<[u8; 32]> = vec![];
    for ix in ixs {
        for (key, w) in &ix.accounts {
            if *w && key != payer && !writable.contains(key) {
                writable.push(*key);
            }
        }
    }
    for ix in ixs {
        let keys = ix.accounts.iter().map(|(k, _)| k).chain([&ix.program]);
        for key in keys {
            if key != payer && !writable.contains(key) && !readonly.contains(key) {
                readonly.push(*key);
            }
        }
    }
    let keys: Vec<[u8; 32]> = [vec![*payer], writable, readonly.clone()].concat();
    let at = |key: &[u8; 32]| keys.iter().position(|k| k == key).expect("счёт в списке") as u8;
    let mut m = vec![1, 0, readonly.len() as u8, keys.len() as u8];
    for key in &keys {
        m.extend_from_slice(key);
    }
    m.extend_from_slice(blockhash);
    m.push(ixs.len() as u8);
    for ix in ixs {
        m.push(at(&ix.program));
        m.push(ix.accounts.len() as u8);
        m.extend(ix.accounts.iter().map(|(k, _)| at(k)));
        m.push(ix.data.len() as u8);
        m.extend_from_slice(&ix.data);
    }
    m
}

/// Разобранное сообщение: счета, блок и инструкции (программа, счета, данные).
struct Raw {
    keys: Vec<[u8; 32]>,
    blockhash: [u8; 32],
    ixs: Vec<RawIx>,
}

/// Инструкция как она записана в сообщении: программа, её счета, данные.
type RawIx = ([u8; 32], Vec<[u8; 32]>, Vec<u8>);

/// Прочитать сообщение как есть. Длины здесь всегда меньше 128 и занимают один байт; что
/// не так, то отказ. Смысл проверяется потом: сообщение собирается заново и сравнивается.
fn decode(message: &[u8]) -> Option<Raw> {
    let mut rest = message;
    let mut take = |n: usize| -> Option<&[u8]> {
        let (head, tail) = rest.split_at_checked(n)?;
        rest = tail;
        Some(head)
    };
    let short = |b: u8| (b < 128).then_some(usize::from(b));
    let header = take(4)?.to_vec();
    let count = short(header[3])?;
    let mut keys = vec![];
    for _ in 0..count {
        keys.push(<[u8; 32]>::try_from(take(32)?).ok()?);
    }
    let blockhash = <[u8; 32]>::try_from(take(32)?).ok()?;
    let mut ixs = vec![];
    for _ in 0..short(take(1)?[0])? {
        let program = *keys.get(usize::from(take(1)?[0]))?;
        let n = short(take(1)?[0])?;
        let accounts = take(n)?
            .iter()
            .map(|i| keys.get(usize::from(*i)).copied())
            .collect::<Option<Vec<_>>>()?;
        let n = short(take(1)?[0])?;
        ixs.push((program, accounts, take(n)?.to_vec()));
    }
    rest.is_empty().then_some(Raw {
        keys,
        blockhash,
        ixs,
    })
}

/// Разобрать сообщение, присланное кошельком. Принимается только то, что собрал бы сам
/// этот модуль: любое отличие (другая программа, лишний счёт или инструкция, чужой счёт
/// токена) это отказ.
pub fn parse(message: &[u8]) -> Result<Action, String> {
    let bad = || crate::tr!("транзакция не разобрана").to_string();
    let refused = || {
        crate::tr!("это не простой перевод Solana: такие транзакции не подписываются").to_string()
    };
    let raw = decode(message).ok_or_else(bad)?;
    let from = *raw.keys.first().ok_or_else(bad)?;
    let mut ixs = raw.ixs.as_slice();
    let le = |data: &[u8]| -> Option<u64> {
        let mut wide = [0u8; 8];
        wide.get_mut(..data.len())?.copy_from_slice(data);
        Some(u64::from_le_bytes(wide))
    };
    // плата за приоритет: две инструкции впереди, потолок и цена
    let mut priority = None;
    if let [(p1, _, d1), (p2, _, d2), rest @ ..] = ixs
        && *p1 == budget_program()
        && *p2 == budget_program()
        && d1.len() == 5
        && d2.len() == 9
    {
        priority = Some(Priority {
            units: le(&d1[1..]).ok_or_else(bad)? as u32,
            price: le(&d2[1..]).ok_or_else(bad)?,
        });
        ixs = rest;
    }
    let action = match ixs {
        [(_, accounts, data)] if accounts.len() == 2 && data.len() == 12 => Action::Sol(Transfer {
            from,
            to: accounts[1],
            lamports: le(&data[4..]).ok_or_else(bad)?,
            blockhash: raw.blockhash,
            priority,
        }),
        [(_, create, _), (_, _, data)] if create.len() == 6 && data.len() == 10 => {
            Action::Token(TokenTransfer {
                from,
                to: create[2],
                mint: create[3],
                amount: le(&data[1..9]).ok_or_else(bad)?,
                decimals: data[9],
                blockhash: raw.blockhash,
                priority,
            })
        }
        _ => return Err(refused()),
    };
    let rebuilt = match &action {
        Action::Sol(t) => t.message(),
        Action::Token(t) => t.message()?,
    };
    if rebuilt != message {
        return Err(refused());
    }
    Ok(action)
}

fn sign_message(from: &[u8; 32], message: &[u8], secret: &[u8; 32]) -> Result<Vec<u8>, String> {
    use ed25519_dalek::Signer as _;
    let key = ed25519_dalek::SigningKey::from_bytes(secret);
    if key.verifying_key().as_bytes() != from {
        return Err(crate::tr!("перевод с адреса, которого нет в этом кошельке").into());
    }
    let mut tx = vec![1];
    tx.extend_from_slice(&key.sign(message).to_bytes());
    tx.extend_from_slice(message);
    Ok(tx)
}

impl TokenTransfer {
    /// Сообщение, которое подписывается и уходит в сеть. Сначала получателю создаётся счёт
    /// токена, если его нет (если есть, сеть это пропускает), потом идёт сам перевод.
    pub fn message(&self) -> Result<Vec<u8>, String> {
        if self.from == self.to {
            return Err(crate::tr!("получатель совпадает с отправителем").into());
        }
        let source = token_account(&self.from, &self.mint)?;
        let dest = token_account(&self.to, &self.mint)?;
        let mut ixs = budget(self.priority);
        ixs.push(Ix {
            program: ata_program(),
            accounts: vec![
                (self.from, true),
                (dest, true),
                (self.to, false),
                (self.mint, false),
                (SYSTEM, false),
                (token_program(), false),
            ],
            // создать, если нет
            data: vec![1],
        });
        let mut data = vec![12];
        data.extend_from_slice(&self.amount.to_le_bytes());
        data.push(self.decimals);
        ixs.push(Ix {
            program: token_program(),
            accounts: vec![
                (source, true),
                (self.mint, false),
                (dest, true),
                (self.from, false),
            ],
            data,
        });
        Ok(compile(&self.from, &ixs, &self.blockhash))
    }

    pub fn sign(&self, secret: &[u8; 32]) -> Result<Vec<u8>, String> {
        sign_message(&self.from, &self.message()?, secret)
    }
}

/// Комиссия сети за одну подпись, лампортов. Задана сетью и от суммы не зависит.
pub const FEE: u64 = 5_000;

/// Системная программа: её адрес это 32 нулевых байта.
const SYSTEM: [u8; 32] = [0; 32];

impl Transfer {
    /// Сообщение, которое подписывается и уходит в сеть.
    pub fn message(&self) -> Vec<u8> {
        let mut ixs = budget(self.priority);
        let mut data = vec![2, 0, 0, 0]; // системная инструкция №2: Transfer
        data.extend_from_slice(&self.lamports.to_le_bytes());
        ixs.push(Ix {
            program: SYSTEM,
            accounts: vec![(self.from, true), (self.to, true)],
            data,
        });
        compile(&self.from, &ixs, &self.blockhash)
    }

    /// Разобрать сообщение как перевод монеты сети.
    pub fn parse(message: &[u8]) -> Result<Self, String> {
        match parse(message)? {
            Action::Sol(t) => Ok(t),
            Action::Token(_) => Err(crate::tr!(
                "это не простой перевод Solana: такие транзакции не подписываются"
            )
            .into()),
        }
    }

    /// Подписать и собрать готовую транзакцию: одна подпись и сообщение.
    pub fn sign(&self, secret: &[u8; 32]) -> Result<Vec<u8>, String> {
        sign_message(&self.from, &self.message(), secret)
    }
}

/// Токены основной сети, которые Keywarden называет по имени; остальные показываются
/// адресом токена.
pub fn token_name(mint: &[u8; 32], test: bool) -> Option<&'static str> {
    const KNOWN: &[(&str, &str)] = &[
        ("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", "USDC"),
        ("Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB", "USDT"),
    ];
    let text = address_text(mint);
    KNOWN
        .iter()
        .find(|(m, _)| !test && *m == text)
        .map(|(_, name)| *name)
}

/// Адрес (открытый ключ), которому принадлежит приватный ключ.
pub fn address_of(secret: &[u8; 32]) -> [u8; 32] {
    *ed25519_dalek::SigningKey::from_bytes(secret)
        .verifying_key()
        .as_bytes()
}

/// Адрес Solana: 32 байта в base58.
pub fn address_text(a: &[u8; 32]) -> String {
    bs58::encode(a).into_string()
}

pub fn parse_address(text: &str) -> Result<[u8; 32], String> {
    bs58::decode(text.trim())
        .into_vec()
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| crate::tr!("адрес получателя не распознан").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transfer(key: &ed25519_dalek::SigningKey) -> Transfer {
        Transfer {
            from: *key.verifying_key().as_bytes(),
            to: [7; 32],
            lamports: 1_500_000_000,
            blockhash: [9; 32],
            priority: None,
        }
    }

    #[test]
    fn plain_transfer_keeps_its_exact_bytes() {
        // тот же вид сообщения, что и до появления токенов и приоритета
        let key = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let m = transfer(&key).message();
        assert_eq!(&m[..4], &[1, 0, 1, 3]);
        assert_eq!(&m[4 + 64..4 + 96], &[0; 32]);
        assert_eq!(&m[132..142], &[1, 2, 2, 0, 1, 12, 2, 0, 0, 0]);
    }

    #[test]
    fn token_account_matches_the_real_network() {
        // настоящий счёт USDC этого адреса в основной сети
        let owner = parse_address("GbLFK6xMfCRdJEWwGkK86KFZ92PeVDHNoy2xXhZKqk1w").unwrap();
        let mint = parse_address("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v").unwrap();
        assert_eq!(
            address_text(&token_account(&owner, &mint).unwrap()),
            "JSxzvc4ZTCzXBiPbCfgmdqiTFqmSYRKhoM4383T1Dqp"
        );
    }

    fn token(key: &ed25519_dalek::SigningKey) -> TokenTransfer {
        TokenTransfer {
            from: *key.verifying_key().as_bytes(),
            to: [7; 32],
            mint: [8; 32],
            amount: 12_500_000,
            decimals: 6,
            blockhash: [9; 32],
            priority: Some(Priority {
                units: 80_000,
                price: 10_000,
            }),
        }
    }

    #[test]
    fn token_transfer_and_priority_roundtrip() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let t = token(&key);
        let m = t.message().unwrap();
        assert_eq!(parse(&m).unwrap(), Action::Token(t.clone()));
        assert_eq!(t.priority.unwrap().fee().unwrap(), 800);
        assert_eq!(t.sign(&[3; 32]).unwrap().len(), 1 + 64 + m.len());
        assert!(t.sign(&[4; 32]).is_err());
        // без приоритета и перевод монеты с приоритетом
        let plain = TokenTransfer {
            priority: None,
            ..t.clone()
        };
        assert_eq!(
            parse(&plain.message().unwrap()).unwrap(),
            Action::Token(plain)
        );
        let sol = Transfer {
            priority: t.priority,
            ..transfer(&key)
        };
        assert_eq!(parse(&sol.message()).unwrap(), Action::Sol(sol));
        // самому себе токен не переводится: счёт один и тот же
        let own = TokenTransfer { to: t.from, ..t };
        assert!(own.message().is_err());
    }

    #[test]
    fn swapped_token_account_is_refused() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let t = token(&key);
        let good = t.message().unwrap();
        // счёт токена получателя подменён чужим: адрес получателя в окне был бы неправдой
        let dest = token_account(&t.to, &t.mint).unwrap();
        let at = good.windows(32).position(|w| w == dest).unwrap();
        let mut swapped = good.clone();
        swapped[at..at + 32].copy_from_slice(&[5; 32]);
        assert!(parse(&swapped).is_err());
        // другая программа вместо программы токенов
        let program = token_program();
        let at = good.windows(32).position(|w| w == program).unwrap();
        let mut other = good.clone();
        other[at] ^= 1;
        assert!(parse(&other).is_err());
        // лишняя инструкция в конце
        let mut more = good.clone();
        let count = 4 + 32 * usize::from(good[3]) + 32;
        more[count] += 1;
        more.extend_from_slice(&[0, 0, 0]);
        assert!(parse(&more).is_err());
        // слишком большая плата за приоритет
        let greedy = Priority {
            units: 2_000_000,
            price: 1,
        };
        assert!(greedy.fee().is_err());
    }

    #[test]
    fn message_roundtrips_and_is_signed_by_the_sender() {
        use ed25519_dalek::Verifier as _;
        let key = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let t = transfer(&key);
        let message = t.message();
        assert_eq!(message.len(), 150);
        assert_eq!(Transfer::parse(&message).unwrap(), t);
        let tx = t.sign(&[3; 32]).unwrap();
        assert_eq!((tx[0], tx.len()), (1, 1 + 64 + 150));
        let sig = ed25519_dalek::Signature::from_slice(&tx[1..65]).unwrap();
        key.verifying_key().verify(&message, &sig).unwrap();
        // чужой ключ такой перевод не подпишет
        assert!(t.sign(&[4; 32]).is_err());
    }

    #[test]
    fn anything_but_a_plain_transfer_is_refused() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let good = transfer(&key).message();
        // другая программа вместо системной
        let mut other = good.clone();
        other[4 + 64] = 1;
        assert!(Transfer::parse(&other).is_err());
        // другая инструкция системной программы (например, Assign)
        let mut assign = good.clone();
        assign[good.len() - 12] = 1;
        assert!(Transfer::parse(&assign).is_err());
        // вторая подпись, лишний байт, обрезанное сообщение
        let mut two = good.clone();
        two[0] = 2;
        assert!(Transfer::parse(&two).is_err());
        assert!(Transfer::parse(&[good.as_slice(), &[0]].concat()).is_err());
        assert!(Transfer::parse(&good[..100]).is_err());
    }

    #[test]
    fn addresses() {
        let system = parse_address("11111111111111111111111111111111").unwrap();
        assert_eq!(system, [0; 32]);
        assert_eq!(address_text(&system), "11111111111111111111111111111111");
        assert!(parse_address("0x1234").is_err());
        assert!(parse_address("1111").is_err());
    }
}
