//! Подпись транзакций Bitcoin и Litecoin для приложения-кошелька.
//!
//! Кошелёк собирает PSBT и присылает его сюда; сид из демона не выходит. Тому, что кошелёк
//! говорит о транзакции, здесь не верят: получатели, суммы, сдача и комиссия считаются заново
//! из самого PSBT, и именно их видит человек в окне подтверждения.

use crate::confirm::{Decision, Prompt};
use crate::state::{Daemon, Reply, model_err};
use bitcoin::bip32::{ChildNumber, DerivationPath, Xpriv, Xpub};
use bitcoin::psbt::Psbt;
use bitcoin::secp256k1::{All, Secp256k1};
use bitcoin::{Address, Amount, CompressedPublicKey, EcdsaSighashType, Network, ScriptBuf};
use keywarden_core::ipc::{ErrorCode, Response};
use keywarden_core::model::{self, EntryKind, ModelError};
use keywarden_core::wallet_derive::{Coin, Script};
use keywarden_core::{tr, wallet, wallet_derive};

pub fn parse_network(name: &str) -> Result<Network, String> {
    match name {
        "bitcoin" => Ok(Network::Bitcoin),
        "testnet" => Ok(Network::Testnet),
        "signet" => Ok(Network::Signet),
        "regtest" => Ok(Network::Regtest),
        _ => Err(tr!("неизвестная сеть «{name}»", name = name)),
    }
}

/// Тип монеты в пути для сети семейства Bitcoin (SLIP-44); у тестовых сетей он общий.
fn slip44(coin: Coin, net: Network) -> u32 {
    match coin {
        _ if net != Network::Bitcoin => 1,
        Coin::Ltc => 2,
        Coin::Doge => 3,
        _ => 0,
    }
}

/// Как называть монету в окне подтверждения: в тестовой сети с приставкой «t».
fn unit(coin: Coin, net: Network) -> String {
    let name = match coin {
        Coin::Ltc => "LTC",
        Coin::Doge => "DOGE",
        _ => "BTC",
    };
    if net == Network::Bitcoin {
        name.into()
    } else {
        format!("t{name}")
    }
}

/// Сумма без привязки к Bitcoin: число и название монеты этой сети.
fn money(amount: Amount, unit: &str) -> String {
    format!(
        "{} {unit}",
        amount.to_string_in(bitcoin::Denomination::Bitcoin)
    )
}

pub fn master(seed: &[u8], net: Network) -> Result<Xpriv, String> {
    Xpriv::new_master(net, seed).map_err(|e| e.to_string())
}

pub struct Account {
    /// расширенный открытый ключ аккаунта; у Solana его не бывает
    pub xpub: Option<String>,
    /// первый адрес для получения
    pub address: String,
    pub fingerprint: String,
    pub path: String,
}

/// Открытое по аккаунту: из xpub кошелёк сам выводит адреса и следит за балансом.
pub fn account_key(
    seed: &[u8],
    coin: Coin,
    net: Network,
    script: &str,
    account: u32,
) -> Result<Account, String> {
    let script = match script {
        "segwit" => Script::Segwit,
        "nested" => Script::Nested,
        "legacy" => Script::Legacy,
        _ => return Err(tr!("неизвестный вид адреса «{script}»", script = script)),
    };
    let test = net != Network::Bitcoin;
    // свой тип монеты (1) в тестовой сети только у сетей с обходом адресов; у остальных
    // адреса там те же, что и в настоящей
    let own_test_path = test && matches!(coin, Coin::Btc | Coin::Ltc | Coin::Doge);
    if test && coin != Coin::Btc && !matches!(net, Network::Testnet) {
        return Err(tr!("у этой сети одна тестовая сеть: testnet").into());
    }
    let mut first = wallet_derive::default_path(coin, script, account, 0);
    if own_test_path {
        // m/84'/2'/0'/0/0 -> m/84'/1'/0'/0/0
        let mut steps: Vec<&str> = first.split('/').collect();
        steps[2] = "1'";
        first = steps.join("/");
    }
    let secp = Secp256k1::new();
    let mut root = master(seed, net)?;
    let fingerprint = root.fingerprint(&secp).to_string();
    let found = (|| {
        if coin == Coin::Sol {
            // ed25519: только усиленные шаги, открытого ключа аккаунта нет
            return Ok(Account {
                xpub: None,
                address: wallet_derive::derive(seed, coin, script, &first)?,
                fingerprint,
                path: first[2..].into(),
            });
        }
        let account_path = first.rsplitn(3, '/').nth(2).unwrap_or(&first);
        let steps: DerivationPath = account_path
            .parse()
            .map_err(|_| tr!("неверный номер аккаунта"))?;
        let key = root.derive_priv(&secp, &steps).map_err(|e| e.to_string())?;
        let xpub = Xpub::from_priv(&secp, &key);
        let address = if !own_test_path {
            wallet_derive::derive(seed, coin, script, &first)?
        } else if coin != Coin::Btc {
            wallet_derive::parse_xpub(&xpub.to_string())?.address_on(coin, script, 0, 0, true)?
        } else {
            // у Bitcoin несколько тестовых сетей со своими видами адреса (regtest)
            let zero = ChildNumber::Normal { index: 0 };
            let key = xpub
                .derive_pub(&secp, &[zero, zero])
                .map_err(|e| e.to_string())?
                .to_pub();
            match script {
                Script::Segwit => Address::p2wpkh(&key, net),
                Script::Nested => Address::p2shwpkh(&key, net),
                Script::Legacy => Address::p2pkh(key, net),
            }
            .to_string()
        };
        Ok(Account {
            xpub: Some(xpub.to_string()),
            address,
            fingerprint,
            path: account_path[2..].into(),
        })
    })();
    root.private_key.non_secure_erase();
    found
}

/// Что на самом деле делает транзакция, с точки зрения этого кошелька.
#[derive(Debug, PartialEq)]
pub struct Review {
    /// чужие выходы: адрес и сумма
    pub recipients: Vec<(String, Amount)>,
    /// возвращается на адреса этого же кошелька
    pub change: Amount,
    pub fee: Amount,
    /// уходит из кошелька: его входы минус сдача (получатели и комиссия)
    pub spend: Amount,
    /// перевод несёт пометку обмена: что и куда вернёт THORChain
    pub swap: Option<keywarden_core::swap::Memo>,
}

/// Пометка обмена из выхода с данными (OP_RETURN). Ошибка: данные есть, но это не пометка,
/// которую Keywarden может показать человеку.
fn swap_memo(script: &bitcoin::Script) -> Result<keywarden_core::swap::Memo, String> {
    use bitcoin::script::Instruction;
    let unreadable =
        || tr!("в транзакции есть данные, которые Keywarden не может показать").to_string();
    let mut parts = script.instructions();
    // OP_RETURN и ровно одна строка данных после него
    match parts.next() {
        Some(Ok(Instruction::Op(op))) if op == bitcoin::opcodes::all::OP_RETURN => {}
        _ => return Err(unreadable()),
    }
    let Some(Ok(Instruction::PushBytes(data))) = parts.next() else {
        return Err(unreadable());
    };
    if parts.next().is_some() || data.len() > keywarden_core::swap::MAX_MEMO {
        return Err(unreadable());
    }
    let text = std::str::from_utf8(data.as_bytes()).map_err(|_| unreadable())?;
    keywarden_core::swap::Memo::parse(text).map_err(|_| unreadable())
}

