//! Отправка Bitcoin: выбор монет, комиссия, сборка транзакции (PSBT) и её завершение после
//! подписи. Ключей здесь нет: подписывает Keywarden, и он же показывает человеку, куда и
//! сколько уходит. Кошелёк только готовит транзакцию и отправляет подписанную в сеть.

use bitcoin::absolute::LockTime;
use bitcoin::bip32::{ChildNumber, DerivationPath, Fingerprint, Xpub};
use bitcoin::psbt::Psbt;
use bitcoin::secp256k1::Secp256k1;
use bitcoin::transaction::Version;
use bitcoin::{
    Address, Amount, CompressedPublicKey, Network, OutPoint, ScriptBuf, Sequence, Transaction,
    TxIn, TxOut, Txid, Witness,
};
use keywarden_core::tr;
use keywarden_core::wallet_derive::Script;
use std::collections::HashMap;
use std::str::FromStr;

/// Монета кошелька, которую можно потратить.
#[derive(Debug, Clone, PartialEq)]
pub struct Utxo {
    pub txid: Txid,
    pub vout: u32,
    pub value: u64,
    /// 0 приём, 1 сдача, и номер адреса: по ним Keywarden находит ключ
    pub chain: u32,
    pub index: u32,
}

/// Что получится: какие монеты тратятся, сколько уходит получателю, в комиссию и в сдачу.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub inputs: Vec<Utxo>,
    pub amount: u64,
    /// остальные получатели, если их несколько: скрипт и сумма
    pub extra: Vec<(ScriptBuf, u64)>,
    pub fee: u64,
    /// 0: сдачи нет (её остаток меньше «пыли» и ушёл в комиссию, или отправляется всё)
    pub change: u64,
}

/// Меньше этого выход сеть не передаёт: такая сдача дороже, чем её потом потратить.
/// У Dogecoin порог свой: 0.01 DOGE.
pub fn dust(coin: keywarden_core::wallet_derive::Coin) -> u64 {
    if coin == keywarden_core::wallet_derive::Coin::Doge {
        1_000_000
    } else {
        546
    }
}

/// Сумма «0.0015» в сатоши. Без чисел с плавающей точкой: в деньгах округлять нельзя.
pub fn parse_amount(text: &str) -> Result<u64, String> {
    let t = text.trim().replace(',', ".");
    let bad = || tr!("сумма: число вроде 0.0015").to_string();
    let (whole, frac) = t.split_once('.').unwrap_or((t.as_str(), ""));
    if t.is_empty()
        || frac.len() > 8
        || !whole
            .chars()
            .chain(frac.chars())
            .all(|c| c.is_ascii_digit())
        || (whole.is_empty() && frac.is_empty())
    {
        return Err(bad());
    }
    let whole: u64 = if whole.is_empty() {
        0
    } else {
        whole.parse().map_err(|_| bad())?
    };
    let frac: u64 = format!("{frac:0<8}").parse().map_err(|_| bad())?;
    whole
        .checked_mul(100_000_000)
        .and_then(|w| w.checked_add(frac))
        .filter(|v| *v <= 21_000_000 * 100_000_000)
        .ok_or_else(bad)
}

/// Размер входа в виртуальных байтах для вида адреса кошелька.
fn input_vsize(kind: Script) -> u64 {
    match kind {
        Script::Segwit => 68,
        Script::Nested => 91,
        Script::Legacy => 148,
    }
}

/// Размер выхода: 8 байт суммы, длина скрипта и сам скрипт.
fn output_vsize(script: &bitcoin::Script) -> u64 {
    9 + script.len() as u64
}

fn fee_for(inputs: usize, kind: Script, outputs: &[&bitcoin::Script], rate: f64) -> u64 {
    let vsize = 11
        + inputs as u64 * input_vsize(kind)
        + outputs.iter().map(|s| output_vsize(s)).sum::<u64>();
    (vsize as f64 * rate).ceil() as u64
}

/// Выбрать монеты. `amount`: сколько получателю; `None`: отправить всё. `rate`: сат за
/// виртуальный байт. Монеты берутся от крупных к мелким: так их меньше и комиссия ниже.
pub fn plan(
    utxos: &[Utxo],
    kind: Script,
    to: &bitcoin::Script,
    change: &bitcoin::Script,
    amount: Option<u64>,
    rate: f64,
    dust: u64,
) -> Result<Plan, String> {
    plan_many(utxos, kind, to, &[], change, amount, rate, dust)
}

/// То же с несколькими получателями: `extra` это остальные, их суммы заданы точно.
#[allow(clippy::too_many_arguments)]
pub fn plan_many(
    utxos: &[Utxo],
    kind: Script,
    to: &bitcoin::Script,
    extra: &[(ScriptBuf, u64)],
    change: &bitcoin::Script,
    amount: Option<u64>,
    rate: f64,
    dust: u64,
) -> Result<Plan, String> {
    let short = || tr!("не хватает средств вместе с комиссией").to_string();
    let small = || tr!("сумма слишком мала: сеть не передаст такой перевод").to_string();
    // выход с данными (пометка обмена) монет не несёт; остальным получателям «пыль» нельзя
    if extra
        .iter()
        .any(|(script, value)| !script.is_op_return() && *value < dust)
    {
        return Err(small());
    }
    let others: u64 = extra.iter().map(|(_, value)| value).sum();
    let outputs = |with_change: bool| {
        let mut list: Vec<&bitcoin::Script> = vec![to];
        list.extend(extra.iter().map(|(script, _)| script.as_script()));
        if with_change {
            list.push(change);
        }
        list
    };
    let mut coins: Vec<Utxo> = utxos.to_vec();
    coins.sort_by_key(|c| std::cmp::Reverse(c.value));
    let Some(amount) = amount else {
        let total: u64 = coins.iter().map(|u| u.value).sum();
        let fee = fee_for(coins.len(), kind, &outputs(false), rate);
        let amount = total
            .checked_sub(fee)
            .and_then(|rest| rest.checked_sub(others))
            .filter(|a| *a >= dust)
            .ok_or_else(short)?;
        return Ok(Plan {
            inputs: coins,
            amount,
            extra: extra.to_vec(),
            fee,
            change: 0,
        });
    };
    if amount < dust {
        return Err(small());
    }
    let need = amount.checked_add(others).ok_or_else(short)?;
    let mut inputs = vec![];
    let mut total = 0u64;
    for coin in coins {
        total += coin.value;
        inputs.push(coin);
        let with_change = fee_for(inputs.len(), kind, &outputs(true), rate);
        let alone = fee_for(inputs.len(), kind, &outputs(false), rate);
        let enough = |extra: u64| need.checked_add(extra).is_some_and(|n| total >= n);
        if with_change.checked_add(dust).is_some_and(enough) {
            return Ok(Plan {
                change: total - need - with_change,
                inputs,
                amount,
                extra: extra.to_vec(),
                fee: with_change,
            });
        }
        // сдача вышла бы «пылью»: её остаток уходит в комиссию
        if enough(alone) {
            return Ok(Plan {
                fee: total - need,
                inputs,
                amount,
                extra: extra.to_vec(),
                change: 0,
            });
        }
    }
    Err(short())
}

