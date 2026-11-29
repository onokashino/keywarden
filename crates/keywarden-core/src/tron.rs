//! Перевод TRX: данные транзакции (protobuf), их разбор и подпись.
//!
//! Понимается одна операция: перевод монеты сети (TransferContract). Вызовы контрактов, в том
//! числе переводы токенов TRC-20, пока не подписываются: их содержание здесь не разбирается.

use sha2::Digest as _;

/// Что переводится: с какого адреса, на какой, сколько sun (1 TRX = 10^6).
#[derive(Debug, Clone, PartialEq)]
pub struct Transfer {
    /// адреса по 21 байту: 0x41 и 20 байт
    pub from: [u8; 21],
    pub to: [u8; 21],
    pub amount: u64,
    /// привязка к недавнему блоку: два байта его номера и восемь байт его хеша
    pub ref_block_bytes: [u8; 2],
    pub ref_block_hash: [u8; 8],
    /// до какого времени транзакция действительна и когда создана, миллисекунды
    pub expiration: u64,
    pub timestamp: u64,
}

const TYPE_URL: &str = "type.googleapis.com/protocol.TransferContract";

fn varint(mut v: u64, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// Поле с байтами: номер поля, длина, содержимое.
fn bytes_field(field: u8, data: &[u8], out: &mut Vec<u8>) {
    out.push((field << 3) | 2);
    varint(data.len() as u64, out);
    out.extend_from_slice(data);
}

fn int_field(field: u8, v: u64, out: &mut Vec<u8>) {
    out.push(field << 3);
    varint(v, out);
}

impl Transfer {
    /// Данные транзакции (`raw_data`): именно их хеш подписывается.
    pub fn raw(&self) -> Vec<u8> {
        let mut transfer = vec![];
        bytes_field(1, &self.from, &mut transfer);
        bytes_field(2, &self.to, &mut transfer);
        int_field(3, self.amount, &mut transfer);
        let mut any = vec![];
        bytes_field(1, TYPE_URL.as_bytes(), &mut any);
        bytes_field(2, &transfer, &mut any);
        let mut contract = vec![];
        int_field(1, 1, &mut contract); // вид операции: TransferContract
        bytes_field(2, &any, &mut contract);
        let mut raw = vec![];
        bytes_field(1, &self.ref_block_bytes, &mut raw);
        bytes_field(4, &self.ref_block_hash, &mut raw);
        int_field(8, self.expiration, &mut raw);
        bytes_field(11, &contract, &mut raw);
        int_field(14, self.timestamp, &mut raw);
        raw
    }

    /// Разобрать данные, присланные кошельком. Принимается только то, что собрал бы `raw`:
    /// любое отличие (другая операция, лишнее поле) это отказ.
    pub fn parse(raw: &[u8]) -> Result<Self, String> {
        let bad = || crate::tr!("транзакция не разобрана").to_string();
        // читаем поля подряд; после сборки заново сравниваем целиком, поэтому здесь
        // достаточно достать значения
        fn field<'a>(data: &mut &'a [u8]) -> Option<(u8, u64, &'a [u8])> {
            let (&tag, rest) = data.split_first()?;
            let mut v = 0u64;
            let mut shift = 0;
            let mut rest = rest;
            loop {
                let (&b, r) = rest.split_first()?;
                rest = r;
                v |= u64::from(b & 0x7f) << shift;
                shift += 7;
                if b & 0x80 == 0 {
                    break;
                }
                if shift > 63 {
                    return None;
                }
            }
            match tag & 7 {
                0 => {
                    *data = rest;
                    Some((tag >> 3, v, &[]))
                }
                2 => {
                    let n = usize::try_from(v).ok()?;
                    let (body, rest) = (rest.get(..n)?, rest.get(n..)?);
                    *data = rest;
                    Some((tag >> 3, 0, body))
                }
                _ => None,
            }
        }
        let mut t = Self {
            from: [0; 21],
            to: [0; 21],
            amount: 0,
            ref_block_bytes: [0; 2],
            ref_block_hash: [0; 8],
            expiration: 0,
            timestamp: 0,
        };
        let mut data = raw;
        while !data.is_empty() {
            let (n, v, body) = field(&mut data).ok_or_else(bad)?;
            match n {
                1 => t.ref_block_bytes = body.try_into().map_err(|_| bad())?,
                4 => t.ref_block_hash = body.try_into().map_err(|_| bad())?,
                8 => t.expiration = v,
                14 => t.timestamp = v,
                11 => {
                    // Contract -> Any -> TransferContract
                    let mut contract = body;
                    let mut any: &[u8] = &[];
                    while !contract.is_empty() {
                        let (n, _, body) = field(&mut contract).ok_or_else(bad)?;
                        if n == 2 {
                            any = body;
                        }
                    }
                    let mut transfer: &[u8] = &[];
                    while !any.is_empty() {
                        let (n, _, body) = field(&mut any).ok_or_else(bad)?;
                        if n == 2 {
                            transfer = body;
                        }
                    }
                    while !transfer.is_empty() {
                        let (n, v, body) = field(&mut transfer).ok_or_else(bad)?;
                        match n {
                            1 => t.from = body.try_into().map_err(|_| bad())?,
                            2 => t.to = body.try_into().map_err(|_| bad())?,
                            3 => t.amount = v,
                            _ => return Err(bad()),
                        }
                    }
                }
                _ => return Err(bad()),
            }
        }
        if t.raw() != raw {
            return Err(crate::tr!(
                "это не простой перевод TRX: такие транзакции не подписываются"
            )
            .into());
        }
        Ok(t)
    }

    /// Номер транзакции: хеш её данных.
    pub fn id(&self) -> [u8; 32] {
        sha2::Sha256::digest(self.raw()).into()
    }

    /// Подписать и собрать готовую транзакцию: данные и подпись.
    pub fn sign(&self, secret: &[u8; 32]) -> Result<Vec<u8>, String> {
        let key = k256::ecdsa::SigningKey::from_slice(secret)
            .map_err(|_| crate::tr!("неверный приватный ключ").to_string())?;
        if address_of(secret)? != self.from {
            return Err(crate::tr!("перевод с адреса, которого нет в этом кошельке").into());
        }
        let (sig, recovery) = key
            .sign_prehash_recoverable(&self.id())
            .map_err(|e| e.to_string())?;
        let mut signature = sig.to_bytes().to_vec();
        signature.push(recovery.to_byte());
        let mut tx = vec![];
        bytes_field(1, &self.raw(), &mut tx);
        bytes_field(2, &signature, &mut tx);
        Ok(tx)
    }
}

