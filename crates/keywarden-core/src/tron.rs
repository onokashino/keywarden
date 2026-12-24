//! Перевод TRX: данные транзакции (protobuf), их разбор и подпись.
//!
//! Понимаются перевод монеты сети (TransferContract), перевод токена TRC-20 (вызов
//! `transfer(адрес, количество)` контракта токена) и обмен на SunSwap (`sun`). Прочие вызовы
//! контрактов не подписываются: показать человеку, что они делают, здесь нельзя.
//!
//! Перевод с пометкой обмена в данных транзакции это обмен через THORChain: так его читают
//! ноды THORChain (bifrost, `tron_block_scanner.go`).

use crate::swap::{Memo, TRON_USDT};
use sha2::Digest as _;

/// Что переводится: с какого адреса, на какой, сколько sun (1 TRX = 10^6).
#[derive(Debug, Clone, PartialEq)]
pub struct Transfer {
    /// адреса по 21 байту: 0x41 и 20 байт
    pub from: [u8; 21],
    pub to: [u8; 21],
    pub amount: u64,
    /// пометка обмена: тогда `to` это хранилище THORChain
    pub memo: Option<Memo>,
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
fn bytes_field(field: u32, data: &[u8], out: &mut Vec<u8>) {
    varint(u64::from((field << 3) | 2), out);
    varint(data.len() as u64, out);
    out.extend_from_slice(data);
}

fn int_field(field: u32, v: u64, out: &mut Vec<u8>) {
    varint(u64::from(field << 3), out);
    varint(v, out);
}

/// Прочитать одно поле: номер, число (у числовых) и содержимое (у байтовых).
fn field<'a>(data: &mut &'a [u8]) -> Option<(u32, u64, &'a [u8])> {
    fn number(data: &mut &[u8]) -> Option<u64> {
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let (&b, rest) = data.split_first()?;
            *data = rest;
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(v);
            }
            shift += 7;
            if shift > 63 {
                return None;
            }
        }
    }
    let tag = number(data)?;
    let n = u32::try_from(tag >> 3).ok()?;
    match tag & 7 {
        0 => Some((n, number(data)?, &[])),
        2 => {
            let len = usize::try_from(number(data)?).ok()?;
            let (body, rest) = (data.get(..len)?, data.get(len..)?);
            *data = rest;
            Some((n, 0, body))
        }
        _ => None,
    }
}

/// Поле №10 данных транзакции: пометка обмена текстом.
fn memo_field(memo: &Option<Memo>, out: &mut Vec<u8>) {
    if let Some(memo) = memo {
        bytes_field(10, memo.text().as_bytes(), out);
    }
}

fn parse_memo(body: &[u8]) -> Result<Option<Memo>, String> {
    let text = std::str::from_utf8(body)
        .map_err(|_| crate::tr!("пометка обмена не разобрана").to_string())?;
    Memo::parse(text).map(Some)
}

/// Вложенное сообщение из поля №2: так устроены и Contract (в нём Any), и Any (в нём сама
/// операция).
fn inner(mut data: &[u8]) -> Option<&[u8]> {
    let mut found = None;
    while !data.is_empty() {
        let (n, _, body) = field(&mut data)?;
        if n == 2 {
            found = Some(body);
        }
    }
    found
}

/// Подписать данные транзакции ключом отправителя и собрать готовую транзакцию.
fn sign_raw(raw: &[u8], from: &[u8; 21], secret: &[u8; 32]) -> Result<Vec<u8>, String> {
    let key = k256::ecdsa::SigningKey::from_slice(secret)
        .map_err(|_| crate::tr!("неверный приватный ключ").to_string())?;
    if address_of(secret)? != *from {
        return Err(crate::tr!("перевод с адреса, которого нет в этом кошельке").into());
    }
    let id: [u8; 32] = sha2::Sha256::digest(raw).into();
    let (sig, recovery) = key
        .sign_prehash_recoverable(&id)
        .map_err(|e| e.to_string())?;
    let mut signature = sig.to_bytes().to_vec();
    signature.push(recovery.to_byte());
    let mut tx = vec![];
    bytes_field(1, raw, &mut tx);
    bytes_field(2, &signature, &mut tx);
    Ok(tx)
}