/// Ключ счёта как xpub (tpub в тестовой сети). У ypub, zpub, Ltub и других видов ключ тот
/// же, а префикс другой: он говорит только о виде адресов.
fn standard_xpub(text: &str, test: bool) -> Result<Xpub, String> {
    let text = text.trim();
    if let Ok(x) = Xpub::from_str(text) {
        return Ok(x);
    }
    let bad = || tr!("не похоже на xpub").to_string();
    let mut raw = bitcoin::base58::decode_check(text).map_err(|_| bad())?;
    if raw.len() != 78 {
        return Err(bad());
    }
    let version: [u8; 4] = if test {
        [0x04, 0x35, 0x87, 0xCF]
    } else {
        [0x04, 0x88, 0xB2, 0x1E]
    };
    raw[..4].copy_from_slice(&version);
    Xpub::decode(&raw).map_err(|_| bad())
}

/// Открытое по счёту кошелька: из этого выводятся ключи адресов и пути для Keywarden.
pub struct Keys {
    pub xpub: Xpub,
    /// отпечаток корневого ключа и путь счёта («84'/0'/0'»): по ним Keywarden узнаёт свои входы
    pub fingerprint: Fingerprint,
    pub account: DerivationPath,
    pub kind: Script,
    pub net: Network,
}

impl Keys {
    pub fn new(
        xpub: &str,
        fingerprint: &str,
        path: &str,
        kind: Script,
        test: bool,
    ) -> Result<Self, String> {
        let bad = |_| tr!("неожиданный ответ Keywarden").to_string();
        let xpub = standard_xpub(xpub, test).map_err(|_| bad(()))?;
        Ok(Self {
            // у наблюдаемого ключа без происхождения корень неизвестен: пути в PSBT идут
            // от самого ключа, так их понимают Sparrow и Electrum
            fingerprint: if fingerprint.is_empty() {
                xpub.fingerprint()
            } else {
                Fingerprint::from_str(fingerprint).map_err(|_| bad(()))?
            },
            account: if path.is_empty() {
                DerivationPath::master()
            } else {
                DerivationPath::from_str(&format!("m/{path}")).map_err(|_| bad(()))?
            },
            xpub,
            kind,
            net: if test {
                Network::Testnet
            } else {
                Network::Bitcoin
            },
        })
    }

    pub fn key(
        &self,
        chain: u32,
        index: u32,
    ) -> Result<(CompressedPublicKey, DerivationPath), String> {
        let secp = Secp256k1::verification_only();
        let steps = [
            ChildNumber::from_normal_idx(chain).map_err(|e| e.to_string())?,
            ChildNumber::from_normal_idx(index).map_err(|e| e.to_string())?,
        ];
        let key = self
            .xpub
            .derive_pub(&secp, &steps)
            .map_err(|e| e.to_string())?;
        Ok((key.to_pub(), self.account.extend(steps)))
    }

    /// Скрипт своего адреса.
    pub fn script(&self, chain: u32, index: u32) -> Result<ScriptBuf, String> {
        let (key, _) = self.key(chain, index)?;
        Ok(match self.kind {
            Script::Segwit => Address::p2wpkh(&key, self.net),
            Script::Nested => Address::p2shwpkh(&key, self.net),
            Script::Legacy => Address::p2pkh(key, self.net),
        }
        .script_pubkey())
    }
}

/// Адрес получателя: существует ли такой и из этой ли он сети.
pub fn recipient(
    text: &str,
    coin: keywarden_core::wallet_derive::Coin,
    test: bool,
) -> Result<ScriptBuf, String> {
    use keywarden_core::wallet_derive::{Coin, address_script};
    // у Litecoin своя запись адресов; у Bitcoin разбор библиотечный
    if coin != Coin::Btc {
        return address_script(coin, test, text).map(ScriptBuf::from_bytes);
    }
    let address = Address::from_str(text.trim())
        .map_err(|_| tr!("адрес получателя не распознан").to_string())?;
    let net = if test {
        Network::Testnet
    } else {
        Network::Bitcoin
    };
    address
        .require_network(net)
        .map(|a| a.script_pubkey())
        .map_err(|_| tr!("этот адрес из другой сети").to_string())
}