/// Адрес, которому принадлежит приватный ключ: 0x41 и 20 байт хеша открытого ключа.
pub fn address_of(secret: &[u8; 32]) -> Result<[u8; 21], String> {
    let mut a = [0x41; 21];
    a[1..].copy_from_slice(&crate::evm::address_of(secret)?);
    Ok(a)
}

/// Адрес TRON: base58 с контрольной суммой, начинается с «T».
pub fn address_text(a: &[u8; 21]) -> String {
    bs58::encode(a).with_check().into_string()
}

pub fn parse_address(text: &str) -> Result<[u8; 21], String> {
    bs58::decode(text.trim())
        .with_check(None)
        .into_vec()
        .ok()
        .and_then(|b| <[u8; 21]>::try_from(b).ok())
        .filter(|a| a[0] == 0x41)
        .ok_or_else(|| crate::tr!("адрес получателя не распознан").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transfer() -> Transfer {
        Transfer {
            from: address_of(&[3; 32]).unwrap(),
            to: parse_address("TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7").unwrap(),
            amount: 1_500_000,
            ref_block_bytes: [0x12, 0x34],
            ref_block_hash: [9; 8],
            expiration: 1_800_000_060_000,
            timestamp: 1_800_000_000_000,
        }
    }

    #[test]
    fn raw_data_roundtrips_and_is_signed_by_the_sender() {
        let t = transfer();
        let raw = t.raw();
        assert_eq!(Transfer::parse(&raw).unwrap(), t);
        let tx = t.sign(&[3; 32]).unwrap();
        // данные, затем подпись из 65 байт
        assert_eq!(tx[tx.len() - 67..tx.len() - 65], [0x12, 65]);
        let sig = &tx[tx.len() - 65..];
        let recovered = k256::ecdsa::VerifyingKey::recover_from_prehash(
            &t.id(),
            &k256::ecdsa::Signature::from_slice(&sig[..64]).unwrap(),
            k256::ecdsa::RecoveryId::from_byte(sig[64]).unwrap(),
        )
        .unwrap();
        assert_eq!(
            recovered,
            *k256::ecdsa::SigningKey::from_slice(&[3; 32])
                .unwrap()
                .verifying_key()
        );
        assert!(t.sign(&[4; 32]).is_err());
    }

    #[test]
    fn anything_but_a_plain_transfer_is_refused() {
        let raw = transfer().raw();
        // лишнее поле (например, fee_limit у вызова контракта)
        let mut extra = raw.clone();
        int_field(18, 1_000_000, &mut extra);
        assert!(Transfer::parse(&extra).is_err());
        // другой вид операции в том же месте
        let mut other = raw.clone();
        let at = other.windows(2).position(|w| w == [0x08, 0x01]).unwrap();
        other[at + 1] = 31;
        assert!(Transfer::parse(&other).is_err());
        assert!(Transfer::parse(&raw[..raw.len() - 3]).is_err());
        assert!(Transfer::parse(&[]).is_err());
    }

    #[test]
    fn addresses() {
        let a = parse_address("TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7").unwrap();
        assert_eq!(address_text(&a), "TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7");
        // опечатка ловится контрольной суммой, чужой вид адреса не подходит
        assert!(parse_address("TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU8").is_err());
        assert!(parse_address("1A1zP1eP5QGefi2DMPTfTL5SLmv7DivfNa").is_err());
    }
}