/// Номер подписанной транзакции (hex): хеш её данных, первого поля сообщения.
/// Нужен, когда узел ответил «такая уже есть» и свой номер не прислал.
pub fn signed_id(signed: &[u8]) -> Option<String> {
    let (&tag, mut rest) = signed.split_first()?;
    if tag != 0x0a {
        return None;
    }
    let mut len = 0u64;
    for shift in (0..64).step_by(7) {
        let (&b, tail) = rest.split_first()?;
        rest = tail;
        len |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            break;
        }
    }
    let raw = rest.get(..usize::try_from(len).ok()?)?;
    Some(data_encoding::HEXLOWER.encode(&sha2::Sha256::digest(raw)))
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
        memo_field(&self.memo, &mut raw);
        bytes_field(11, &contract, &mut raw);
        int_field(14, self.timestamp, &mut raw);
        raw
    }

    /// Разобрать данные, присланные кошельком. Принимается только то, что собрал бы `raw`:
    /// любое отличие (другая операция, лишнее поле) это отказ.
    pub fn parse(raw: &[u8]) -> Result<Self, String> {
        let bad = || crate::tr!("транзакция не разобрана").to_string();
        let mut t = Self {
            from: [0; 21],
            to: [0; 21],
            amount: 0,
            memo: None,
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
                10 => t.memo = parse_memo(body)?,
                14 => t.timestamp = v,
                11 => {
                    // Contract -> Any -> TransferContract
                    let mut transfer = inner(body).and_then(inner).ok_or_else(bad)?;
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
        sign_raw(&self.raw(), &self.from, secret)
    }
}

/// Перевод токена TRC-20: вызов `transfer(адрес, количество)` контракта токена.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenTransfer {
    pub from: [u8; 21],
    /// контракт токена
    pub contract: [u8; 21],
    pub to: [u8; 21],
    /// количество в минимальных единицах токена
    pub amount: u128,
    /// сколько sun сеть может списать за выполнение, не больше
    pub fee_limit: u64,
    /// пометка обмена: тогда `to` это хранилище THORChain
    pub memo: Option<Memo>,
    pub ref_block_bytes: [u8; 2],
    pub ref_block_hash: [u8; 8],
    pub expiration: u64,
    pub timestamp: u64,
}

const TRIGGER_URL: &str = "type.googleapis.com/protocol.TriggerSmartContract";

impl TokenTransfer {
    /// Данные вызова: `transfer(адрес, количество)`, адрес без служебного байта 0x41.
    pub fn call_data(to: &[u8; 21], amount: u128) -> Vec<u8> {
        crate::evm::Tx::token_data(to[1..].try_into().expect("20 байт"), amount)
    }

    pub fn raw(&self) -> Vec<u8> {
        let mut trigger = vec![];
        bytes_field(1, &self.from, &mut trigger);
        bytes_field(2, &self.contract, &mut trigger);
        bytes_field(4, &Self::call_data(&self.to, self.amount), &mut trigger);
        let mut any = vec![];
        bytes_field(1, TRIGGER_URL.as_bytes(), &mut any);
        bytes_field(2, &trigger, &mut any);
        let mut contract = vec![];
        int_field(1, 31, &mut contract); // вид операции: TriggerSmartContract
        bytes_field(2, &any, &mut contract);
        let mut raw = vec![];
        bytes_field(1, &self.ref_block_bytes, &mut raw);
        bytes_field(4, &self.ref_block_hash, &mut raw);
        int_field(8, self.expiration, &mut raw);
        memo_field(&self.memo, &mut raw);
        bytes_field(11, &contract, &mut raw);
        int_field(14, self.timestamp, &mut raw);
        int_field(18, self.fee_limit, &mut raw);
        raw
    }

