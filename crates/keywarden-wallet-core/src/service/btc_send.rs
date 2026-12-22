//! Перевод в сетях с монетами-выходами: Bitcoin, Litecoin, Dogecoin.
//!
//! Служба собирает неподписанную транзакцию и отдаёт её Keywarden. Тот разбирает её сам,
//! показывает человеку получателя, сумму и комиссию в своём окне и только потом подписывает.
//! Ключей у службы нет: подмена адреса здесь не пройдёт мимо окна подтверждения.

use super::*;
use crate::btc::{self, Prepared};
use crate::send::{self, Keys, Plan, Utxo};
use keywarden_core::ipc::KeySpec;
use keywarden_core::secret::Secret;
use std::collections::BTreeSet;

/// Перевод, как его описало окно.
pub(super) struct Draft {
    /// получатели: адрес и сумма текстом, как их ввёл человек; первый получает «всё»
    recipients: Vec<(String, String)>,
    /// отправить первому получателю всё, что останется
    all: bool,
    /// 0 за сутки, 1 за час, 2 в следующий блок, 3 своя цена байта из `rate`
    speed: usize,
    rate: String,
    /// монеты, выбранные вручную; пусто: служба выбирает сама
    picked: BTreeSet<String>,
}

pub(super) fn draft(request: &Value) -> Result<Draft, String> {
    let recipients: Vec<(String, String)> = request["recipients"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            (
                r["to"].as_str().unwrap_or_default().trim().to_string(),
                r["amount"].as_str().unwrap_or_default().trim().to_string(),
            )
        })
        .collect();
    if recipients.is_empty() {
        return Err(tr!("Укажите адрес и сумму").to_string());
    }
    Ok(Draft {
        recipients,
        all: request["all"].as_bool().unwrap_or(false),
        speed: request["speed"].as_u64().unwrap_or(1) as usize,
        rate: request["rate"].as_str().unwrap_or_default().to_string(),
        picked: request["picked"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| id.as_str().map(str::to_string))
            .collect(),
    })
}

/// Замороженные монеты хранятся по кошельку и сети.
fn frozen_key(wallet: &str, coin: Coin, test: bool) -> String {
    format!("{wallet}:{}", chains::server_key(coin, test))
}

/// Монеты счёта для окна: какие есть, на каком адресе, какие заморожены.
fn coins_json(utxos: &[Utxo], scan: &Scan, frozen: &[String], coin: Coin, test: bool) -> Value {
    utxos
        .iter()
        .map(|u| {
            let id = send::coin_id(u);
            let address = scan
                .found
                .addresses
                .iter()
                .find(|a| a.chain == u.chain && a.index == u.index)
                .map(|a| a.address.clone());
            json!({
                "frozen": frozen.contains(&id),
                "id": id,
                "address": address,
                "change": u.chain == 1,
                "units": u.value.to_string(),
                "text": chains::amount(u128::from(u.value), coin, test),
            })
        })
        .collect()
}

impl Service {
    fn send_context(&self, coin: Coin) -> Result<(String, Config, Scan), String> {
        if !chains::many_addresses(coin) {
            return Err(tr!("перевод в этой сети собирается иначе").to_string());
        }
        let state = self.state();
        let wallet = state
            .wallet
            .clone()
            .ok_or_else(|| tr!("кошелёк не выбран").to_string())?;
        let scan = state
            .scans
            .get(&coin)
            .cloned()
            .ok_or_else(|| tr!("сначала дождитесь баланса сети").to_string())?;
        Ok((wallet, state.config.clone(), scan))
    }

    fn send_keys(&self, scan: &Scan, test: bool) -> Result<Keys, String> {
        Keys::new(
            scan.xpub.as_deref().unwrap_or_default(),
            &scan.fingerprint,
            &scan.path,
            scan.kind,
            test,
        )
    }

    pub(super) fn frozen(&self, wallet: &str, coin: Coin) -> Vec<String> {
        let state = self.state();
        state
            .config
            .frozen
            .get(&frozen_key(wallet, coin, state.config.testnet))
            .cloned()
            .unwrap_or_default()
    }

    fn prepared_json(&self, wallet: &str, coin: Coin, scan: &Scan, prepared: &Prepared) -> Value {
        let test = self.state().config.testnet;
        let frozen = self.frozen(wallet, coin);
        let free: u64 = send::spendable(&prepared.utxos, &frozen, &BTreeSet::new())
            .iter()
            .map(|u| u.value)
            .sum();
        json!({
            // цена байта: за сутки, за час, в следующий блок
            "rates": prepared.rates,
            "rates_at": chrono::Local::now().format("%H:%M").to_string(),
            "coins": coins_json(&prepared.utxos, scan, &frozen, coin, test),
            "available": chains::amount(u128::from(free), coin, test),
            "symbol": chains::symbol(coin),
            // с какой скорости начинает форма: выбор из настроек
            "speed": self.state().config.send_speed.min(2),
        })
    }