/// Собрать неподписанную транзакцию со всем, что нужно Keywarden для проверки и подписи:
/// прошлые транзакции входов (из них он сам берёт суммы) и пути ключей.
pub fn build(
    plan: &Plan,
    keys: &Keys,
    to: ScriptBuf,
    change_index: u32,
    previous: &HashMap<Txid, Transaction>,
) -> Result<Psbt, String> {
    let mut output = vec![TxOut {
        value: Amount::from_sat(plan.amount),
        script_pubkey: to,
    }];
    let out = |(script, value): &(ScriptBuf, u64)| TxOut {
        value: Amount::from_sat(*value),
        script_pubkey: script.clone(),
    };
    output.extend(plan.extra.iter().filter(|e| !e.0.is_op_return()).map(out));
    if plan.change > 0 {
        output.push(TxOut {
            value: Amount::from_sat(plan.change),
            script_pubkey: keys.script(1, change_index)?,
        });
    }
    // данные идут последними: так их ждёт обмен (получатель, сдача, пометка)
    output.extend(plan.extra.iter().filter(|e| e.0.is_op_return()).map(out));
    let tx = Transaction {
        version: Version::TWO,
        lock_time: LockTime::ZERO,
        input: plan
            .inputs
            .iter()
            .map(|u| TxIn {
                previous_output: OutPoint {
                    txid: u.txid,
                    vout: u.vout,
                },
                script_sig: ScriptBuf::new(),
                // комиссию можно будет поднять, если перевод застрянет
                sequence: Sequence::ENABLE_RBF_NO_LOCKTIME,
                witness: Witness::new(),
            })
            .collect(),
        output,
    };
    let mut psbt = Psbt::from_unsigned_tx(tx).map_err(|e| e.to_string())?;
    for (input, coin) in psbt.inputs.iter_mut().zip(&plan.inputs) {
        let prev = previous
            .get(&coin.txid)
            .ok_or(tr!("сервер не отдал прошлую транзакцию монеты"))?;
        let out = prev
            .output
            .get(coin.vout as usize)
            .filter(|o| o.value.to_sat() == coin.value && prev.compute_txid() == coin.txid)
            .ok_or(tr!("сервер отдал не ту транзакцию: перевод остановлен"))?;
        let (key, path) = keys.key(coin.chain, coin.index)?;
        if out.script_pubkey != keys.script(coin.chain, coin.index)? {
            return Err(tr!("монета лежит не на адресе этого кошелька").into());
        }
        if keys.kind != Script::Legacy {
            input.witness_utxo = Some(out.clone());
        }
        if keys.kind == Script::Nested {
            input.redeem_script = Some(ScriptBuf::new_p2wpkh(&key.wpubkey_hash()));
        }
        input.non_witness_utxo = Some(prev.clone());
        input
            .bip32_derivation
            .insert(key.0, (keys.fingerprint, path));
    }
    if plan.change > 0 {
        // сдача идёт за получателем и остальными получателями: по пометке Keywarden узнаёт свой
        // адрес, иначе показал бы его чужим
        let at = 1 + plan.extra.iter().filter(|e| !e.0.is_op_return()).count();
        let (key, path) = keys.key(1, change_index)?;
        psbt.outputs[at]
            .bip32_derivation
            .insert(key.0, (keys.fingerprint, path));
    }
    Ok(psbt)
}

/// Собрать из подписанного PSBT готовую транзакцию: подписи встают на свои места.
pub fn finalize(mut psbt: Psbt, kind: Script) -> Result<Transaction, String> {
    let unsigned = || tr!("Keywarden вернул транзакцию без подписи").to_string();
    for (i, input) in psbt.inputs.iter().enumerate() {
        let (key, sig) = input.partial_sigs.iter().next().ok_or_else(unsigned)?;
        let txin = &mut psbt.unsigned_tx.input[i];
        let witness = || {
            let mut w = Witness::new();
            w.push(sig.to_vec());
            w.push(key.to_bytes());
            w
        };
        match kind {
            Script::Segwit => txin.witness = witness(),
            Script::Nested => {
                let redeem = input.redeem_script.clone().ok_or_else(unsigned)?;
                let push = bitcoin::script::PushBytesBuf::try_from(redeem.into_bytes())
                    .map_err(|e| e.to_string())?;
                txin.script_sig = bitcoin::script::Builder::new()
                    .push_slice(push)
                    .into_script();
                txin.witness = witness();
            }
            Script::Legacy => {
                let sig = bitcoin::script::PushBytesBuf::try_from(sig.to_vec())
                    .map_err(|e| e.to_string())?;
                txin.script_sig = bitcoin::script::Builder::new()
                    .push_slice(sig)
                    .push_key(key)
                    .into_script();
            }
        }
    }
    Ok(psbt.unsigned_tx)
}

/// Замена застрявшего перевода: те же монеты, комиссия выше. `cancel`: вместо получателей
/// всё возвращается на этот свой адрес. Ответ: план, первый получатель и номер адреса сдачи.
///
/// Сеть принимает замену, только если она платит больше прежней хотя бы на цену своей
/// передачи. Прибавка берётся из сдачи: новых монет замена не добавляет.
///
/// `own`: транзакция отправлена этим кошельком (номер совпал с записанным при отправке).
/// Иначе её выходы придумал сервер, и прежней комиссии по ним верить нельзя: сервер мог
/// занизить выходы, и отмена отдала бы почти всё в комиссию.
pub fn replacement(
    tx: &Transaction,
    previous: &HashMap<Txid, Transaction>,
    places: &HashMap<Vec<u8>, (u32, u32)>,
    rate: f64,
    cancel: Option<ScriptBuf>,
    dust: u64,
    own: bool,
) -> Result<(Plan, ScriptBuf, u32), String> {
    if !own && cancel.is_none() {
        return Err(
            tr!("этот перевод отправлен не из этого кошелька: его можно только отменить").into(),
        );
    }
    let mut inputs = vec![];
    for i in &tx.input {
        if !i.sequence.is_rbf() {
            return Err(tr!("этот перевод отправлен без права замены").into());
        }
        let out = previous
            .get(&i.previous_output.txid)
            .filter(|p| p.compute_txid() == i.previous_output.txid)
            .and_then(|p| p.output.get(i.previous_output.vout as usize))
            .ok_or(tr!("сервер не отдал прошлую транзакцию монеты"))?;
        let (chain, index) = *places
            .get(out.script_pubkey.as_bytes())
            .ok_or(tr!("в переводе есть монеты не этого кошелька"))?;
        inputs.push(Utxo {
            txid: i.previous_output.txid,
            vout: i.previous_output.vout,
            value: out.value.to_sat(),
            chain,
            index,
        });
    }
    let total: u64 = inputs.iter().map(|u| u.value).sum();
    let paid: u64 = tx.output.iter().map(|o| o.value.to_sat()).sum();
    let old_fee = total
        .checked_sub(paid)
        .ok_or(tr!("сервер отдал не ту транзакцию: перевод остановлен"))?;
    let vsize = tx.vsize() as u64;
    let by_rate = (vsize as f64 * rate).ceil() as u64;
    let fee = if own {
        by_rate.max(old_fee + vsize)
    } else {
        by_rate
    };
    // сдача: выход на свой адрес сдачи; остальное получатели
    let change_at = tx.output.iter().position(|o| {
        places
            .get(o.script_pubkey.as_bytes())
            .is_some_and(|p| p.0 == 1)
    });
    let change_index = change_at
        .and_then(|at| places.get(tx.output[at].script_pubkey.as_bytes()))
        .map_or(0, |p| p.1);
    if let Some(to) = cancel {
        let amount = total
            .checked_sub(fee)
            .filter(|a| *a >= dust)
            .ok_or(tr!("монет не хватает на комиссию отмены"))?;
        let plan = Plan {
            inputs,
            amount,
            extra: vec![],
            fee,
            change: 0,
        };
        return Ok((plan, to, change_index));
    }
    let short = || tr!("сдачи не хватает, чтобы поднять комиссию").to_string();
    let change = change_at.map_or(0, |at| tx.output[at].value.to_sat());
    let left = change.checked_sub(fee - old_fee).ok_or_else(short)?;
    let mut recipients = tx
        .output
        .iter()
        .enumerate()
        .filter(|(at, _)| Some(*at) != change_at)
        .map(|(_, o)| (o.script_pubkey.clone(), o.value.to_sat()));
    let (to, amount) = recipients
        .next()
        .ok_or(tr!("у перевода нет получателя: его можно только отменить"))?;
    let plan = Plan {
        inputs,
        amount,
        extra: recipients.collect(),
        // остаток сдачи меньше «пыли» уходит в комиссию целиком
        fee: if left < dust { fee + left } else { fee },
        change: if left < dust { 0 } else { left },
    };
    Ok((plan, to, change_index))
}