    /// Разобрать данные, присланные кошельком. Принимается только то, что собрал бы `raw`:
    /// другой вызов, приложенные монеты или лишнее поле это отказ.
    pub fn parse(raw: &[u8]) -> Result<Self, String> {
        let bad = || crate::tr!("транзакция не разобрана").to_string();
        let mut t = Self {
            from: [0; 21],
            contract: [0; 21],
            to: [0x41; 21],
            amount: 0,
            fee_limit: 0,
            memo: None,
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
                10 => t.memo = parse_memo(body)?,
                14 => t.timestamp = v,
                18 => t.fee_limit = v,
                11 => {
                    let mut trigger = inner(body).and_then(inner).ok_or_else(bad)?;
                    while !trigger.is_empty() {
                        let (n, _, body) = field(&mut trigger).ok_or_else(bad)?;
                        match n {
                            1 => t.from = body.try_into().map_err(|_| bad())?,
                            2 => t.contract = body.try_into().map_err(|_| bad())?,
                            4 => {
                                // a9059cbb, 32 байта адреса и 32 байта количества
                                if body.len() != 68 || body[36..52] != [0; 16] {
                                    return Err(bad());
                                }
                                t.to[1..].copy_from_slice(&body[16..36]);
                                t.amount =
                                    u128::from_be_bytes(body[52..68].try_into().expect("16"));
                            }
                            _ => return Err(bad()),
                        }
                    }
                }
                _ => return Err(bad()),
            }
        }
        if t.raw() != raw {
            return Err(crate::tr!(
                "это не перевод токена: такие вызовы контрактов не подписываются"
            )
            .into());
        }
        // другие токены THORChain не замечает: перевод на хранилище просто пропал бы
        if t.memo.is_some() && address_text(&t.contract) != TRON_USDT {
            return Err(crate::tr!("этот токен через THORChain не меняется").into());
        }
        Ok(t)
    }

    pub fn sign(&self, secret: &[u8; 32]) -> Result<Vec<u8>, String> {
        sign_raw(&self.raw(), &self.from, secret)
    }
}

/// Вызов контракта: адрес, приложенные TRX и данные. Что вызов делает, разбирает `sun`.
#[derive(Debug, Clone, PartialEq)]
pub struct Trigger {
    pub from: [u8; 21],
    pub contract: [u8; 21],
    /// сколько sun уходит контракту вместе с вызовом
    pub value: u64,
    pub data: Vec<u8>,
    /// сколько sun сеть может списать за выполнение, не больше
    pub fee_limit: u64,
    pub ref_block_bytes: [u8; 2],
    pub ref_block_hash: [u8; 8],
    pub expiration: u64,
    pub timestamp: u64,
}

impl Trigger {
    pub fn raw(&self) -> Vec<u8> {
        let mut trigger = vec![];
        bytes_field(1, &self.from, &mut trigger);
        bytes_field(2, &self.contract, &mut trigger);
        // ноль это значение по умолчанию: в данных его нет
        if self.value > 0 {
            int_field(3, self.value, &mut trigger);
        }
        bytes_field(4, &self.data, &mut trigger);
        let mut any = vec![];
        bytes_field(1, TRIGGER_URL.as_bytes(), &mut any);
        bytes_field(2, &trigger, &mut any);
        let mut contract = vec![];
        int_field(1, 31, &mut contract); // вид операции: TriggerSmartContract
        bytes_field(2, &any, &mut contract);
        let mut raw = vec![];
        bytes_field(1, &self.ref_block_bytes, &mut raw);
        bytes_field(4, &self.ref_block_hash, &mut raw);
        int_field(8, self.expiration, &mut raw);
        bytes_field(11, &contract, &mut raw);
        int_field(14, self.timestamp, &mut raw);
        int_field(18, self.fee_limit, &mut raw);
        raw
    }