    /// Спросить у сети монеты счёта и комиссии: с этого начинается перевод.
    pub(super) fn send_prepare(&self, coin: Coin) -> Result<Value, String> {
        let (wallet, config, scan) = self.send_context(coin)?;
        let keys = self.send_keys(&scan, config.testnet)?;
        let prepared = btc::prepare(&*self.0.tor, &scan.server, &keys, &scan.found)?;
        let body = self.prepared_json(&wallet, coin, &scan, &prepared);
        self.state().prepared.insert(coin, prepared);
        Ok(body)
    }

    /// Заморозить монету или вернуть её в оборот: замороженная не тратится никогда.
    pub(super) fn toggle_frozen(&self, coin: Coin, id: &str) -> Result<Value, String> {
        let (wallet, config, scan) = self.send_context(coin)?;
        {
            let mut state = self.state();
            let key = frozen_key(&wallet, coin, config.testnet);
            let list = state.config.frozen.entry(key.clone()).or_default();
            match list.iter().position(|c| c == id) {
                Some(at) => {
                    list.remove(at);
                }
                None => list.push(id.to_string()),
            }
            if list.is_empty() {
                state.config.frozen.remove(&key);
            }
            state.config.save();
        }
        let prepared = self
            .state()
            .prepared
            .get(&coin)
            .cloned()
            .ok_or_else(|| tr!("сначала откройте перевод").to_string())?;
        Ok(self.prepared_json(&wallet, coin, &scan, &prepared))
    }

    /// Что получится из введённого: какие монеты уйдут, сколько в комиссию и в сдачу.
    fn plan(
        &self,
        coin: Coin,
        draft: &Draft,
    ) -> Result<(Plan, bitcoin::ScriptBuf, Keys, Prepared, Scan), String> {
        let (wallet, config, scan) = self.send_context(coin)?;
        let test = config.testnet;
        let prepared = self
            .state()
            .prepared
            .get(&coin)
            .cloned()
            .ok_or_else(|| tr!("сначала откройте перевод").to_string())?;
        let keys = self.send_keys(&scan, test)?;
        let (first, rest) = draft
            .recipients
            .split_first()
            .ok_or_else(|| tr!("Укажите адрес и сумму").to_string())?;
        if first.0.is_empty() || (first.1.is_empty() && !draft.all) {
            return Err(tr!("Укажите адрес и сумму").to_string());
        }
        let to = send::recipient(&first.0, coin, test)?;
        let amount = if draft.all {
            None
        } else {
            Some(send::parse_amount(&first.1)?)
        };
        let mut extra = vec![];
        for (address, text) in rest {
            let script = send::recipient(address, coin, test)?;
            let value = send::parse_amount(text)?;
            if value < send::dust(coin) {
                return Err(tr!("сумма слишком мала: сеть не передаст такой перевод").to_string());
            }
            extra.push((script, value));
        }
        let change = keys.script(1, prepared.change_index)?;
        let rate = match prepared.rates.get(draft.speed) {
            Some(rate) => *rate,
            None => send::own_rate(&draft.rate, prepared.rates[2])?,
        };
        let plan = send::plan_many(
            &send::spendable(&prepared.utxos, &self.frozen(&wallet, coin), &draft.picked),
            keys.kind,
            &to,
            &extra,
            &change,
            amount,
            rate,
            send::dust(coin),
        )?;
        Ok((plan, to, keys, prepared, scan))
    }

    /// Показать окну, во что выльется перевод, ничего не отправляя.
    pub(super) fn send_plan(&self, coin: Coin, draft: &Draft) -> Result<Value, String> {
        let (plan, ..) = self.plan(coin, draft)?;
        let test = self.state().config.testnet;
        let text = |sats: u64| chains::amount(u128::from(sats), coin, test);
        let sent: u64 = plan.amount + plan.extra.iter().map(|(_, value)| value).sum::<u64>();
        Ok(json!({
            "amount": text(plan.amount),
            "sent": text(sent),
            "fee": text(plan.fee),
            "total": text(sent + plan.fee),
            "change": if plan.change > 0 { Some(text(plan.change)) } else { None },
            "inputs": plan.inputs.len(),
            // больше одного: блокчейн навсегда свяжет эти адреса между собой
            "linked": send::linked(&plan.inputs),
        }))
    }