/// Стандартный путь адреса: вид/монета/аккаунт усиленные, затем приём или сдача и номер.
fn standard(steps: &[ChildNumber], net: Network, coin: Coin) -> bool {
    let hard = |c: &ChildNumber, ok: &dyn Fn(u32) -> bool| matches!(c, ChildNumber::Hardened { index } if ok(*index));
    steps.len() == 5
        && hard(&steps[0], &|i| [44, 49, 84].contains(&i))
        && hard(&steps[1], &|i| i == slip44(coin, net))
        && hard(&steps[2], &|_| true)
        && matches!(steps[3], ChildNumber::Normal { index: 0 | 1 })
        // дальше миллиона адресов ни один кошелёк не ищет: сдача туда пропала бы из виду
        && matches!(steps[4], ChildNumber::Normal { index } if index < 1_000_000)
}

/// Ключ по этому пути действительно наш и платит на этот скрипт.
fn owns(
    secp: &Secp256k1<All>,
    master: &Xpriv,
    net: Network,
    key: &bitcoin::secp256k1::PublicKey,
    path: &DerivationPath,
    script: &ScriptBuf,
) -> bool {
    let Ok(derived) = master.derive_priv(secp, path) else {
        return false;
    };
    let public = derived.to_priv().public_key(secp);
    if public.inner != *key {
        return false;
    }
    let compressed = CompressedPublicKey(public.inner);
    [
        Address::p2wpkh(&compressed, net).script_pubkey(),
        Address::p2shwpkh(&compressed, net).script_pubkey(),
        Address::p2pkh(public, net).script_pubkey(),
    ]
    .contains(script)
}

#[cfg(test)]
pub fn review(psbt: &Psbt, master: &Xpriv, net: Network) -> Result<Review, String> {
    review_coin(psbt, master, net, Coin::Btc)
}

/// То же для сети семейства Bitcoin: у Litecoin свой тип монеты в путях и своя запись адресов.
pub fn review_coin(
    psbt: &Psbt,
    master: &Xpriv,
    net: Network,
    coin: Coin,
) -> Result<Review, String> {
    let secp = Secp256k1::new();
    let fingerprint = master.fingerprint(&secp);
    let tx = &psbt.unsigned_tx;
    let too_big = || tr!("сумма в транзакции больше, чем существует биткоинов").to_string();
    let mut total_in = Amount::ZERO;
    let mut ours_in = Amount::ZERO;
    // аккаунты, с которых транзакция тратит: сдачей считается только возврат на них же
    let mut accounts: Vec<&[ChildNumber]> = Vec::new();

    for (input, txin) in psbt.inputs.iter().zip(&tx.input) {
        if input.tap_internal_key.is_some() || !input.tap_key_origins.is_empty() {
            return Err(tr!("адреса Taproot пока не поддерживаются").into());
        }
        // подпись не на всю транзакцию позволила бы потом подменить получателей
        if let Some(t) = input.sighash_type
            && t.ecdsa_hash_ty() != Ok(EcdsaSighashType::All)
        {
            return Err(tr!("транзакция просит подпись, которая не закрепляет получателей").into());
        }
        let prev = txin.previous_output;
        let utxo = match (&input.non_witness_utxo, &input.witness_utxo) {
            (Some(tx), witness) => {
                // сумму входа берём только из той транзакции, которую он на самом деле тратит
                let out = tx
                    .output
                    .get(prev.vout as usize)
                    .filter(|_| tx.compute_txid() == prev.txid)
                    .ok_or(tr!("данные о входе не совпадают с транзакцией"))?;
                if witness.as_ref().is_some_and(|w| w != out) {
                    return Err(tr!("данные о входе не совпадают с транзакцией").into());
                }
                out
            }
            // одной witness_utxo верить нельзя: у legacy-входа подпись не закрепляет сумму,
            // и комиссия могла бы оказаться любой
            (None, _) => return Err(tr!("в транзакции нет данных о входе").into()),
        };
        total_in = total_in.checked_add(utxo.value).ok_or_else(too_big)?;
        let mut mine = false;
        for (key, (f, path)) in &input.bip32_derivation {
            if *f != fingerprint {
                continue;
            }
            let steps: &[ChildNumber] = path.as_ref();
            if !standard(steps, net, coin) {
                return Err(tr!("вход с нестандартным путём или из другой сети").into());
            }
            if !owns(&secp, master, net, key, path, &utxo.script_pubkey) {
                return Err(tr!("вход не принадлежит этому кошельку").into());
            }
            accounts.push(&steps[..3]);
            mine = true;
        }
        if mine {
            ours_in = ours_in.checked_add(utxo.value).ok_or_else(too_big)?;
        }
    }
    if accounts.is_empty() {
        return Err(tr!("в транзакции нет входов этого кошелька").into());
    }

    let mut total_out = Amount::ZERO;
    let mut change = Amount::ZERO;
    let mut recipients = Vec::new();
    let mut swap = None;
    for (out, meta) in tx.output.iter().zip(&psbt.outputs) {
        total_out = total_out.checked_add(out.value).ok_or_else(too_big)?;
        // выход с данными монет не несёт: в нём может быть только пометка обмена, одна
        if out.script_pubkey.is_op_return() {
            if out.value != Amount::ZERO || swap.is_some() {
                return Err(
                    tr!("в транзакции есть данные, которые Keywarden не может показать").into(),
                );
            }
            swap = Some(swap_memo(&out.script_pubkey)?);
            continue;
        }
        let ours = meta.bip32_derivation.iter().any(|(key, (f, path))| {
            let steps: &[ChildNumber] = path.as_ref();
            *f == fingerprint
                && standard(steps, net, coin)
                && accounts.contains(&&steps[..3])
                && owns(&secp, master, net, key, path, &out.script_pubkey)
        });
        if ours {
            change = change.checked_add(out.value).ok_or_else(too_big)?;
        } else {
            // адрес получателя пишем так, как его пишет эта сеть
            let address = if coin == Coin::Btc {
                Address::from_script(&out.script_pubkey, net)
                    .ok()
                    .map(|a| a.to_string())
            } else {
                wallet_derive::script_address(
                    coin,
                    net != Network::Bitcoin,
                    out.script_pubkey.as_bytes(),
                )
            };
            let to = match address {
                Some(a) => a,
                None => tr!(
                    "нестандартный выход {script}",
                    script = out.script_pubkey.to_hex_string()
                ),
            };
            recipients.push((to, out.value));
        }
    }
    let fee = total_in
        .checked_sub(total_out)
        .ok_or(tr!("выходы транзакции больше входов"))?;
    // обмен это один перевод на адрес хранилища: остальные получатели сделали бы неясным,
    // что именно меняется
    if swap.is_some() && recipients.len() != 1 {
        return Err(tr!("обмен должен быть одним переводом на адрес хранилища").into());
    }
    Ok(Review {
        swap,
        recipients,
        change,
        fee,
        // в общей транзакции (несколько участников) сдача может превышать свои входы
        spend: ours_in.checked_sub(change).unwrap_or(Amount::ZERO),
    })
}