    /// Разобрать данные, присланные кошельком. Принимается только то, что собрал бы `raw`.
    pub fn parse(raw: &[u8]) -> Result<Self, String> {
        let bad = || crate::tr!("транзакция не разобрана").to_string();
        let mut t = Self {
            from: [0; 21],
            contract: [0; 21],
            value: 0,
            data: vec![],
            fee_limit: 0,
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
                18 => t.fee_limit = v,
                11 => {
                    let mut trigger = inner(body).and_then(inner).ok_or_else(bad)?;
                    while !trigger.is_empty() {
                        let (n, v, body) = field(&mut trigger).ok_or_else(bad)?;
                        match n {
                            1 => t.from = body.try_into().map_err(|_| bad())?,
                            2 => t.contract = body.try_into().map_err(|_| bad())?,
                            3 => t.value = v,
                            4 => t.data = body.to_vec(),
                            _ => return Err(bad()),
                        }
                    }
                }
                _ => return Err(bad()),
            }
        }
        if t.raw() != raw {
            return Err(bad());
        }
        Ok(t)
    }

    /// Обмен на SunSwap или разрешение для него, если вызов именно такой.
    pub fn review(&self, now: u64) -> Result<crate::sun::Call, String> {
        let contract = self.contract[1..].try_into().expect("20 байт");
        crate::sun::review(contract, u128::from(self.value), &self.data, now)
    }
}

/// Что делается с замороженными TRX. Заморозка даёт адресу ресурсы сети (энергию или
/// пропускную способность), за счёт которых переводы не сжигают TRX.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StakeKind {
    /// заморозить TRX ради ресурса
    Freeze,
    /// начать разморозку: TRX вернутся через срок, заданный сетью (сейчас 14 дней)
    Unfreeze,
    /// забрать TRX, срок разморозки которых вышел
    Withdraw,
}

/// Операция с замороженными TRX.
#[derive(Debug, Clone, PartialEq)]
pub struct Stake {
    pub kind: StakeKind,
    pub from: [u8; 21],
    /// сколько sun; у `Withdraw` суммы нет (забирается всё, что созрело)
    pub amount: u64,
    /// ресурс: энергия, иначе пропускная способность
    pub energy: bool,
    pub ref_block_bytes: [u8; 2],
    pub ref_block_hash: [u8; 8],
    pub expiration: u64,
    pub timestamp: u64,
}

impl Stake {
    /// Номер вида операции в сети и название её сообщения.
    fn contract(kind: StakeKind) -> (u64, &'static str) {
        match kind {
            StakeKind::Freeze => (54, "FreezeBalanceV2Contract"),
            StakeKind::Unfreeze => (55, "UnfreezeBalanceV2Contract"),
            StakeKind::Withdraw => (56, "WithdrawExpireUnfreezeContract"),
        }
    }

    pub fn raw(&self) -> Vec<u8> {
        let (number, name) = Self::contract(self.kind);
        let mut body = vec![];
        bytes_field(1, &self.from, &mut body);
        if self.kind != StakeKind::Withdraw {
            int_field(2, self.amount, &mut body);
            // пропускная способность это значение по умолчанию: в данных его нет
            if self.energy {
                int_field(3, 1, &mut body);
            }
        }
        let mut any = vec![];
        bytes_field(
            1,
            format!("type.googleapis.com/protocol.{name}").as_bytes(),
            &mut any,
        );
        bytes_field(2, &body, &mut any);
        let mut contract = vec![];
        int_field(1, number, &mut contract);
        bytes_field(2, &any, &mut contract);
        let mut raw = vec![];
        bytes_field(1, &self.ref_block_bytes, &mut raw);
        bytes_field(4, &self.ref_block_hash, &mut raw);
        int_field(8, self.expiration, &mut raw);
        bytes_field(11, &contract, &mut raw);
        int_field(14, self.timestamp, &mut raw);
        raw
    }