/// Ускорение поступающего перевода (CPFP): своя транзакция тратит его выходы на свой
/// адрес и платит комиссию за обе. Майнеру выгодно взять их вместе, когда вместе они
/// платят по `rate`. Ответ: план и адрес, на который вернутся монеты (тот же, куда пришли).
///
/// `parent` и `previous` сверены по номерам транзакций, поэтому суммы входов и выходов
/// настоящие. Подписи (они в номер не входят) сервер может раздуть, чтобы перевод
/// казался больше и ускорение платило лишнее: поэтому дороже половины поступившего оно
/// не бывает. Выход только свой, и подделка перевода сервером денег не уводит:
/// транзакция с несуществующим входом сетью просто не принимается.
pub fn child(
    parent: &Transaction,
    previous: &HashMap<Txid, Transaction>,
    places: &HashMap<Vec<u8>, (u32, u32)>,
    kind: Script,
    rate: f64,
    dust: u64,
) -> Result<(Plan, ScriptBuf), String> {
    let txid = parent.compute_txid();
    let inputs: Vec<Utxo> = parent
        .output
        .iter()
        .enumerate()
        .filter_map(|(vout, o)| {
            let (chain, index) = *places.get(o.script_pubkey.as_bytes())?;
            Some(Utxo {
                txid,
                vout: vout as u32,
                value: o.value.to_sat(),
                chain,
                index,
            })
        })
        .collect();
    let first = inputs
        .first()
        .ok_or(tr!("в этом переводе нет монет на ваши адреса"))?;
    let home = parent.output[first.vout as usize].script_pubkey.clone();
    let bad = || tr!("сервер отдал не ту транзакцию: перевод остановлен").to_string();
    let mut spent = 0u64;
    for i in &parent.input {
        let out = previous
            .get(&i.previous_output.txid)
            .filter(|p| p.compute_txid() == i.previous_output.txid)
            .and_then(|p| p.output.get(i.previous_output.vout as usize))
            .ok_or(tr!("сервер не отдал прошлую транзакцию монеты"))?;
        spent = spent.checked_add(out.value.to_sat()).ok_or_else(bad)?;
    }
    let paid = parent
        .output
        .iter()
        .try_fold(0u64, |sum, o| sum.checked_add(o.value.to_sat()))
        .ok_or_else(bad)?;
    let parent_fee = spent.checked_sub(paid).ok_or_else(bad)?;
    let parent_vsize = parent.vsize() as u64;
    // больше стандартного предела узлы транзакцию не передают: значит, её раздули
    if parent_vsize > 100_000 {
        return Err(bad());
    }
    if parent_fee as f64 >= parent_vsize as f64 * rate {
        return Err(
            tr!("перевод и так платит по ставке следующего блока: ускорять незачем").into(),
        );
    }
    let own_vsize = fee_for(inputs.len(), kind, &[&home], 1.0);
    let package = ((parent_vsize + own_vsize) as f64 * rate).ceil() as u64;
    let fee = package
        .saturating_sub(parent_fee)
        .max((own_vsize as f64 * rate).ceil() as u64);
    let total: u64 = inputs.iter().map(|u| u.value).sum();
    if fee.saturating_mul(2) > total {
        return Err(
            tr!("ускорение стоило бы больше половины поступившего: лучше подождать").into(),
        );
    }
    let amount = total - fee;
    if amount < dust {
        return Err(tr!("монет не хватает на комиссию ускорения").into());
    }
    let plan = Plan {
        inputs,
        amount,
        extra: vec![],
        fee,
        change: 0,
    };
    Ok((plan, home))
}

