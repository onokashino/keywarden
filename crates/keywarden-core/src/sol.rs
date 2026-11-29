//! Перевод SOL: сообщение транзакции, его разбор и подпись.
//!
//! Понимается одна операция: перевод монеты сети с одного адреса на другой (системная
//! программа, инструкция Transfer). Всё остальное не подписывается: показать человеку, что
//! делает произвольная программа Solana, здесь нельзя.

/// Что переводится: с какого адреса, на какой, сколько лампортов (1 SOL = 10^9).
#[derive(Debug, Clone, PartialEq)]
pub struct Transfer {
    pub from: [u8; 32],
    pub to: [u8; 32],
    pub lamports: u64,
    /// недавний блок: с ним транзакция действительна около минуты
    pub blockhash: [u8; 32],
}

/// Комиссия сети за одну подпись, лампортов. Задана сетью и от суммы не зависит.
pub const FEE: u64 = 5_000;

/// Системная программа: её адрес это 32 нулевых байта.
const SYSTEM: [u8; 32] = [0; 32];

impl Transfer {
    /// Сообщение, которое подписывается и уходит в сеть.
    pub fn message(&self) -> Vec<u8> {
        let mut m = vec![
            1, // подписей нужно: одна
            0, // подписывающих только для чтения: нет
            1, // прочих только для чтения: системная программа
            3, // адресов в сообщении
        ];
        m.extend_from_slice(&self.from);
        m.extend_from_slice(&self.to);
        m.extend_from_slice(&SYSTEM);
        m.extend_from_slice(&self.blockhash);
        m.extend_from_slice(&[
            1, // инструкций: одна
            2, // программа: третий адрес
            2, 0, 1,  // её счета: отправитель и получатель
            12, // длина данных
            2, 0, 0, 0, // системная инструкция №2: Transfer
        ]);
        m.extend_from_slice(&self.lamports.to_le_bytes());
        m
    }

    /// Разобрать сообщение, присланное кошельком. Принимается только то, что собрал бы
    /// `message`: любое отличие (другая программа, лишний счёт или инструкция) это отказ.
    pub fn parse(message: &[u8]) -> Result<Self, String> {
        let bad = || crate::tr!("транзакция не разобрана").to_string();
        if message.len() != 4 + 32 * 4 + 18 {
            return Err(bad());
        }
        let key = |i: usize| -> [u8; 32] {
            message[4 + 32 * i..4 + 32 * (i + 1)]
                .try_into()
                .expect("32 байта")
        };
        let t = Self {
            from: key(0),
            to: key(1),
            blockhash: key(3),
            lamports: u64::from_le_bytes(message[message.len() - 8..].try_into().expect("8")),
        };
        if t.message() != message {
            return Err(crate::tr!(
                "это не простой перевод SOL: такие транзакции не подписываются"
            )
            .into());
        }
        Ok(t)
    }

    /// Подписать и собрать готовую транзакцию: одна подпись и сообщение.
    pub fn sign(&self, secret: &[u8; 32]) -> Result<Vec<u8>, String> {
        use ed25519_dalek::Signer as _;
        let key = ed25519_dalek::SigningKey::from_bytes(secret);
        if key.verifying_key().as_bytes() != &self.from {
            return Err(crate::tr!("перевод с адреса, которого нет в этом кошельке").into());
        }
        let message = self.message();
        let mut tx = vec![1];
        tx.extend_from_slice(&key.sign(&message).to_bytes());
        tx.extend_from_slice(&message);
        Ok(tx)
    }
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
        }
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