    /// Разобрать данные, присланные кошельком. Принимается только то, что собрал бы `raw`.
    pub fn parse(raw: &[u8]) -> Result<Self, String> {
        let bad = || crate::tr!("транзакция не разобрана").to_string();
        let mut t = Self {
            kind: StakeKind::Freeze,
            from: [0; 21],
            amount: 0,
            energy: false,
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
                    // вид операции лежит в Contract, её поля глубже
                    let mut contract = body;
                    while !contract.is_empty() {
                        let (n, v, _) = field(&mut contract).ok_or_else(bad)?;
                        if n == 1 {
                            t.kind = match v {
                                54 => StakeKind::Freeze,
                                55 => StakeKind::Unfreeze,
                                56 => StakeKind::Withdraw,
                                _ => return Err(bad()),
                            };
                        }
                    }
                    let mut fields = inner(body).and_then(inner).ok_or_else(bad)?;
                    while !fields.is_empty() {
                        let (n, v, body) = field(&mut fields).ok_or_else(bad)?;
                        match n {
                            1 => t.from = body.try_into().map_err(|_| bad())?,
                            2 => t.amount = v,
                            3 => t.energy = v == 1,
                            _ => return Err(bad()),
                        }
                    }
                }
                _ => return Err(bad()),
            }
        }
        if t.raw() != raw {
            return Err(bad());
        }
        Ok(t)
    }
}

/// Голосование за представителей сети или сбор награды за него. Голоса даёт замороженный
/// TRX (один голос за один TRX); новое голосование заменяет прежнее целиком.
#[derive(Debug, Clone, PartialEq)]
pub struct Vote {
    pub from: [u8; 21],
    /// за кого и сколько голосов; пусто: это сбор награды, а не голосование
    pub votes: Vec<([u8; 21], u64)>,
    pub ref_block_bytes: [u8; 2],
    pub ref_block_hash: [u8; 8],
    pub expiration: u64,
    pub timestamp: u64,
}

impl Vote {
    /// Сбор награды: отдельный вид операции без голосов.
    pub fn is_claim(&self) -> bool {
        self.votes.is_empty()
    }

    pub fn raw(&self) -> Vec<u8> {
        let (number, name) = if self.is_claim() {
            (13, "WithdrawBalanceContract")
        } else {
            (4, "VoteWitnessContract")
        };
        let mut body = vec![];
        bytes_field(1, &self.from, &mut body);
        for (to, count) in &self.votes {
            let mut vote = vec![];
            bytes_field(1, to, &mut vote);
            int_field(2, *count, &mut vote);
            bytes_field(2, &vote, &mut body);
        }
        let mut any = vec![];
        bytes_field(
            1,
            format!("type.googleapis.com/protocol.{name}").as_bytes(),
            &mut any,
        );
        bytes_field(2, &body, &mut any);
        let mut contract = vec![];
        int_field(1, number, &mut contract);
        bytes_field(2, &any, &mut contract);
        let mut raw = vec![];
        bytes_field(1, &self.ref_block_bytes, &mut raw);
        bytes_field(4, &self.ref_block_hash, &mut raw);
        int_field(8, self.expiration, &mut raw);
        bytes_field(11, &contract, &mut raw);
        int_field(14, self.timestamp, &mut raw);
        raw
    }

    /// Разобрать данные, присланные кошельком. Принимается только то, что собрал бы `raw`.
    pub fn parse(raw: &[u8]) -> Result<Self, String> {
        let bad = || crate::tr!("транзакция не разобрана").to_string();
        let mut t = Self {
            from: [0; 21],
            votes: vec![],
            ref_block_bytes: [0; 2],
            ref_block_hash: [0; 8],
            expiration: 0,
            timestamp: 0,
        };
        let mut kind = 0;
        let mut data = raw;
        while !data.is_empty() {
            let (n, v, body) = field(&mut data).ok_or_else(bad)?;
            match n {
                1 => t.ref_block_bytes = body.try_into().map_err(|_| bad())?,
                4 => t.ref_block_hash = body.try_into().map_err(|_| bad())?,
                8 => t.expiration = v,
                14 => t.timestamp = v,
                11 => {
                    let mut contract = body;
                    while !contract.is_empty() {
                        let (n, v, _) = field(&mut contract).ok_or_else(bad)?;
                        if n == 1 {
                            kind = v;
                        }
                    }
                    let mut fields = inner(body).and_then(inner).ok_or_else(bad)?;
                    while !fields.is_empty() {
                        let (n, _, body) = field(&mut fields).ok_or_else(bad)?;
                        match n {
                            1 => t.from = body.try_into().map_err(|_| bad())?,
                            2 => {
                                let (mut to, mut count) = ([0u8; 21], 0);
                                let mut vote = body;
                                while !vote.is_empty() {
                                    let (n, v, body) = field(&mut vote).ok_or_else(bad)?;
                                    match n {
                                        1 => to = body.try_into().map_err(|_| bad())?,
                                        2 => count = v,
                                        _ => return Err(bad()),
                                    }
                                }
                                t.votes.push((to, count));
                            }
                            _ => return Err(bad()),
                        }
                    }
                }
                _ => return Err(bad()),
            }
        }
        // вид операции должен совпасть с тем, что в ней лежит: голоса или их отсутствие
        let fits = match kind {
            4 => !t.votes.is_empty() && t.votes.iter().all(|(_, count)| *count > 0),
            13 => t.votes.is_empty(),
            _ => false,
        };
        if !fits || t.raw() != raw {
            return Err(bad());
        }
        Ok(t)
    }
}