    pub(super) fn stage(&self, coin: Coin, text: String) {
        self.event("send", json!({"coin": coin.id(), "stage": text}));
    }

    /// Собрать перевод и отдать его Keywarden на подпись.
    pub(super) fn send_submit(&self, coin: Coin, draft: &Draft) -> Result<Value, String> {
        let (plan, to, keys, prepared, scan) = self.plan(coin, draft)?;
        self.stage(coin, tr!("Собираю перевод").to_string());
        let previous = btc::previous(&*self.0.tor, &scan.server, &plan)?;
        let psbt = send::build(&plan, &keys, to, prepared.change_index, &previous)?.to_string();
        self.send_sign(coin, psbt)
    }

    /// Попросить Keywarden подписать: он покажет своё окно с получателем, суммой и комиссией.
    fn send_sign(&self, coin: Coin, psbt: String) -> Result<Value, String> {
        let (wallet, config, _) = self.send_context(coin)?;
        self.stage(
            coin,
            tr!("Подтвердите перевод в окне Keywarden").to_string(),
        );
        let request = Request::WalletSign {
            id: wallet,
            coin: coin.id().into(),
            network: if config.testnet { "testnet" } else { "bitcoin" }.into(),
            psbt: psbt.clone(),
        };
        match (self.0.daemon)(&request) {
            Ok(Response::WalletSigned { psbt }) => self.send_broadcast(coin, &psbt),
            Ok(_) => Err(tr!("неожиданный ответ Keywarden").to_string()),
            // сначала PIN или мастер-пароль: собранный перевод ждёт
            Err(refusal) if refusal.needs_auth => {
                self.state().pending.insert(coin, psbt);
                Ok(json!({"need_auth": true, "pin": self.pin_set()}))
            }
            Err(refusal) => Err(refusal.message),
        }
    }

    /// Задан ли PIN: им подтверждают трату вместо мастер-пароля.
    pub(super) fn pin_set(&self) -> bool {
        matches!(
            (self.0.daemon)(&Request::Prefs { set: None }),
            Ok(Response::Prefs { prefs }) if prefs.pin_set
        )
    }

    /// Подтвердить трату PIN или мастер-паролем и подписать ждущий перевод.
    pub(super) fn send_auth(&self, coin: Coin, secret: Secret) -> Result<Value, String> {
        let psbt = self
            .state()
            .pending
            .get(&coin)
            .cloned()
            .ok_or_else(|| tr!("нет перевода, который ждёт подтверждения").to_string())?;
        let request = if self.pin_set() {
            Request::Elevate {
                pin: Some(secret),
                key: None,
            }
        } else {
            Request::Elevate {
                pin: None,
                key: Some(KeySpec {
                    password: Some(secret),
                    ..Default::default()
                }),
            }
        };
        // неверный PIN или пароль: перевод ждёт дальше, человек пробует ещё раз
        if let Err(refusal) = (self.0.daemon)(&request) {
            return Ok(json!({"need_auth": true, "pin": self.pin_set(), "error": refusal.message}));
        }
        self.state().pending.remove(&coin);
        match family(coin) {
            Family::Evm => self.evm_sign_payload(coin, psbt),
            Family::Acct => self.acct_sign(coin, psbt),
            Family::Coins => self.send_sign(coin, psbt),
        }
    }

    /// Обмен через THORChain: перевод на адрес хранилища с пометкой, что и куда вернуть.
    pub(super) fn send_swap(
        &self,
        coin: Coin,
        inbound: &str,
        amount: u64,
        memo: &str,
    ) -> Result<Value, String> {
        let (wallet, config, scan) = self.send_context(coin)?;
        let prepared = self
            .state()
            .prepared
            .get(&coin)
            .cloned()
            .ok_or_else(|| tr!("сначала откройте обмен").to_string())?;
        let keys = self.send_keys(&scan, config.testnet)?;
        // адрес хранилища пришёл от сервера: он должен быть хотя бы адресом этой сети
        let to = send::recipient(inbound, coin, false)?;
        let change = keys.script(1, prepared.change_index)?;
        let plan = send::plan_many(
            &send::spendable(
                &prepared.utxos,
                &self.frozen(&wallet, coin),
                &Default::default(),
            ),
            keys.kind,
            &to,
            &[send::memo_output(memo)?],
            &change,
            Some(amount),
            // обмен ограничен по времени: комиссия следующего блока
            prepared.rates[2],
            send::dust(coin),
        )?;
        let previous = btc::previous(&*self.0.tor, &scan.server, &plan)?;
        let psbt = send::build(&plan, &keys, to, prepared.change_index, &previous)?.to_string();
        self.send_sign(coin, psbt)
    }