/// Текст для окна подтверждения.
pub fn describe(r: &Review, unit: &str) -> String {
    const SHOWN: usize = 3;
    if let (Some(memo), Some((vault, amount))) = (&r.swap, r.recipients.first()) {
        let name = keywarden_core::swap::asset(memo.coin);
        let ticker = name.split('.').nth(1).unwrap_or(name);
        return [
            tr!("Обмен через THORChain").to_string(),
            tr!("Отдаёте {amount}", amount = money(*amount, unit)),
            tr!(
                "Получите не меньше {amount} на {to}",
                amount = format!(
                    "{} {ticker}",
                    keywarden_core::evm::units_text(u128::from(memo.limit), 8)
                ),
                to = memo.dest
            ),
            tr!("Если курс окажется хуже, обмен не состоится и монеты вернутся за вычетом комиссий сетей").to_string(),
            tr!("Адрес хранилища {vault}: его сообщил сервер обмена, проверить его Keywarden не может", vault = vault),
            tr!("Комиссия {fee}", fee = money(r.fee, unit)),
            tr!("Всего спишется {spend}", spend = money(r.spend, unit)),
        ]
        .join("\n");
    }
    let mut lines: Vec<String> = r
        .recipients
        .iter()
        .take(SHOWN)
        .map(|(to, amount)| tr!("{amount} на {to}", amount = money(*amount, unit), to = to))
        .collect();
    if r.recipients.len() > SHOWN {
        let rest: Amount = r.recipients[SHOWN..].iter().map(|(_, a)| *a).sum();
        lines.push(tr!(
            "и ещё получателей: {n}, им {amount}",
            n = r.recipients.len() - SHOWN,
            amount = money(rest, unit)
        ));
    }
    if r.recipients.is_empty() {
        lines.push(tr!("Перевод самому себе").into());
    }
    lines.push(tr!("Комиссия {fee}", fee = money(r.fee, unit)));
    lines.push(tr!("Всего спишется {spend}", spend = money(r.spend, unit)));
    lines.join("\n")
}