/// Что просят подписать: перевод монеты сети, перевод токена, операцию с заморозкой,
/// голосование, сбор награды или обмен на SunSwap.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Trx(Transfer),
    Token(TokenTransfer),
    Stake(Stake),
    Vote(Vote),
    Swap(Trigger, crate::sun::Call),
}

impl Action {
    /// `now`: текущее время, секунды Unix (у обмена есть срок).
    pub fn parse(raw: &[u8], now: u64) -> Result<Self, String> {
        if let Ok(t) = Transfer::parse(raw) {
            return Ok(Self::Trx(t));
        }
        if let Ok(t) = Stake::parse(raw) {
            return Ok(Self::Stake(t));
        }
        if let Ok(t) = Vote::parse(raw) {
            return Ok(Self::Vote(t));
        }
        let token = match TokenTransfer::parse(raw) {
            Ok(t) => return Ok(Self::Token(t)),
            Err(e) => e,
        };
        // не перевод токена, а другой вызов контракта: годится только обмен
        let Ok(trigger) = Trigger::parse(raw) else {
            return Err(token);
        };
        let call = trigger.review(now)?;
        Ok(Self::Swap(trigger, call))
    }

    pub fn from(&self) -> &[u8; 21] {
        match self {
            Self::Trx(t) => &t.from,
            Self::Token(t) => &t.from,
            Self::Stake(t) => &t.from,
            Self::Vote(t) => &t.from,
            Self::Swap(t, _) => &t.from,
        }
    }

    pub fn sign(&self, secret: &[u8; 32]) -> Result<Vec<u8>, String> {
        match self {
            Self::Trx(t) => t.sign(secret),
            Self::Token(t) => t.sign(secret),
            Self::Stake(t) => sign_raw(&t.raw(), &t.from, secret),
            Self::Vote(t) => sign_raw(&t.raw(), &t.from, secret),
            Self::Swap(t, _) => sign_raw(&t.raw(), &t.from, secret),
        }
    }
}

/// Известный токен TRC-20: как его показать человеку.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Token {
    pub symbol: &'static str,
    pub decimals: u32,
    pub contract: &'static str,
}

/// Токены, которые кошелёк и Keywarden называют по имени. `test`: тестовая сеть Nile.
pub fn tokens(test: bool) -> &'static [Token] {
    const MAIN: &[Token] = &[
        Token {
            symbol: "USDT",
            decimals: 6,
            contract: "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t",
        },
        Token {
            symbol: "USDC",
            decimals: 6,
            contract: "TEkxiTehnzSmSe2XqrBj4w32RUN966rdz8",
        },
    ];
    const NILE: &[Token] = &[Token {
        symbol: "USDT",
        decimals: 6,
        contract: "TXYZopYRdj2D9XRtbG411XZZ3kM5VkAeBf",
    }];
    if test { NILE } else { MAIN }
}