/// Подписанный в другом кошельке перевод: PSBT в base64 (с подписями или уже собранный)
/// либо готовая транзакция в hex.
pub fn signed(text: &str, kind: Script) -> Result<Transaction, String> {
    let text: String = text.split_whitespace().collect();
    if let Ok(psbt) = Psbt::from_str(&text) {
        let done = psbt
            .inputs
            .iter()
            .all(|i| i.final_script_witness.is_some() || i.final_script_sig.is_some());
        return if done {
            // комиссию проверять незачем: перевод сверяется с собранным здесь
            Ok(psbt.extract_tx_unchecked_fee_rate())
        } else {
            finalize(psbt, kind)
        };
    }
    let raw = data_encoding::HEXLOWER_PERMISSIVE
        .decode(text.as_bytes())
        .map_err(|_| tr!("не похоже на подписанный перевод: нужен PSBT или транзакция в hex"))?;
    bitcoin::consensus::deserialize(&raw).map_err(|_| {
        tr!("не похоже на подписанный перевод: нужен PSBT или транзакция в hex").into()
    })
}

/// Тот же перевод: те же монеты в том же порядке и те же получатели с суммами. Подписи
/// и номер транзакции (у старых адресов он меняется с подписью) не сравниваются.
pub fn same_transfer(signed: &Transaction, built: &Transaction) -> bool {
    signed.output == built.output
        && signed.input.len() == built.input.len()
        && signed
            .input
            .iter()
            .zip(&built.input)
            .all(|(a, b)| a.previous_output == b.previous_output && a.sequence == b.sequence)
        && signed.lock_time == built.lock_time
        && signed.version == built.version
}

/// Выход с пометкой обмена: данные без монет.
pub fn memo_output(text: &str) -> Result<(ScriptBuf, u64), String> {
    let push = bitcoin::script::PushBytesBuf::try_from(text.as_bytes().to_vec())
        .map_err(|_| tr!("пометка обмена слишком длинная").to_string())?;
    if text.len() > keywarden_core::swap::MAX_MEMO {
        return Err(tr!("пометка обмена слишком длинная").into());
    }
    Ok((ScriptBuf::new_op_return(push), 0))
}

/// Имя монеты в настройках и в выборе: транзакция и номер выхода.
pub fn coin_id(u: &Utxo) -> String {
    format!("{}:{}", u.txid, u.vout)
}

/// Из каких монет собирать перевод. Замороженные не тратятся никогда; если человек выбрал
/// монеты сам, берутся только они.
pub fn spendable(
    utxos: &[Utxo],
    frozen: &[String],
    picked: &std::collections::BTreeSet<String>,
) -> Vec<Utxo> {
    utxos
        .iter()
        .filter(|u| {
            let id = coin_id(u);
            !frozen.contains(&id) && (picked.is_empty() || picked.contains(&id))
        })
        .cloned()
        .collect()
}