    /// Заменить застрявший перевод: с комиссией следующего блока (`cancel`: вернуть монеты
    /// себе). Замену показывает и подписывает Keywarden, как обычный перевод.
    pub(super) fn send_replace(
        &self,
        coin: Coin,
        txid: &str,
        cancel: bool,
    ) -> Result<Value, String> {
        if !can_replace(coin) {
            return Err(tr!("в этой сети узлы замену перевода не передают").to_string());
        }
        let (_, config, scan) = self.send_context(coin)?;
        let keys = self.send_keys(&scan, config.testnet)?;
        let (net, server) = (&*self.0.tor, &scan.server);
        self.stage(coin, tr!("Собираю замену перевода").to_string());
        let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
        let id: bitcoin::Txid = txid.parse().map_err(|_| bad())?;
        let stuck = btc::transactions(net, server, vec![id])?
            .remove(&id)
            .filter(|t| t.compute_txid() == id)
            .ok_or_else(bad)?;
        let previous = btc::transactions(
            net,
            server,
            stuck.input.iter().map(|i| i.previous_output.txid).collect(),
        )?;
        let mut places = HashMap::new();
        for a in &scan.found.addresses {
            places.insert(
                keys.script(a.chain, a.index)?.to_bytes(),
                (a.chain, a.index),
            );
        }
        // отмена возвращает монеты туда, откуда они взяты: новых связей не появляется
        let home = match (cancel, stuck.input.first()) {
            (true, Some(i)) => previous
                .get(&i.previous_output.txid)
                .and_then(|p| p.output.get(i.previous_output.vout as usize))
                .map(|o| o.script_pubkey.clone()),
            _ => None,
        };
        if cancel && home.is_none() {
            return Err(bad());
        }
        let rate = btc::rates(net, server)[2];
        let (plan, to, change_index) =
            send::replacement(&stuck, &previous, &places, rate, home, send::dust(coin))?;
        let psbt = send::build(&plan, &keys, to, change_index, &previous)?.to_string();
        self.send_sign(coin, psbt)
    }

    fn send_broadcast(&self, coin: Coin, psbt: &str) -> Result<Value, String> {
        let (_, config, scan) = self.send_context(coin)?;
        let keys = self.send_keys(&scan, config.testnet)?;
        self.stage(coin, tr!("Отправляю в сеть").to_string());
        let psbt = psbt
            .parse()
            .map_err(|_| tr!("неожиданный ответ Keywarden").to_string())?;
        let tx = send::finalize(psbt, keys.kind)?;
        let txid = btc::broadcast(&*self.0.tor, &scan.server, &tx)?.to_string();
        // монеты потрачены: прежний список для следующего перевода уже не годится
        self.state().prepared.remove(&coin);
        self.refresh(Some(coin));
        Ok(json!({"txid": txid}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_reads_what_the_window_sent() {
        let d = draft(&json!({
            "recipients": [{"to": " bc1qfirst ", "amount": "0.5"}, {"to": "bc1qsecond", "amount": " 1 "}],
            "all": true,
            "speed": 3,
            "rate": "12",
            "picked": ["aa:0", 7, "bb:1"],
        }))
        .unwrap();
        assert_eq!(
            d.recipients[0],
            ("bc1qfirst".to_string(), "0.5".to_string())
        );
        assert_eq!(d.recipients[1].1, "1");
        assert!(d.all);
        assert_eq!((d.speed, d.rate.as_str()), (3, "12"));
        // чужое в списке выбранных монет пропускается
        assert_eq!(d.picked.len(), 2);
        // без получателей перевода нет; скорость по умолчанию «за час»
        assert!(draft(&json!({"recipients": []})).is_err());
        assert_eq!(
            draft(&json!({"recipients": [{"to": "x", "amount": "1"}]}))
                .unwrap()
                .speed,
            1
        );
    }

    #[test]
    fn frozen_coins_are_kept_per_wallet_and_network() {
        assert_eq!(
            frozen_key("w1", Coin::Btc, false),
            format!("w1:{}", chains::server_key(Coin::Btc, false))
        );
        assert_ne!(
            frozen_key("w1", Coin::Btc, false),
            frozen_key("w1", Coin::Btc, true)
        );
        assert_ne!(
            frozen_key("w1", Coin::Btc, false),
            frozen_key("w2", Coin::Btc, false)
        );
    }
}