pub fn token_by_contract(test: bool, contract: &[u8; 21]) -> Option<Token> {
    let text = address_text(contract);
    tokens(test).iter().copied().find(|t| t.contract == text)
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
    #[test]
    fn votes_and_reward_claims_roundtrip_and_do_not_mix() {
        let vote = Vote {
            from: [0x41; 21],
            votes: vec![([0x42; 21], 150), ([0x43; 21], 7)],
            ref_block_bytes: [1, 2],
            ref_block_hash: [3; 8],
            expiration: 1_700_000_060_000,
            timestamp: 1_700_000_000_000,
        };
        let raw = vote.raw();
        assert_eq!(
            Action::parse(&raw, NOW).unwrap(),
            Action::Vote(vote.clone())
        );
        let claim = Vote {
            votes: vec![],
            ..vote.clone()
        };
        assert!(claim.is_claim());
        assert_eq!(
            Action::parse(&claim.raw(), NOW).unwrap(),
            Action::Vote(claim)
        );
        // голос с нулём голосов и лишние байты не проходят
        let zero = Vote {
            votes: vec![([0x42; 21], 0)],
            ..vote.clone()
        };
        assert!(Vote::parse(&zero.raw()).is_err());
        assert!(Vote::parse(&[raw.as_slice(), &[0]].concat()).is_err());
        // это не перевод и не заморозка: другие разборы его не принимают
        assert!(Transfer::parse(&raw).is_err() && Stake::parse(&raw).is_err());
    }

    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn transfer() -> Transfer {
        Transfer {
            from: address_of(&[3; 32]).unwrap(),
            to: parse_address("TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7").unwrap(),
            amount: 1_500_000,
            memo: None,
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
        // номер по подписанным байтам тот же, что по данным перевода
        assert_eq!(
            signed_id(&tx),
            Some(data_encoding::HEXLOWER.encode(&t.id()))
        );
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

    fn token() -> TokenTransfer {
        TokenTransfer {
            from: address_of(&[3; 32]).unwrap(),
            contract: parse_address("TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t").unwrap(),
            to: parse_address("TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7").unwrap(),
            amount: 12_500_000,
            fee_limit: 30_000_000,
            memo: None,
            ref_block_bytes: [0x12, 0x34],
            ref_block_hash: [9; 8],
            expiration: 1_800_000_060_000,
            timestamp: 1_800_000_000_000,
        }
    }

    #[test]
    fn token_transfer_roundtrips_and_is_told_apart_from_a_coin_transfer() {
        let t = token();
        let raw = t.raw();
        assert_eq!(TokenTransfer::parse(&raw).unwrap(), t);
        assert_eq!(Action::parse(&raw, NOW).unwrap(), Action::Token(t.clone()));
        assert_eq!(
            Action::parse(&transfer().raw(), NOW).unwrap(),
            Action::Trx(transfer())
        );
        let known = token_by_contract(false, &t.contract).unwrap();
        assert_eq!((known.symbol, known.decimals), ("USDT", 6));
        // тот же контракт в тестовой сети не известен
        assert!(token_by_contract(true, &t.contract).is_none());
        assert!(t.sign(&[3; 32]).is_ok() && t.sign(&[4; 32]).is_err());
    }

    #[test]
    fn other_contract_calls_are_refused() {
        let raw = token().raw();
        // другой вызов того же контракта: approve вместо transfer
        let at = raw
            .windows(4)
            .position(|w| w == [0xa9, 0x05, 0x9c, 0xbb])
            .unwrap();
        let mut approve = raw.clone();
        approve[at..at + 4].copy_from_slice(&[0x09, 0x5e, 0xa7, 0xb3]);
        assert!(Action::parse(&approve, NOW).is_err());
        // обрезанные данные
        assert!(Action::parse(&raw[..raw.len() - 2], NOW).is_err());
    }

    #[test]
    fn swap_memo_rides_in_the_transaction_data_and_only_usdt_may_carry_it() {
        let memo = Memo {
            coin: crate::wallet_derive::Coin::Btc,
            dest: "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu".into(),
            limit: 150_000,
        };
        let t = Transfer {
            memo: Some(memo.clone()),
            ..transfer()
        };
        let raw = t.raw();
        assert_eq!(Action::parse(&raw, NOW).unwrap(), Action::Trx(t));
        // пометка лежит текстом в поле №10, как её читают ноды THORChain
        let text = memo.text();
        let mut field = vec![0x52, text.len() as u8];
        field.extend_from_slice(text.as_bytes());
        assert!(raw.windows(field.len()).any(|w| w == field));
        // чужой текст в этом поле не подписывается
        let at = raw.windows(2).position(|w| w == b"=:").unwrap();
        let mut other = raw.clone();
        other[at] = b'+';
        assert!(Action::parse(&other, NOW).is_err());

        let usdt = TokenTransfer {
            memo: Some(memo.clone()),
            ..token()
        };
        assert_eq!(
            Action::parse(&usdt.raw(), NOW).unwrap(),
            Action::Token(usdt.clone())
        );
        let usdc = TokenTransfer {
            contract: parse_address("TEkxiTehnzSmSe2XqrBj4w32RUN966rdz8").unwrap(),
            ..usdt
        };
        assert!(Action::parse(&usdc.raw(), NOW).is_err());
    }

    #[test]
    fn contract_calls_are_signed_only_as_sunswap_swaps() {
        use crate::sun;
        let usdt = parse_address(TRON_USDT).unwrap();
        let me = address_of(&[3; 32]).unwrap();
        let swap = sun::Single {
            token_in: sun::WTRX,
            token_out: usdt[1..].try_into().unwrap(),
            fee: 500,
            to: me[1..].try_into().unwrap(),
            deadline: NOW + 1200,
            amount_in: 100_000_000,
            min_out: 28_000_000,
            unwrap: false,
        };
        let mut router = [0x41; 21];
        router[1..].copy_from_slice(&sun::V3.address);
        let t = Trigger {
            from: me,
            contract: router,
            value: 100_000_000,
            data: swap.data(),
            fee_limit: 30_000_000,
            ref_block_bytes: [0x12, 0x34],
            ref_block_hash: [9; 8],
            expiration: 1_800_000_060_000,
            timestamp: 1_800_000_000_000,
        };
        let parsed = Action::parse(&t.raw(), NOW).unwrap();
        assert_eq!(parsed, Action::Swap(t.clone(), sun::Call::Single(swap)));
        assert!(parsed.sign(&[3; 32]).is_ok() && parsed.sign(&[4; 32]).is_err());
        // тот же вызов в адрес другого контракта и вызов без приложенных TRX не подписываются
        let elsewhere = Trigger {
            contract: usdt,
            ..t.clone()
        };
        assert!(Action::parse(&elsewhere.raw(), NOW).is_err());
        let unpaid = Trigger { value: 0, ..t };
        assert!(Action::parse(&unpaid.raw(), NOW).is_err());
    }

    #[test]
    fn staking_operations_roundtrip() {
        let base = Stake {
            kind: StakeKind::Freeze,
            from: address_of(&[3; 32]).unwrap(),
            amount: 100_000_000,
            energy: true,
            ref_block_bytes: [0x12, 0x34],
            ref_block_hash: [9; 8],
            expiration: 1_800_000_060_000,
            timestamp: 1_800_000_000_000,
        };
        for kind in [StakeKind::Freeze, StakeKind::Unfreeze, StakeKind::Withdraw] {
            for energy in [true, false] {
                let mut t = Stake {
                    kind,
                    energy,
                    ..base.clone()
                };
                // у «забрать» нет ни суммы, ни ресурса
                if kind == StakeKind::Withdraw {
                    t.amount = 0;
                    t.energy = false;
                }
                assert_eq!(
                    Action::parse(&t.raw(), NOW).unwrap(),
                    Action::Stake(t.clone())
                );
                assert!(Action::Stake(t).sign(&[3; 32]).is_ok());
            }
        }
        // заморозку не спутать с переводом: это разные операции с разным разбором
        assert!(Transfer::parse(&base.raw()).is_err());
        assert!(Stake::parse(&transfer().raw()).is_err());
    }
}