/// Подписать входы этого кошелька. Вызывать только после `review` и согласия человека.
pub fn sign(psbt: &mut Psbt, master: &Xpriv) -> Result<(), String> {
    let secp = Secp256k1::new();
    // rust-bitcoin подписывает и запись с отпечатком родителя корня (00000000) и путём 0/...,
    // а `review` проверяет только записи со своим отпечатком: чужие убираем до подписи
    let ours = master.fingerprint(&secp);
    for input in &mut psbt.inputs {
        input.bip32_derivation.retain(|_, (f, _)| *f == ours);
    }
    let count = |p: &Psbt| p.inputs.iter().map(|i| i.partial_sigs.len()).sum::<usize>();
    let before = count(psbt);
    psbt.sign(master, &secp).map_err(|(_, errors)| {
        errors
            .into_iter()
            .next()
            .map(|(input, e)| tr!("вход {input} не подписан: {e}", input = input, e = e))
            .unwrap_or_default()
    })?;
    if count(psbt) == before {
        return Err(tr!("в транзакции нет входов этого кошелька").into());
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> Response {
    Response::error(ErrorCode::Invalid, message)
}

/// Откуда берётся ключ адреса: из сид-фразы он выводится по пути, а в записи с приватным
/// ключом лежит он сам (адрес у такой записи один, путь ему не нужен).
pub(crate) enum Secrets {
    Seed(zeroize::Zeroizing<Vec<u8>>),
    Key(zeroize::Zeroizing<[u8; 32]>),
}

impl Secrets {
    /// Ключ адреса. `ed25519`: сеть на этой кривой (Solana).
    pub(crate) fn key(
        &self,
        path: &str,
        ed25519: bool,
    ) -> Result<zeroize::Zeroizing<[u8; 32]>, String> {
        match self {
            Self::Seed(seed) if ed25519 => wallet_derive::ed25519_secret(seed, path),
            Self::Seed(seed) => wallet_derive::secret_key(seed, path),
            Self::Key(key) => Ok(key.clone()),
        }
    }
}

/// Ответ для наблюдения: что из записанного в полях «xpub» и «Адреса» относится к сети.
/// Строка может начинаться с названия сети («ltc: Ltub…»); xpub без названия считается
/// ключом той сети, на которую указывает его вид (у обычного xpub это Bitcoin).
pub fn watch_reply(
    xpubs: &str,
    addresses: &str,
    coin: Coin,
    test: bool,
    script: &str,
) -> Option<Response> {
    let script = match script {
        "nested" => Script::Nested,
        "legacy" => Script::Legacy,
        _ => Script::Segwit,
    };
    let named = |label: &str| label.eq_ignore_ascii_case(coin.id());
    for (label, text) in wallet::parse_addresses(xpubs) {
        let Ok((origin, bare)) = wallet_derive::split_origin(&text) else {
            continue;
        };
        let Ok(key) = wallet_derive::parse_xpub(bare) else {
            continue;
        };
        if !(named(&label) || label.is_empty() && key.coin == coin) {
            continue;
        }
        // вид адреса задан видом ключа (zpub, ypub), иначе его выбирает кошелёк
        let kind = key.script.unwrap_or(script);
        let Ok(address) = key.address_on(coin, kind, 0, 0, test) else {
            continue;
        };
        // происхождение нужно аппаратному кошельку: по нему он узнаёт свои входы в PSBT
        let (fingerprint, path) = origin.unwrap_or_default();
        return Some(Response::WalletAccount {
            xpub: Some(bare.to_string()),
            address,
            fingerprint,
            path,
            watch: Some(Box::default()),
        });
    }
    let list: Vec<String> = wallet::parse_addresses(addresses)
        .into_iter()
        .filter(|(label, a)| {
            let fits = wallet::address_networks(a);
            // 0x-адрес годится и Ethereum, и BNB: название сети перед ним выбирает одну
            if fits.contains(&coin.id()) {
                !fits.iter().any(|n| label.eq_ignore_ascii_case(n)) || named(label)
            } else {
                false
            }
        })
        .map(|(_, a)| a)
        .collect();
    let address = list.first()?.clone();
    // у сетей с обходом адресов без xpub наблюдать не за чем: счёт по адресу не восстановить
    if matches!(coin, Coin::Btc | Coin::Ltc | Coin::Doge) {
        return None;
    }
    Some(Response::WalletAccount {
        xpub: None,
        address,
        fingerprint: String::new(),
        path: String::new(),
        watch: Some(Box::new(keywarden_core::ipc::WatchOnly {
            addresses: list,
            key: false,
        })),
    })
}

impl Daemon {
    /// Сид записи-кошелька и её название. Сид живёт один запрос и затирается сам.
    pub(crate) fn wallet_seed(&self, id: &str) -> Reply<(zeroize::Zeroizing<Vec<u8>>, String)> {
        self.read(|db| {
            let entry = db
                .entry(model::parse_entry_id(id).map_err(model_err)?)
                .ok_or_else(|| model_err(ModelError::EntryNotFound))?;
            if model::kind_of(&entry) != EntryKind::CryptoWallet {
                return Err(invalid(tr!("это не запись кошелька")));
            }
            let field = |name| model::field_value(db, id, name).map_err(model_err);
            let phrase = field(wallet::SEED)?
                .filter(|p| !p.expose().trim().is_empty())
                .ok_or_else(|| invalid(tr!("в записи нет сид-фразы")))?;
            // у Electrum свои пути: по стандартным адреса вышли бы не те, что у человека
            if wallet::check_seed(phrase.expose()).format == "electrum" {
                return Err(invalid(tr!("фразы Electrum пока не поддерживаются")));
            }
            let passphrase = field(wallet::PASSPHRASE)?;
            let seed = wallet_derive::seed_bytes(
                phrase.expose(),
                passphrase.as_ref().map_or("", |p| p.expose()),
            )
            .map_err(invalid)?;
            Ok((seed, model::summary(&entry).title))
        })
    }

    /// Корневой ключ Bitcoin записи-кошелька и её название.
    fn wallet_master(&self, id: &str, net: Network) -> Reply<(Xpriv, String)> {
        let (seed, title) = self.wallet_seed(id)?;
        Ok((master(&seed, net).map_err(invalid)?, title))
    }

    pub(crate) fn wallet_account(
        &self,
        id: String,
        coin: String,
        network: String,
        script: String,
        account: u32,
    ) -> Reply<Response> {
        let net = parse_network(&network).map_err(invalid)?;
        let coin = Coin::ALL
            .into_iter()
            .find(|c| c.id() == coin)
            .ok_or_else(|| invalid(tr!("неизвестная сеть «{name}»", name = coin)))?;
        let seed = match self.wallet_seed(&id) {
            Ok((seed, _)) => seed,
            // фразы нет, но в записи может быть приватный ключ одного адреса, а если и его
            // нет, то xpub или адреса: тогда это наблюдение
            Err(no_seed) => {
                if let Ok(Some(reply)) = self.key_account(&id, coin) {
                    return Ok(reply);
                }
                return match self.watch_account(&id, coin, net != Network::Bitcoin, &script) {
                    Ok(Some(reply)) => Ok(reply),
                    _ => Err(no_seed),
                };
            }
        };
        let a = account_key(&seed, coin, net, &script, account).map_err(invalid)?;
        Ok(Response::WalletAccount {
            xpub: a.xpub,
            address: a.address,
            fingerprint: a.fingerprint,
            path: a.path,
            watch: None,
        })
    }

    /// Приватный ключ записи без сид-фразы, если он подходит сети. `None`: ключа нет.
    fn stored_key(&self, id: &str, coin: Coin) -> Reply<Option<zeroize::Zeroizing<[u8; 32]>>> {
        let text = self.read(|db| {
            let entry = db
                .entry(model::parse_entry_id(id).map_err(model_err)?)
                .ok_or_else(|| model_err(ModelError::EntryNotFound))?;
            if model::kind_of(&entry) != EntryKind::CryptoWallet {
                return Err(invalid(tr!("это не запись кошелька")));
            }
            model::field_value(db, id, wallet::PRIVATE_KEY).map_err(model_err)
        })?;
        let Some(text) = text.filter(|t| !t.expose().trim().is_empty()) else {
            return Ok(None);
        };
        // ключ одной сети не годится другой: WIF Bitcoin не подписывает переводы Solana
        if !wallet_derive::key_coins(text.expose()).contains(&coin) {
            return Err(invalid(tr!("приватный ключ этой записи не от этой сети")));
        }
        wallet_derive::private_key_bytes(text.expose(), coin)
            .map(Some)
            .map_err(invalid)
    }

    /// Чем подписывать от имени записи: сид-фразой или её приватным ключом.
    pub(crate) fn wallet_secrets(&self, id: &str, coin: Coin) -> Reply<(Secrets, String)> {
        match self.wallet_seed(id) {
            Ok((seed, title)) => Ok((Secrets::Seed(seed), title)),
            Err(no_seed) => match self.stored_key(id, coin)? {
                Some(key) => {
                    let title = self.read(|db| {
                        let entry = db
                            .entry(model::parse_entry_id(id).map_err(model_err)?)
                            .ok_or_else(|| model_err(ModelError::EntryNotFound))?;
                        Ok(model::summary(&entry).title)
                    })?;
                    Ok((Secrets::Key(key), title))
                }
                None => Err(no_seed),
            },
        }
    }

    /// Счёт записи с приватным ключом: один адрес, подписывать можно. Только сети со
    /// счетами: у Bitcoin, Litecoin и Dogecoin перевод с отдельного ключа устроен иначе.
    fn key_account(&self, id: &str, coin: Coin) -> Reply<Option<Response>> {
        if matches!(coin, Coin::Btc | Coin::Ltc | Coin::Doge) {
            return Ok(None);
        }
        let Some(key) = self.stored_key(id, coin).ok().flatten() else {
            return Ok(None);
        };
        let address = match coin {
            Coin::Sol => keywarden_core::sol::address_text(&keywarden_core::sol::address_of(&key)),
            Coin::Tron => keywarden_core::tron::address_text(
                &keywarden_core::tron::address_of(&key).map_err(invalid)?,
            ),
            _ => keywarden_core::evm::address_text(
                &keywarden_core::evm::address_of(&key).map_err(invalid)?,
            ),
        };
        Ok(Some(Response::WalletAccount {
            xpub: None,
            address: address.clone(),
            fingerprint: String::new(),
            path: String::new(),
            watch: Some(Box::new(keywarden_core::ipc::WatchOnly {
                addresses: vec![address],
                key: true,
            })),
        }))
    }

    /// Открытое по сети у записи без сид-фразы: xpub (Bitcoin, Litecoin, Dogecoin) или
    /// адреса из поля «Адреса». `None`: для этой сети в записи ничего нет.
    fn watch_account(
        &self,
        id: &str,
        coin: Coin,
        test: bool,
        script: &str,
    ) -> Reply<Option<Response>> {
        let (xpubs, addresses) = self.read(|db| {
            let entry = db
                .entry(model::parse_entry_id(id).map_err(model_err)?)
                .ok_or_else(|| model_err(ModelError::EntryNotFound))?;
            if model::kind_of(&entry) != EntryKind::CryptoWallet {
                return Err(invalid(tr!("это не запись кошелька")));
            }
            let field = |name| -> Reply<String> {
                Ok(model::field_value(db, id, name)
                    .map_err(model_err)?
                    .map(|v| v.expose().to_string())
                    .unwrap_or_default())
            };
            Ok((field(wallet::XPUB)?, field(wallet::ADDRESSES)?))
        })?;
        Ok(watch_reply(&xpubs, &addresses, coin, test, script))
    }

    pub(crate) async fn wallet_sign(
        &self,
        id: String,
        coin: String,
        network: String,
        psbt: String,
    ) -> Reply<Response> {
        let net = parse_network(&network).map_err(invalid)?;
        // остальные сети подписываются иначе: их переводы сюда не принимаются
        let coin = match coin.as_str() {
            "btc" => Coin::Btc,
            "ltc" => Coin::Ltc,
            "doge" => Coin::Doge,
            _ => return Err(invalid(tr!("отправка в этой сети пока не поддерживается"))),
        };
        if coin != Coin::Btc && !matches!(net, Network::Bitcoin | Network::Testnet) {
            return Err(invalid(tr!("у этой сети одна тестовая сеть: testnet")));
        }
        let mut psbt: Psbt = psbt
            .trim()
            .parse()
            .map_err(|_| invalid(tr!("транзакция не разобрана")))?;
        let (mut key, title) = self.wallet_master(&id, net)?;
        let reviewed = review_coin(&psbt, &key, net, coin);
        key.private_key.non_secure_erase();
        // перевод не слабее показа сид-фразы: тоже за PIN или мастер-паролем
        if self.config().wallet_spend_auth {
            self.require_elevation()?;
        }
        let reviewed = reviewed.map_err(invalid)?;
        let prompt = Prompt {
            title: if net == Network::Bitcoin {
                tr!(
                    "Отправка {coin} с кошелька «{title}»",
                    coin = coin.label(),
                    title = title
                )
            } else {
                tr!(
                    "Отправка {coin} с кошелька «{title}», сеть {network}",
                    coin = coin.label(),
                    title = title,
                    network = network
                )
            },
            text: describe(&reviewed, &unit(coin, net)),
            reason: None,
            allow_always: false,
            always_minutes: None,
            queued: 0,
        };
        let command = self.config().confirm_command;
        let decision = self.gate.ask(command, prompt, false).await;
        if decision == Decision::Deny {
            tracing::info!("кошелёк «{title}»: отправка отклонена пользователем");
            return Err(invalid(tr!("Отправка отклонена")));
        }
        // пока окно ждало ответа, базу могли закрыть: ключ читается заново
        let (mut key, _) = self.wallet_master(&id, net)?;
        let signed = sign(&mut psbt, &key);
        key.private_key.non_secure_erase();
        signed.map_err(invalid)?;
        Ok(Response::WalletSigned {
            psbt: psbt.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn swap_memo_is_shown_and_other_data_is_refused() {
        let m = wallet();
        let (base, _) = psbt(&m, "m/84'/1'/0'/1/0");
        let with = |data: &[u8]| {
            let mut p = base.clone();
            let push = bitcoin::script::PushBytesBuf::try_from(data.to_vec()).unwrap();
            p.unsigned_tx.output.push(TxOut {
                value: Amount::ZERO,
                script_pubkey: ScriptBuf::new_op_return(push),
            });
            p.outputs.push(Default::default());
            p
        };
        let memo = "=:ETH.ETH:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045:35000000";
        let r = review(&with(memo.as_bytes()), &m, NET).unwrap();
        assert_eq!(r.recipients.len(), 1);
        let text = describe(&r, "tBTC");
        assert!(
            text.contains("THORChain") && text.contains("0.35 ETH"),
            "{text}"
        );
        assert!(
            text.contains("0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045"),
            "{text}"
        );
        // обмен без нижней границы и произвольные данные не подписываются
        let open = "=:ETH.ETH:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";
        assert!(review(&with(open.as_bytes()), &m, NET).is_err());
        assert!(review(&with(b"hello"), &m, NET).is_err());
        // две пометки и пометка с монетами тоже
        let mut two = with(memo.as_bytes());
        two.unsigned_tx
            .output
            .push(two.unsigned_tx.output[2].clone());
        two.outputs.push(Default::default());
        assert!(review(&two, &m, NET).is_err());
        let mut paid = with(memo.as_bytes());
        paid.unsigned_tx.output[2].value = Amount::from_sat(1);
        assert!(review(&paid, &m, NET).is_err());
    }

    #[test]
    fn watch_only_entry_answers_from_its_public_fields() {
        use keywarden_core::ipc::Response;
        // открытый ключ первого счёта BIP-84 фразы «abandon … about»
        let zpub = "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs";
        let addresses = "bnb: 0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045\n0x9858EfFD232B4033E47d90003D41EC34EcaEda94\nTNPdqto8HiuMzoG7Vv9wyyYhWzCojLeHAF";
        let reply = |coin| super::watch_reply(zpub, addresses, coin, false, "legacy");
        // вид адреса берётся из вида ключа (zpub это SegWit), а не из запроса
        let Some(Response::WalletAccount {
            xpub,
            address,
            watch,
            ..
        }) = reply(Coin::Btc)
        else {
            panic!()
        };
        assert_eq!(address, "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu");
        assert!(xpub.is_some() && watch.is_some());
        // адрес с названием сети достаётся только ей, без названия обеим подходящим
        let list = |coin| match reply(coin) {
            Some(Response::WalletAccount { watch: Some(w), .. }) => w.addresses.clone(),
            _ => vec![],
        };
        assert_eq!(list(Coin::Bnb).len(), 2);
        assert_eq!(
            list(Coin::Eth),
            vec!["0x9858EfFD232B4033E47d90003D41EC34EcaEda94"]
        );
        assert_eq!(list(Coin::Tron).len(), 1);
        // для сети в записи ничего нет; ключ Bitcoin не подходит Litecoin
        assert!(reply(Coin::Sol).is_none());
        assert!(reply(Coin::Ltc).is_none());
    }

    use super::*;
    use bitcoin::absolute::LockTime;
    use bitcoin::bip32::Fingerprint;
    use bitcoin::sighash::SighashCache;
    use bitcoin::transaction::Version;
    use bitcoin::{OutPoint, Sequence, Transaction, TxIn, TxOut, Witness};

    const NET: Network = Network::Regtest;

    fn key(master: &Xpriv, path: &str) -> (bitcoin::PublicKey, DerivationPath, ScriptBuf) {
        let secp = Secp256k1::new();
        let path: DerivationPath = path.parse().unwrap();
        let public = master
            .derive_priv(&secp, &path)
            .unwrap()
            .to_priv()
            .public_key(&secp);
        let script = Address::p2wpkh(&CompressedPublicKey(public.inner), NET).script_pubkey();
        (public, path, script)
    }

    fn fp(master: &Xpriv) -> Fingerprint {
        master.fingerprint(&Secp256k1::new())
    }

    /// 100 000 сат со своего адреса: 60 000 чужому, 39 000 на `change_path`, 1 000 комиссия.
    fn psbt(m: &Xpriv, change_path: &str) -> (Psbt, ScriptBuf) {
        let stranger = master(&[9; 32], NET).unwrap();
        let (pk, path, script) = key(m, "m/84'/1'/0'/0/0");
        let (_, _, to) = key(&stranger, "m/84'/1'/0'/0/0");
        let (change_pk, change_path, change) = key(m, change_path);
        let prev = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![],
            output: vec![TxOut {
                value: Amount::from_sat(100_000),
                script_pubkey: script.clone(),
            }],
        };
        let tx = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![TxIn {
                previous_output: OutPoint {
                    txid: prev.compute_txid(),
                    vout: 0,
                },
                script_sig: ScriptBuf::new(),
                sequence: Sequence::ENABLE_RBF_NO_LOCKTIME,
                witness: Witness::new(),
            }],
            output: vec![
                TxOut {
                    value: Amount::from_sat(60_000),
                    script_pubkey: to,
                },
                TxOut {
                    value: Amount::from_sat(39_000),
                    script_pubkey: change,
                },
            ],
        };
        let mut p = Psbt::from_unsigned_tx(tx).unwrap();
        p.inputs[0].witness_utxo = Some(prev.output[0].clone());
        p.inputs[0].non_witness_utxo = Some(prev);
        p.inputs[0].bip32_derivation.insert(pk.inner, (fp(m), path));
        p.outputs[1]
            .bip32_derivation
            .insert(change_pk.inner, (fp(m), change_path));
        (p, script)
    }

    fn wallet() -> Xpriv {
        master(&[7; 32], NET).unwrap()
    }

    #[test]
    fn review_counts_recipients_change_and_fee() {
        let m = wallet();
        let (p, _) = psbt(&m, "m/84'/1'/0'/1/0");
        let r = review(&p, &m, NET).unwrap();
        assert_eq!(r.recipients.len(), 1);
        assert_eq!(r.recipients[0].1, Amount::from_sat(60_000));
        assert!(
            r.recipients[0].0.starts_with("bcrt1q"),
            "{}",
            r.recipients[0].0
        );
        assert_eq!(r.change, Amount::from_sat(39_000));
        assert_eq!(r.fee, Amount::from_sat(1_000));
        assert_eq!(r.spend, Amount::from_sat(61_000));
    }

    #[test]
    fn signature_is_valid_and_survives_base64() {
        let m = wallet();
        let (p, script) = psbt(&m, "m/84'/1'/0'/1/0");
        let mut p: Psbt = p.to_string().parse().unwrap();
        sign(&mut p, &m).unwrap();
        let (pk, sig) = p.inputs[0]
            .partial_sigs
            .iter()
            .next()
            .expect("подпись есть");
        let hash = SighashCache::new(&p.unsigned_tx)
            .p2wpkh_signature_hash(0, &script, Amount::from_sat(100_000), EcdsaSighashType::All)
            .unwrap();
        let msg = bitcoin::secp256k1::Message::from(hash);
        Secp256k1::new()
            .verify_ecdsa(&msg, &sig.signature, &pk.inner)
            .unwrap();
    }

    #[test]
    fn change_to_another_account_is_shown_as_a_recipient() {
        let m = wallet();
        // ключ наш, но аккаунт другой: человек туда не смотрит, значит это не сдача
        let (p, _) = psbt(&m, "m/84'/1'/7'/1/0");
        let r = review(&p, &m, NET).unwrap();
        assert_eq!(r.recipients.len(), 2);
        assert_eq!(r.change, Amount::ZERO);
        assert_eq!(r.spend, Amount::from_sat(100_000));
    }

    #[test]
    fn claimed_change_with_a_foreign_script_is_a_recipient() {
        let m = wallet();
        let (mut p, _) = psbt(&m, "m/84'/1'/0'/1/0");
        // путь и ключ наши, а деньги уходят на чужой скрипт
        p.unsigned_tx.output[1].script_pubkey = p.unsigned_tx.output[0].script_pubkey.clone();
        let r = review(&p, &m, NET).unwrap();
        assert_eq!(r.recipients.len(), 2);
        assert_eq!(r.change, Amount::ZERO);
    }

    #[test]
    fn partial_sighash_is_refused() {
        let m = wallet();
        let (mut p, _) = psbt(&m, "m/84'/1'/0'/1/0");
        p.inputs[0].sighash_type = Some(EcdsaSighashType::NonePlusAnyoneCanPay.into());
        assert!(review(&p, &m, NET).is_err());
    }

    #[test]
    fn mainnet_keys_are_not_used_under_a_test_network_label() {
        let m = wallet();
        let (mut p, _) = psbt(&m, "m/84'/1'/0'/1/0");
        let (pk, path, script) = key(&m, "m/84'/0'/0'/0/0");
        let mut prev = p.inputs[0].non_witness_utxo.take().unwrap();
        prev.output[0].script_pubkey = script;
        p.unsigned_tx.input[0].previous_output.txid = prev.compute_txid();
        p.inputs[0].witness_utxo = Some(prev.output[0].clone());
        p.inputs[0].non_witness_utxo = Some(prev);
        p.inputs[0].bip32_derivation.clear();
        p.inputs[0]
            .bip32_derivation
            .insert(pk.inner, (fp(&m), path));
        assert!(review(&p, &m, NET).is_err());
    }

    #[test]
    fn lying_about_the_input_amount_is_refused() {
        let m = wallet();
        let (mut p, _) = psbt(&m, "m/84'/1'/0'/1/0");
        p.inputs[0].witness_utxo.as_mut().unwrap().value = Amount::from_sat(61_000);
        assert!(review(&p, &m, NET).is_err());
        // и подмена самой прошлой транзакции: её номер перестаёт совпадать
        let (mut p, _) = psbt(&m, "m/84'/1'/0'/1/0");
        p.inputs[0].witness_utxo = None;
        p.inputs[0].non_witness_utxo.as_mut().unwrap().output[0].value = Amount::from_sat(61_000);
        assert!(review(&p, &m, NET).is_err());
    }

    #[test]
    fn input_without_previous_transaction_is_refused() {
        // у legacy-входа подпись сумму не закрепляет: верить одной witness_utxo нельзя
        let m = wallet();
        let (mut p, _) = psbt(&m, "m/84'/1'/0'/1/0");
        p.inputs[0].non_witness_utxo = None;
        assert!(review(&p, &m, NET).is_err());
    }

    #[test]
    fn hidden_input_under_root_parent_fingerprint_is_not_signed() {
        // запись (00000000, 0/84'/1'/0'/0/1) review не проверяет, а rust-bitcoin выводит по ней
        // наш ключ: такой вход не должен получить подпись
        let m = wallet();
        let (mut p, _) = psbt(&m, "m/84'/1'/0'/1/0");
        let (hidden_pk, _, hidden_script) = key(&m, "m/84'/1'/0'/0/1");
        let prev = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![],
            output: vec![TxOut {
                value: Amount::from_sat(1_000_000),
                script_pubkey: hidden_script,
            }],
        };
        p.unsigned_tx.input.push(TxIn {
            previous_output: OutPoint {
                txid: prev.compute_txid(),
                vout: 0,
            },
            script_sig: ScriptBuf::new(),
            sequence: Sequence::ENABLE_RBF_NO_LOCKTIME,
            witness: Witness::new(),
        });
        let mut input = bitcoin::psbt::Input {
            witness_utxo: Some(prev.output[0].clone()),
            non_witness_utxo: Some(prev),
            ..Default::default()
        };
        let disguised: DerivationPath = "m/0/84'/1'/0'/0/1".parse().unwrap();
        input
            .bip32_derivation
            .insert(hidden_pk.inner, (Fingerprint::default(), disguised));
        p.inputs.push(input);
        sign(&mut p, &m).unwrap();
        assert_eq!(p.inputs[0].partial_sigs.len(), 1);
        assert!(
            p.inputs[1].partial_sigs.is_empty(),
            "скрытый вход не подписан"
        );
    }

    #[test]
    fn foreign_transaction_is_refused() {
        let m = wallet();
        let (p, _) = psbt(&m, "m/84'/1'/0'/1/0");
        let other = master(&[8; 32], NET).unwrap();
        assert!(review(&p, &other, NET).is_err());
        let mut p = p;
        assert!(sign(&mut p, &other).is_err());
    }

    #[test]
    fn account_matches_bip84_test_vector() {
        // BIP84: фраза «abandon ... about», аккаунт m/84'/0'/0'
        let seed = keywarden_core::wallet_derive::seed_bytes(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
            "",
        )
        .unwrap();
        let a = account_key(&seed, Coin::Btc, Network::Bitcoin, "segwit", 0).unwrap();
        assert_eq!(a.path, "84'/0'/0'");
        assert_eq!(a.fingerprint, "73c5da0a");
        assert_eq!(
            a.xpub.as_deref(),
            Some(
                "xpub6CatWdiZiodmUeTDp8LT5or8nmbKNcuyvz7WyksVFkKB4RHwCD3XyuvPEbvqAQY3rAPshWcMLoP2fMFMKHPJ4ZeZXYVUhLv1VMrjPC7PW6V"
            )
        );
        assert_eq!(a.address, "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu");
        // тестовая сеть: свой тип монеты и свой вид адреса
        let t = account_key(&seed, Coin::Btc, Network::Testnet, "segwit", 0).unwrap();
        assert_eq!(t.path, "84'/1'/0'");
        assert!(t.address.starts_with("tb1q"), "{}", t.address);
        // у Ethereum адрес в тестовой сети тот же, что в настоящей
        let main = account_key(&seed, Coin::Eth, Network::Bitcoin, "segwit", 0).unwrap();
        let test = account_key(&seed, Coin::Eth, Network::Testnet, "segwit", 0).unwrap();
        assert_eq!(main.address, test.address);
        // у Litecoin свой тип монеты и свой вид адреса
        let l = account_key(&seed, Coin::Ltc, Network::Testnet, "segwit", 0).unwrap();
        assert_eq!(l.path, "84'/1'/0'");
        assert!(l.address.starts_with("tltc1q"), "{}", l.address);
        // тот же ключ, что у Bitcoin в тестовой сети: путь один и тот же
        assert_eq!(
            wallet_derive::parse_xpub(l.xpub.as_deref().unwrap())
                .unwrap()
                .address_on(Coin::Btc, Script::Segwit, 0, 0, true)
                .unwrap(),
            t.address
        );
        assert!(account_key(&seed, Coin::Ltc, Network::Regtest, "segwit", 0).is_err());
    }

    /// У каждой сети адрес из открытого ключа аккаунта совпадает с адресом из сида:
    /// кошелёк считает адреса сам и не должен разойтись с Keywarden.
    #[test]
    fn every_network_gives_a_usable_account() {
        use keywarden_core::wallet_derive::{default_path, derive, parse_xpub};
        let seed = wallet_derive::seed_bytes(
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about",
            "",
        )
        .unwrap();
        for coin in Coin::ALL {
            let a = account_key(&seed, coin, Network::Bitcoin, "segwit", 0).unwrap();
            let third = default_path(coin, Script::Segwit, 0, 2);
            match &a.xpub {
                None => assert_eq!(coin, Coin::Sol),
                Some(x) => assert_eq!(
                    parse_xpub(x)
                        .unwrap()
                        .address(coin, Script::Segwit, 0, 2)
                        .unwrap(),
                    derive(&seed, coin, Script::Segwit, &third).unwrap(),
                    "{}",
                    coin.id()
                ),
            }
            assert!(!a.address.is_empty());
        }
        let eth = account_key(&seed, Coin::Eth, Network::Bitcoin, "segwit", 0).unwrap();
        assert_eq!(
            eth.address.to_lowercase(),
            "0x9858effd232b4033e47d90003d41ec34ecaeda94"
        );
    }

    #[tokio::test]
    async fn daemon_signs_only_after_consent() {
        use keywarden_core::ipc::Request;
        use keywarden_core::model::{EntryPatch, FieldSet};
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        let dir = tempfile::tempdir().unwrap();
        let d = crate::state::tests::unlocked(dir.path()).await;
        let Response::Created { id } = d
            .handle(Request::Add {
                patch: EntryPatch {
                    kind: Some(EntryKind::CryptoWallet),
                    set: vec![
                        FieldSet::new("Title", "Основной"),
                        FieldSet::new("Seed", phrase),
                    ],
                    ..Default::default()
                },
            })
            .await
        else {
            panic!()
        };
        let m = master(&wallet_derive::seed_bytes(phrase, "").unwrap(), NET).unwrap();
        let r = d
            .handle(Request::WalletAccount {
                id: id.clone(),
                coin: "btc".into(),
                network: "regtest".into(),
                script: "segwit".into(),
                account: 0,
            })
            .await;
        let Response::WalletAccount {
            path, fingerprint, ..
        } = r
        else {
            panic!("{r:?}")
        };
        assert_eq!(
            (path.as_str(), fingerprint.as_str()),
            ("84'/1'/0'", "73c5da0a")
        );

        let (p, _) = psbt(&m, "m/84'/1'/0'/1/0");
        let answer = |code: &str| {
            let cmd = vec![
                "sh".to_string(),
                "-c".into(),
                format!("exit {code}"),
                "sh".into(),
            ];
            d.update_config(|c| {
                c.confirm_command = Some(cmd);
                true
            });
        };
        let ask = || {
            d.handle(Request::WalletSign {
                id: id.clone(),
                coin: "btc".into(),
                network: "regtest".into(),
                psbt: p.to_string(),
            })
        };
        answer("10");
        // без PIN или мастер-пароля до окна согласия дело не доходит
        let r = ask().await;
        assert!(
            matches!(
                r,
                Response::Error {
                    code: ErrorCode::NeedsAuth,
                    ..
                }
            ),
            "{r:?}"
        );
        let r = d
            .handle(Request::Elevate {
                pin: None,
                key: Some(keywarden_core::ipc::KeySpec {
                    password: Some("pw".into()),
                    ..Default::default()
                }),
            })
            .await;
        assert!(matches!(r, Response::Ok), "{r:?}");
        answer("1");
        let r = ask().await;
        assert!(matches!(r, Response::Error { .. }), "{r:?}");
        answer("10");
        let r = ask().await;
        let Response::WalletSigned { psbt: signed } = r else {
            panic!("{r:?}")
        };
        let signed: Psbt = signed.parse().unwrap();
        assert_eq!(signed.inputs[0].partial_sigs.len(), 1);
        // закрытая база не подписывает
        d.handle(Request::Lock).await;
        let r = ask().await;
        assert!(
            matches!(
                r,
                Response::Error {
                    code: ErrorCode::Locked,
                    ..
                }
            ),
            "{r:?}"
        );
    }

    /// Dogecoin: старый вид адреса (без witness), свой тип монеты в путях, адрес на «D».
    #[test]
    fn dogecoin_legacy_input_is_reviewed_and_signed() {
        let m = master(&[7; 32], Network::Bitcoin).unwrap();
        let secp = Secp256k1::new();
        let path: DerivationPath = "m/44'/3'/0'/0/0".parse().unwrap();
        let public = m
            .derive_priv(&secp, &path)
            .unwrap()
            .to_priv()
            .public_key(&secp);
        let script = ScriptBuf::new_p2pkh(&public.pubkey_hash());
        let prev = Transaction {
            version: Version::ONE,
            lock_time: LockTime::ZERO,
            input: vec![],
            output: vec![TxOut {
                // 500 DOGE
                value: Amount::from_sat(50_000_000_000),
                script_pubkey: script.clone(),
            }],
        };
        let tx = Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![TxIn {
                previous_output: OutPoint {
                    txid: prev.compute_txid(),
                    vout: 0,
                },
                script_sig: ScriptBuf::new(),
                sequence: Sequence::ENABLE_RBF_NO_LOCKTIME,
                witness: Witness::new(),
            }],
            output: vec![TxOut {
                value: Amount::from_sat(49_900_000_000),
                script_pubkey: ScriptBuf::from_bytes(
                    [&[0x76, 0xa9, 0x14][..], &[9u8; 20][..], &[0x88, 0xac][..]].concat(),
                ),
            }],
        };
        let mut p = Psbt::from_unsigned_tx(tx).unwrap();
        p.inputs[0].non_witness_utxo = Some(prev);
        p.inputs[0]
            .bip32_derivation
            .insert(public.inner, (fp(&m), path));
        let r = review_coin(&p, &m, Network::Bitcoin, Coin::Doge).unwrap();
        assert!(r.recipients[0].0.starts_with('D'), "{}", r.recipients[0].0);
        let text = describe(&r, &unit(Coin::Doge, Network::Bitcoin));
        assert!(
            text.contains("499 DOGE") && text.contains("1 DOGE"),
            "{text}"
        );
        // ключи Dogecoin под видом Bitcoin не подписываются
        assert!(review_coin(&p, &m, Network::Bitcoin, Coin::Btc).is_err());
        sign(&mut p, &m).unwrap();
        let (pk, sig) = p.inputs[0].partial_sigs.iter().next().unwrap();
        let hash = SighashCache::new(&p.unsigned_tx)
            .legacy_signature_hash(0, &script, EcdsaSighashType::All.to_u32())
            .unwrap();
        Secp256k1::new()
            .verify_ecdsa(
                &bitcoin::secp256k1::Message::from(hash),
                &sig.signature,
                &pk.inner,
            )
            .unwrap();
    }

    /// Litecoin: свой тип монеты в путях, адрес получателя в её записи, сумма в LTC.
    #[test]
    fn litecoin_is_reviewed_with_its_own_paths_and_addresses() {
        let m = master(&[7; 32], Network::Bitcoin).unwrap();
        let secp = Secp256k1::new();
        let at = |path: &str| {
            let path: DerivationPath = path.parse().unwrap();
            let public = m
                .derive_priv(&secp, &path)
                .unwrap()
                .to_priv()
                .public_key(&secp);
            let script = ScriptBuf::new_p2wpkh(&CompressedPublicKey(public.inner).wpubkey_hash());
            (public, path, script)
        };
        let build = |coin_step: &str| {
            let (pk, path, script) = at(&format!("m/84'/{coin_step}'/0'/0/0"));
            let (change_pk, change_path, change) = at(&format!("m/84'/{coin_step}'/0'/1/0"));
            let prev = Transaction {
                version: Version::TWO,
                lock_time: LockTime::ZERO,
                input: vec![],
                output: vec![TxOut {
                    value: Amount::from_sat(100_000),
                    script_pubkey: script,
                }],
            };
            let tx = Transaction {
                version: Version::TWO,
                lock_time: LockTime::ZERO,
                input: vec![TxIn {
                    previous_output: OutPoint {
                        txid: prev.compute_txid(),
                        vout: 0,
                    },
                    script_sig: ScriptBuf::new(),
                    sequence: Sequence::ENABLE_RBF_NO_LOCKTIME,
                    witness: Witness::new(),
                }],
                output: vec![
                    TxOut {
                        value: Amount::from_sat(60_000),
                        // чужой адрес: скрипт P2WPKH с произвольным хешем
                        script_pubkey: ScriptBuf::from_bytes(
                            [&[0x00, 0x14][..], &[9u8; 20][..]].concat(),
                        ),
                    },
                    TxOut {
                        value: Amount::from_sat(39_000),
                        script_pubkey: change,
                    },
                ],
            };
            let mut p = Psbt::from_unsigned_tx(tx).unwrap();
            p.inputs[0].witness_utxo = Some(prev.output[0].clone());
            p.inputs[0].non_witness_utxo = Some(prev);
            p.inputs[0]
                .bip32_derivation
                .insert(pk.inner, (fp(&m), path));
            p.outputs[1]
                .bip32_derivation
                .insert(change_pk.inner, (fp(&m), change_path));
            p
        };
        let r = review_coin(&build("2"), &m, Network::Bitcoin, Coin::Ltc).unwrap();
        assert!(
            r.recipients[0].0.starts_with("ltc1q"),
            "{}",
            r.recipients[0].0
        );
        assert_eq!(r.change, Amount::from_sat(39_000));
        let text = describe(&r, &unit(Coin::Ltc, Network::Bitcoin));
        assert!(
            text.contains("0.0006 LTC") && !text.contains("BTC"),
            "{text}"
        );
        // ключи Bitcoin под видом Litecoin и наоборот не подписываются
        assert!(review_coin(&build("0"), &m, Network::Bitcoin, Coin::Ltc).is_err());
        assert!(review_coin(&build("2"), &m, Network::Bitcoin, Coin::Btc).is_err());
        // в тестовой сети путь общий, а адрес и название монеты свои
        let t = review_coin(&build("1"), &m, Network::Testnet, Coin::Ltc).unwrap();
        assert!(
            t.recipients[0].0.starts_with("tltc1q"),
            "{}",
            t.recipients[0].0
        );
        assert_eq!(unit(Coin::Ltc, Network::Testnet), "tLTC");
    }
}