/// Сколько разных адресов тратит перевод: больше одного значит, что блокчейн свяжет их
/// между собой навсегда.
pub fn linked(inputs: &[Utxo]) -> usize {
    inputs
        .iter()
        .map(|u| (u.chain, u.index))
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

/// Своя цена байта из поля. Ниже 1 сеть перевод не разнесёт; выше обычной в 50 раз это
/// почти наверняка опечатка, и она стоила бы денег.
pub fn own_rate(text: &str, next_block: f64) -> Result<f64, String> {
    let rate: f64 = text
        .trim()
        .replace(',', ".")
        .parse()
        .map_err(|_| tr!("укажите свою цену байта числом"))?;
    if !rate.is_finite() || rate < 1.0 {
        return Err(tr!("цена байта не меньше 1").into());
    }
    if rate > next_block.max(1.0) * 50.0 {
        return Err(tr!("цена байта в 50 раз выше обычной: проверьте число").into());
    }
    Ok(rate)
}

#[cfg(test)]
mod tests {
    use super::{Keys, Plan, Utxo, build, finalize, parse_amount, plan, recipient};
    use bitcoin::hashes::Hash as _;
    use bitcoin::{Amount, ScriptBuf, Transaction, TxOut, Txid};
    use keywarden_core::wallet_derive::{Coin, Script};
    use std::collections::HashMap;

    // BIP84, фраза «abandon ... about», счёт m/84'/0'/0'
    const XPUB: &str = "xpub6CatWdiZiodmUeTDp8LT5or8nmbKNcuyvz7WyksVFkKB4RHwCD3XyuvPEbvqAQY3rAPshWcMLoP2fMFMKHPJ4ZeZXYVUhLv1VMrjPC7PW6V";

    fn keys() -> Keys {
        Keys::new(XPUB, "73c5da0a", "84'/0'/0'", Script::Segwit, false).unwrap()
    }

    fn coin(n: u8, value: u64) -> Utxo {
        Utxo {
            txid: Txid::from_byte_array([n; 32]),
            vout: 0,
            value,
            chain: 0,
            index: u32::from(n),
        }
    }

    fn to() -> ScriptBuf {
        recipient(
            "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq",
            Coin::Btc,
            false,
        )
        .unwrap()
    }

    #[test]
    fn amounts_are_exact() {
        assert_eq!(parse_amount("0.0015"), Ok(150_000));
        assert_eq!(parse_amount("1"), Ok(100_000_000));
        assert_eq!(parse_amount(" 0,00000001 "), Ok(1));
        assert_eq!(parse_amount(".5"), Ok(50_000_000));
        for bad in ["", ".", "1.123456789", "-1", "1e3", "abc", "22000000"] {
            assert!(parse_amount(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn recipient_must_be_from_the_same_network() {
        assert!(
            recipient(
                "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq",
                Coin::Btc,
                false
            )
            .is_ok()
        );
        assert!(
            recipient(
                "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq",
                Coin::Btc,
                true
            )
            .is_err()
        );
        assert!(
            recipient(
                "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx",
                Coin::Btc,
                true
            )
            .is_ok()
        );
        // у Litecoin свои адреса, чужие не проходят
        assert!(
            recipient(
                "ltc1qcr8te4kr609gcawutmrza0j4xv80jy8zqplrmf",
                Coin::Ltc,
                false
            )
            .is_ok()
                || recipient("LajyQBeZaBA1NkZDeY8YT5RYYVRkXMvb2T", Coin::Ltc, false).is_ok()
        );
        assert!(
            recipient(
                "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq",
                Coin::Ltc,
                false
            )
            .is_err()
        );
        // опечатка в адресе ловится контрольной суммой
        assert!(
            recipient(
                "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdx",
                Coin::Btc,
                false
            )
            .is_err()
        );
    }

    #[test]
    fn plan_takes_few_large_coins_and_returns_change() {
        let k = keys();
        let change = k.script(1, 0).unwrap();
        let coins = [coin(1, 10_000), coin(2, 500_000), coin(3, 30_000)];
        let p = plan(
            &coins,
            Script::Segwit,
            &to(),
            &change,
            Some(100_000),
            2.0,
            546,
        )
        .unwrap();
        assert_eq!(p.inputs.len(), 1);
        assert_eq!(p.inputs[0].value, 500_000);
        // один вход и два выхода P2WPKH: 141 вбайт
        assert_eq!(p.fee, 282);
        assert_eq!(p.amount + p.fee + p.change, 500_000);
    }

    #[test]
    fn dust_change_goes_to_the_fee() {
        let change = keys().script(1, 0).unwrap();
        let p = plan(
            &[coin(1, 100_500)],
            Script::Segwit,
            &to(),
            &change,
            Some(100_000),
            1.0,
            546,
        )
        .unwrap();
        assert_eq!((p.change, p.fee), (0, 500));
    }

    #[test]
    fn send_all_leaves_nothing_behind() {
        let change = keys().script(1, 0).unwrap();
        let coins = [coin(1, 60_000), coin(2, 40_000)];
        let p = plan(&coins, Script::Segwit, &to(), &change, None, 1.0, 546).unwrap();
        assert_eq!(p.inputs.len(), 2);
        assert_eq!((p.change, p.amount + p.fee), (0, 100_000));
    }

    #[test]
    fn not_enough_money_is_an_error() {
        let change = keys().script(1, 0).unwrap();
        assert!(
            plan(
                &[coin(1, 1_000)],
                Script::Segwit,
                &to(),
                &change,
                Some(1_000),
                1.0,
                546
            )
            .is_err()
        );
        assert!(plan(&[], Script::Segwit, &to(), &change, None, 1.0, 546).is_err());
        assert!(
            plan(
                &[coin(1, 9_000)],
                Script::Segwit,
                &to(),
                &change,
                Some(100),
                1.0,
                546
            )
            .is_err()
        );
    }

    /// Прошлая транзакция, которая платит на адрес кошелька 0/`index`.
    fn funding(k: &Keys, index: u32, value: u64) -> Transaction {
        Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![],
            output: vec![TxOut {
                value: Amount::from_sat(value),
                script_pubkey: k.script(0, index).unwrap(),
            }],
        }
    }

    #[test]
    fn psbt_carries_what_the_signer_needs() {
        let k = keys();
        let prev = funding(&k, 3, 500_000);
        let utxo = Utxo {
            txid: prev.compute_txid(),
            vout: 0,
            value: 500_000,
            chain: 0,
            index: 3,
        };
        let p = Plan {
            inputs: vec![utxo.clone()],
            amount: 100_000,
            extra: vec![],
            fee: 300,
            change: 399_700,
        };
        let previous = HashMap::from([(utxo.txid, prev)]);
        let psbt = build(&p, &k, to(), 7, &previous).unwrap();
        assert_eq!(psbt.unsigned_tx.output.len(), 2);
        let (_, (fp, path)) = psbt.inputs[0].bip32_derivation.iter().next().unwrap();
        assert_eq!(fp.to_string(), "73c5da0a");
        assert_eq!(path.to_string(), "84'/0'/0'/0/3");
        assert!(psbt.inputs[0].witness_utxo.is_some() && psbt.inputs[0].non_witness_utxo.is_some());
        let (_, (_, change)) = psbt.outputs[1].bip32_derivation.iter().next().unwrap();
        assert_eq!(change.to_string(), "84'/0'/0'/1/7");
        assert_eq!(psbt.fee().unwrap(), Amount::from_sat(300));
        // без подписи транзакция не собирается
        assert!(finalize(psbt, Script::Segwit).is_err());

        // второй получатель: сдача сдвигается на третий выход, и пометка идёт за ней
        let many = Plan {
            extra: vec![(k.script(0, 9).unwrap(), 50_000)],
            change: 349_700,
            ..p
        };
        let psbt = build(&many, &k, to(), 7, &previous).unwrap();
        assert_eq!(psbt.unsigned_tx.output[2].value, Amount::from_sat(349_700));
        assert!(
            psbt.outputs[1].bip32_derivation.is_empty(),
            "второй получатель не наш"
        );
        let (_, (_, change)) = psbt.outputs[2].bip32_derivation.iter().next().unwrap();
        assert_eq!(change.to_string(), "84'/0'/0'/1/7");
    }

    #[test]
    fn a_lying_server_cannot_swap_the_previous_transaction() {
        let k = keys();
        let prev = funding(&k, 3, 500_000);
        let utxo = Utxo {
            txid: prev.compute_txid(),
            vout: 0,
            value: 500_000,
            chain: 0,
            index: 3,
        };
        let p = Plan {
            inputs: vec![utxo.clone()],
            amount: 100_000,
            extra: vec![],
            fee: 300,
            change: 399_700,
        };
        // сервер отдал другую транзакцию под тем же номером
        let fake = HashMap::from([(utxo.txid, funding(&k, 3, 900_000))]);
        assert!(build(&p, &k, to(), 0, &fake).is_err());
        // и монету с чужого адреса
        let foreign = funding(&k, 4, 500_000);
        let wrong = Utxo {
            txid: foreign.compute_txid(),
            ..utxo
        };
        let p = Plan {
            inputs: vec![wrong.clone()],
            ..p
        };
        assert!(build(&p, &k, to(), 0, &HashMap::from([(wrong.txid, foreign)])).is_err());
    }

    #[test]
    fn several_recipients_share_one_transaction() {
        use super::plan_many;
        let change = keys().script(1, 0).unwrap();
        let other = keys().script(0, 9).unwrap();
        let coins = [coin(1, 100_000), coin(2, 60_000)];
        let extra = vec![(other.clone(), 30_000)];
        let p = plan_many(
            &coins,
            Script::Segwit,
            &to(),
            &extra,
            &change,
            Some(50_000),
            1.0,
            546,
        )
        .unwrap();
        assert_eq!(p.inputs.len(), 1);
        assert_eq!(p.amount + 30_000 + p.fee + p.change, 100_000);
        // отправить всё: первому получателю остаток после остальных и комиссии
        let all = plan_many(
            &coins,
            Script::Segwit,
            &to(),
            &extra,
            &change,
            None,
            1.0,
            546,
        )
        .unwrap();
        assert_eq!(all.amount + 30_000 + all.fee, 160_000);
        // получатель с «пылью» не проходит
        let dusty = vec![(other, 100)];
        assert!(
            plan_many(
                &coins,
                Script::Segwit,
                &to(),
                &dusty,
                &change,
                Some(50_000),
                1.0,
                546
            )
            .is_err()
        );
    }

    #[test]
    fn stuck_transfer_is_replaced_from_its_own_change() {
        use super::replacement;
        let k = keys();
        let prev = funding(&k, 3, 500_000);
        let utxo = Utxo {
            txid: prev.compute_txid(),
            vout: 0,
            value: 500_000,
            chain: 0,
            index: 3,
        };
        let p = Plan {
            inputs: vec![utxo.clone()],
            amount: 100_000,
            extra: vec![],
            fee: 300,
            change: 399_700,
        };
        let previous = HashMap::from([(utxo.txid, prev)]);
        let stuck = build(&p, &k, to(), 7, &previous).unwrap().unsigned_tx;
        let places = HashMap::from([
            (k.script(0, 3).unwrap().to_bytes(), (0, 3)),
            (k.script(1, 7).unwrap().to_bytes(), (1, 7)),
        ]);
        // ускорение: получатель и сумма те же, прибавка из сдачи, адрес сдачи прежний
        let (fast, to_script, change_index) =
            replacement(&stuck, &previous, &places, 20.0, None, 546, true).unwrap();
        assert_eq!((to_script, change_index), (to(), 7));
        assert_eq!(fast.amount, 100_000);
        assert!(fast.fee > 300 + stuck.vsize() as u64);
        assert_eq!(fast.amount + fast.fee + fast.change, 500_000);
        assert_eq!(fast.inputs, vec![utxo]);
        // ставка ниже прежней всё равно даёт прибавку, иначе сеть замену не примет
        let (slow, ..) = replacement(&stuck, &previous, &places, 0.1, None, 546, true).unwrap();
        assert_eq!(slow.fee, 300 + stuck.vsize() as u64);
        // отмена: всё, кроме комиссии, возвращается на свой адрес
        let home = k.script(1, 7).unwrap();
        let (back, to_script, _) = replacement(
            &stuck,
            &previous,
            &places,
            20.0,
            Some(home.clone()),
            546,
            true,
        )
        .unwrap();
        assert_eq!(to_script, home);
        assert_eq!((back.amount + back.fee, back.change), (500_000, 0));
        // сдачи не хватает на такую комиссию
        assert!(replacement(&stuck, &previous, &places, 5000.0, None, 546, true).is_err());
        // чужая монета во входах: не наш перевод
        let foreign = HashMap::from([(k.script(1, 7).unwrap().to_bytes(), (1, 7))]);
        assert!(replacement(&stuck, &previous, &foreign, 20.0, None, 546, true).is_err());
        // перевод не из этого кошелька: ускорить нельзя, а отмена платит только по ставке,
        // не веря прежней комиссии, которую посчитал бы по выходам от сервера
        assert!(replacement(&stuck, &previous, &places, 20.0, None, 546, false).is_err());
        let (back, ..) = replacement(
            &stuck,
            &previous,
            &places,
            2.0,
            Some(home.clone()),
            546,
            false,
        )
        .unwrap();
        assert_eq!(back.fee, (stuck.vsize() as f64 * 2.0).ceil() as u64);
    }

    #[test]
    fn signed_elsewhere_is_accepted_only_for_the_same_transfer() {
        use super::{same_transfer, signed};
        let k = keys();
        let prev = funding(&k, 3, 500_000);
        let utxo = Utxo {
            txid: prev.compute_txid(),
            vout: 0,
            value: 500_000,
            chain: 0,
            index: 3,
        };
        let p = Plan {
            inputs: vec![utxo.clone()],
            amount: 100_000,
            extra: vec![],
            fee: 300,
            change: 399_700,
        };
        let previous = HashMap::from([(utxo.txid, prev)]);
        let psbt = build(&p, &k, to(), 7, &previous).unwrap();
        let built = psbt.unsigned_tx.clone();
        // без подписей собрать нельзя
        assert!(signed(&psbt.to_string(), Script::Segwit).is_err());
        // готовая транзакция в hex принимается, переносы строк не мешают
        let hex = bitcoin::consensus::encode::serialize_hex(&built);
        let back = signed(&format!("{}\n{}", &hex[..20], &hex[20..]), Script::Segwit).unwrap();
        assert!(same_transfer(&back, &built));
        // получатель подменён: не тот перевод
        let mut other = built.clone();
        other.output[0].script_pubkey = k.script(0, 9).unwrap();
        assert!(!same_transfer(&other, &built));
        assert!(signed("не перевод", Script::Segwit).is_err());
    }

    #[test]
    fn watched_zpub_without_origin_gets_its_own_fingerprint() {
        let zpub = "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs";
        let k = Keys::new(zpub, "", "", Script::Segwit, false).unwrap();
        assert_eq!(k.fingerprint, k.xpub.fingerprint());
        let (_, path) = k.key(0, 5).unwrap();
        assert_eq!(path.to_string(), "0/5");
        // первый адрес приёма совпадает с тем, что считает ядро по тому же zpub
        let core = keywarden_core::wallet_derive::parse_xpub(zpub).unwrap();
        let want = core
            .address_on(Coin::Btc, Script::Segwit, 0, 0, false)
            .unwrap();
        let got =
            bitcoin::Address::from_script(&k.script(0, 0).unwrap(), bitcoin::Network::Bitcoin)
                .unwrap()
                .to_string();
        assert_eq!(got, want);
        // с происхождением путь полный, от корня
        let k = Keys::new(zpub, "73c5da0a", "84'/0'/0'", Script::Segwit, false).unwrap();
        assert_eq!(k.key(1, 2).unwrap().1.to_string(), "84'/0'/0'/1/2");
    }

    #[test]
    fn incoming_transfer_is_sped_up_by_its_child() {
        use super::child;
        use bitcoin::absolute::LockTime;
        use bitcoin::transaction::Version;
        use bitcoin::{OutPoint, Sequence, TxIn, Witness};
        let k = keys();
        // чужой кошелёк платит нам 200 000 из своих 300 000 и даёт 100 сат комиссии
        let theirs = funding(&k, 90, 300_000);
        let parent = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![TxIn {
                previous_output: OutPoint {
                    txid: theirs.compute_txid(),
                    vout: 0,
                },
                script_sig: ScriptBuf::new(),
                sequence: Sequence::ENABLE_RBF_NO_LOCKTIME,
                witness: Witness::new(),
            }],
            output: vec![
                TxOut {
                    value: Amount::from_sat(200_000),
                    script_pubkey: k.script(0, 4).unwrap(),
                },
                TxOut {
                    value: Amount::from_sat(99_900),
                    script_pubkey: to(),
                },
            ],
        };
        let previous = HashMap::from([(theirs.compute_txid(), theirs.clone())]);
        let places = HashMap::from([(k.script(0, 4).unwrap().to_bytes(), (0, 4))]);
        let (plan, home) = child(&parent, &previous, &places, Script::Segwit, 10.0, 546).unwrap();
        // тратится только свой выход, и монеты возвращаются туда же
        assert_eq!(home, k.script(0, 4).unwrap());
        assert_eq!((plan.inputs.len(), plan.inputs[0].vout), (1, 0));
        assert_eq!(plan.amount + plan.fee, 200_000);
        // вместе с родителем выходит не меньше 10 сат за байт
        let own = 11 + 68 + 9 + home.len() as u64;
        assert!((100 + plan.fee) as f64 >= (parent.vsize() as u64 + own) as f64 * 10.0);
        // родитель уже платит больше ставки: ускорять незачем
        assert!(child(&parent, &previous, &places, Script::Segwit, 0.1, 546).is_err());
        // ускорение дороже половины поступившего не собирается
        assert!(child(&parent, &previous, &places, Script::Segwit, 2000.0, 546).is_err());
        // своих выходов нет
        assert!(
            child(
                &parent,
                &previous,
                &HashMap::new(),
                Script::Segwit,
                10.0,
                546
            )
            .is_err()
        );
        // прошлая транзакция подменена: суммам верить нельзя
        let mut forged = theirs.clone();
        forged.output[0].value = Amount::from_sat(900_000);
        let lying = HashMap::from([(theirs.compute_txid(), forged)]);
        assert!(child(&parent, &lying, &places, Script::Segwit, 10.0, 546).is_err());
    }

    #[test]
    fn swap_memo_rides_last_and_costs_only_its_bytes() {
        use super::{memo_output, plan_many};
        let k = keys();
        let change = k.script(1, 7).unwrap();
        let memo =
            memo_output("=:ETH.ETH:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045:35000000").unwrap();
        let prev = funding(&k, 3, 500_000);
        let utxo = Utxo {
            txid: prev.compute_txid(),
            vout: 0,
            value: 500_000,
            chain: 0,
            index: 3,
        };
        let coins = [utxo.clone()];
        let plain = plan_many(
            &coins,
            Script::Segwit,
            &to(),
            &[],
            &change,
            Some(100_000),
            1.0,
            546,
        )
        .unwrap();
        let p = plan_many(
            &coins,
            Script::Segwit,
            &to(),
            std::slice::from_ref(&memo),
            &change,
            Some(100_000),
            1.0,
            546,
        )
        .unwrap();
        // пометка не «пыль» и стоит только своего места в транзакции
        assert!(p.fee > plain.fee && p.fee < plain.fee + 100);
        assert_eq!(p.amount + p.fee + p.change, 500_000);
        let previous = HashMap::from([(utxo.txid, prev)]);
        let tx = build(&p, &k, to(), 7, &previous).unwrap().unsigned_tx;
        assert_eq!(tx.output.len(), 3);
        assert_eq!(tx.output[0].script_pubkey, to());
        assert_eq!(tx.output[1].script_pubkey, change);
        assert!(tx.output[2].script_pubkey.is_op_return() && tx.output[2].value.to_sat() == 0);
        assert!(memo_output(&"x".repeat(81)).is_err());
    }

    #[test]
    fn frozen_coins_are_never_spent_and_picked_ones_limit_the_choice() {
        use super::{Utxo, coin_id, linked, spendable};
        use bitcoin::hashes::Hash;
        let coin = |n: u8, index| Utxo {
            txid: bitcoin::Txid::from_byte_array([n; 32]),
            vout: 0,
            value: 1000 * u64::from(n),
            chain: 0,
            index,
        };
        let all = [coin(1, 0), coin(2, 0), coin(3, 5)];
        let none = std::collections::BTreeSet::new();
        let frozen = vec![coin_id(&all[2])];
        assert_eq!(spendable(&all, &frozen, &none).len(), 2);
        // выбранная вручную монета не размораживается
        let picked = [coin_id(&all[0]), coin_id(&all[2])].into_iter().collect();
        assert_eq!(spendable(&all, &frozen, &picked), vec![all[0].clone()]);
        assert_eq!(linked(&all), 2);
        assert_eq!(linked(&all[..2]), 1);
    }

    #[test]
    fn own_rate_refuses_typos() {
        use super::own_rate;
        assert_eq!(own_rate(" 2,5 ", 3.0).unwrap(), 2.5);
        assert!(own_rate("0.5", 3.0).is_err());
        assert!(own_rate("abc", 3.0).is_err());
        assert!(own_rate("151", 3.0).is_err());
        assert_eq!(own_rate("150", 3.0).unwrap(), 150.0);
        assert!(own_rate("inf", 3.0).is_err());
    }
}
