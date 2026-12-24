//! Перевод в Ethereum и BNB Smart Chain: монета сети и токены, скорость или своя цена газа,
//! замена застрявшего перевода.
//!
//! Служба собирает неподписанный перевод и отдаёт его Keywarden. Тот разбирает его сам и
//! показывает человеку получателя, сумму и комиссию в своём окне до подписи.

use super::*;
use crate::evm_send::{
    PLAIN_GAS, Ready, SPEED, TOKEN_GAS, own_gas_price, prepare, queued, replace_price,
};
use keywarden_core::evm::{self, Tx};

/// Счёт, с которого идёт перевод, и то, что сеть сообщила о нём.
#[derive(Clone)]
pub(super) struct EvmReady {
    pub(super) ready: Ready,
    pub(super) from: String,
    /// номер адреса в счёте: по нему Keywarden находит ключ
    pub(super) index: u32,
}

/// Перевод, как его описало окно.
pub(super) struct EvmDraft {
    pub(super) to: String,
    pub(super) amount: String,
    pub(super) all: bool,
    /// 0: монета сети, дальше токены по порядку из ответа сети
    pub(super) asset: usize,
    /// 0..2 по рынку, 3 своя цена газа из `rate`
    pub(super) speed: usize,
    pub(super) rate: String,
}

pub(super) fn evm_draft(request: &Value) -> EvmDraft {
    let first = &request["recipients"][0];
    EvmDraft {
        to: first["to"].as_str().unwrap_or_default().trim().to_string(),
        amount: first["amount"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string(),
        all: request["all"].as_bool().unwrap_or(false),
        asset: request["asset"].as_u64().unwrap_or(0) as usize,
        speed: request["speed"].as_u64().unwrap_or(1) as usize,
        rate: request["rate"].as_str().unwrap_or_default().to_string(),
    }
}

/// Перевод, собранный из введённого: сама транзакция и что показать в итоге.
struct Planned {
    tx: Tx,
    /// сколько и чего получит адресат, словами
    amount: String,
    fee: u128,
}

/// Обозначение монеты сети, в тестовой сети с буквой t впереди.
fn unit(coin: Coin, test: bool) -> String {
    chains::amount(0, coin, test)
        .trim_start_matches("0 ")
        .to_string()
}

/// Что получится из введённого. `gas`: точная оценка газа, если она уже есть.
fn plan(
    ready: &Ready,
    draft: &EvmDraft,
    gas: Option<u64>,
    unit: &str,
    chain_id: u64,
) -> Result<Planned, String> {
    if draft.to.is_empty() || (draft.amount.is_empty() && !draft.all) {
        return Err(tr!("Укажите адрес и сумму").to_string());
    }
    let to = evm::parse_address(&draft.to)?;
    let gas_price = match SPEED.get(draft.speed) {
        Some(percent) => ready.gas_price * percent / 100,
        None => own_gas_price(&draft.rate, ready.gas_price)?,
    };
    let short = || tr!("не хватает средств вместе с комиссией").to_string();
    let base = Tx {
        nonce: ready.nonce,
        gas_price,
        gas: PLAIN_GAS,
        to,
        value: 0,
        data: vec![],
        chain_id,
    };
    if draft.asset == 0 {
        let fee = gas_price * u128::from(PLAIN_GAS);
        let value = if draft.all {
            ready
                .balance
                .checked_sub(fee)
                .filter(|v| *v > 0)
                .ok_or_else(short)?
        } else {
            evm::parse_units(&draft.amount, 18)?
        };
        if value
            .checked_add(fee)
            .is_none_or(|total| total > ready.balance)
        {
            return Err(short());
        }
        return Ok(Planned {
            tx: Tx { value, ..base },
            amount: format!("{} {unit}", evm::units_text(value, 18)),
            fee,
        });
    }
    let (token, have) = ready.tokens.get(draft.asset - 1).ok_or_else(short)?;
    if to == evm::parse_address(token.contract)? {
        return Err(
            tr!("получатель это адрес самого токена: монеты туда уйдут безвозвратно").to_string(),
        );
    }
    let value = if draft.all {
        *have
    } else {
        evm::parse_units(&draft.amount, token.decimals)?
    };
    let gas = gas.unwrap_or(TOKEN_GAS);
    let fee = gas_price * u128::from(gas);
    if value == 0 || value > *have {
        return Err(tr!("столько этого токена на адресе нет").to_string());
    }
    // комиссия за перевод токена платится монетой сети
    if fee > ready.balance {
        return Err(tr!("не хватает {unit} на комиссию сети", unit = unit).to_string());
    }
    Ok(Planned {
        tx: Tx {
            gas,
            to: evm::parse_address(token.contract)?,
            data: Tx::token_data(&to, value),
            ..base
        },
        amount: format!(
            "{} {}",
            evm::units_text(value, token.decimals),
            token.symbol
        ),
        fee,
    })
}

impl Service {
    pub(super) fn evm_context(&self, coin: Coin) -> Result<(String, Config, Scan), String> {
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

    fn evm_chain(coin: Coin, test: bool) -> u64 {
        evm::chain_id(coin == Coin::Bnb, test)
    }

    pub(super) fn evm_ready(&self, coin: Coin) -> Result<EvmReady, String> {
        self.state()
            .evm
            .get(&coin)
            .cloned()
            .ok_or_else(|| tr!("сначала откройте перевод").to_string())
    }

    fn evm_json(&self, coin: Coin, config: &Config, evm: &EvmReady) -> Value {
        let test = config.testnet;
        let unit = unit(coin, test);
        let ready = &evm.ready;
        let mut assets = vec![json!({
            "symbol": unit,
            "text": format!("{} {unit}", evm::units_text(ready.balance, 18)),
        })];
        assets.extend(ready.tokens.iter().map(|(token, have)| {
            json!({
                "symbol": token.symbol,
                "text": format!("{} {}", evm::units_text(*have, token.decimals), token.symbol),
            })
        }));
        // цена газа на трёх скоростях, в gwei с точностью до сотых
        let step = 10_000_000u128;
        let gas_prices: Vec<String> = SPEED
            .iter()
            .map(|percent| evm::units_text(ready.gas_price * percent / 100 / step * step, 9))
            .collect();
        json!({
            "kind": "evm",
            "symbol": unit,
            "from": evm.from,
            "assets": assets,
            "gas_prices": gas_prices,
            "rates_at": chrono::Local::now().format("%H:%M").to_string(),
            "speed": config.evm_speed.min(2),
            // в очереди сети ждёт перевод с этого адреса: его можно ускорить или отменить
            "stuck": ready.mined < ready.nonce,
        })
    }

    /// Спросить у сети счёт адреса, цену газа и остатки токенов: с этого начинается перевод.
    /// `index`: номер адреса в счёте, с которого идёт перевод.
    pub(super) fn evm_prepare(&self, coin: Coin, index: u32) -> Result<Value, String> {
        let (_, config, scan) = self.evm_context(coin)?;
        let test = config.testnet;
        let from = scan
            .found
            .addresses
            .iter()
            .find(|a| a.chain == 0 && a.index == index)
            .or_else(|| scan.found.addresses.first())
            .map(|a| a.address.clone())
            .ok_or_else(|| tr!("сначала дождитесь баланса сети").to_string())?;
        let saved = config
            .tokens
            .get(&chains::server_key(coin, test))
            .cloned()
            .unwrap_or_default();
        let listed = tokens::evm_list(Self::evm_chain(coin, test), &saved);
        let ready = prepare(&*self.0.tor, &scan.server, &from, &listed)?;
        let evm = EvmReady { ready, from, index };
        let body = self.evm_json(coin, &config, &evm);
        self.state().evm.insert(coin, evm);
        Ok(body)
    }

    /// Показать окну, во что выльется перевод, ничего не отправляя.
    pub(super) fn evm_plan(&self, coin: Coin, draft: &EvmDraft) -> Result<Value, String> {
        let (_, config, _) = self.evm_context(coin)?;
        let test = config.testnet;
        let evm = self.evm_ready(coin)?;
        let unit = unit(coin, test);
        let planned = plan(&evm.ready, draft, None, &unit, Self::evm_chain(coin, test))?;
        Ok(json!({
            "sent": planned.amount,
            "fee": format!("{} {unit}", evm::units_text(planned.fee, 18)),
            // у монеты сети комиссия и сумма в одних единицах: больше 5% стоит проверить
            "fee_heavy": draft.asset == 0 && planned.fee.saturating_mul(20) > planned.tx.value,
        }))
    }

    /// Собрать перевод и отдать его Keywarden на подпись.
    pub(super) fn evm_submit(&self, coin: Coin, draft: &EvmDraft) -> Result<Value, String> {
        let (_, config, scan) = self.evm_context(coin)?;
        let test = config.testnet;
        let evm = self.evm_ready(coin)?;
        let unit = unit(coin, test);
        let chain = Self::evm_chain(coin, test);
        let planned = plan(&evm.ready, draft, None, &unit, chain)?;
        if planned.tx.data.is_empty() {
            return self.evm_sign(coin, &planned.tx);
        }
        // у перевода токена газ свой у каждого контракта: спрашиваем сеть и берём с запасом
        self.stage(coin, tr!("Собираю перевод").to_string());
        let call = json!([{
            "from": evm.from,
            "to": evm::address_text(&planned.tx.to),
            "data": format!("0x{}", data_encoding::HEXLOWER.encode(&planned.tx.data)),
        }]);
        // сеть отказалась оценивать: такой перевод она и не выполнит
        let gas = chains::rpc(
            &*self.0.tor,
            &evm.from,
            &scan.server,
            "eth_estimateGas",
            call,
        )
        .and_then(|v| crate::dex::hex_u128(&v))?;
        let exact = (gas * 125 / 100) as u64;
        let planned = plan(&evm.ready, draft, Some(exact), &unit, chain)?;
        self.evm_sign(coin, &planned.tx)
    }

    /// Попросить Keywarden подписать: он покажет своё окно с получателем, суммой и комиссией.
    pub(super) fn evm_sign(&self, coin: Coin, tx: &Tx) -> Result<Value, String> {
        let payload = data_encoding::HEXLOWER.encode(&tx.payload());
        self.evm_sign_payload(coin, payload)
    }

    pub(super) fn evm_sign_payload(&self, coin: Coin, payload: String) -> Result<Value, String> {
        let (wallet, config, _) = self.evm_context(coin)?;
        let evm = self.evm_ready(coin)?;
        self.stage(
            coin,
            tr!("Подтвердите перевод в окне Keywarden").to_string(),
        );
        let request = Request::EvmSign {
            id: wallet.clone(),
            coin: coin.id().into(),
            test: config.testnet,
            account: config.coin(&wallet, coin.id()).account,
            index: evm.index,
            tx: payload.clone(),
        };
        match (self.0.daemon)(&request) {
            Ok(Response::EvmSigned { raw }) => self.evm_broadcast(coin, &raw),
            Ok(_) => Err(tr!("неожиданный ответ Keywarden").to_string()),
            // сначала PIN или мастер-пароль: собранный перевод ждёт
            Err(refusal) if refusal.needs_auth => {
                self.state().pending.insert(coin, payload);
                Ok(json!({"need_auth": true, "pin": self.pin_set()}))
            }
            Err(refusal) => Err(refusal.message),
        }
    }

    fn evm_broadcast(&self, coin: Coin, raw: &str) -> Result<Value, String> {
        let (_, config, scan) = self.evm_context(coin)?;
        let evm = self.evm_ready(coin)?;
        self.stage(coin, tr!("Отправляю в сеть").to_string());
        let txid = match chains::rpc_once(
            &*self.0.tor,
            &evm.from,
            &scan.server,
            "eth_sendRawTransaction",
            json!([raw]),
        ) {
            Ok(v) => v.as_str().unwrap_or_default().to_string(),
            // та же подписанная транзакция уже в сети (ответ на первую отправку потерялся)
            Err(e) if e.contains("already known") => evm::signed_id(raw).ok_or(e)?,
            Err(e) => return Err(e),
        };
        {
            // запомнить номер отправленного перевода: по нему его можно будет ускорить
            let mut state = self.state();
            let key = format!("{}:{}", chains::server_key(coin, config.testnet), evm.from);
            let list = state.config.sent.entry(key).or_default();
            list.insert(0, txid.clone());
            list.truncate(10);
            state.config.save();
            // номер следующего перевода изменился: прежний ответ сети для нового уже не годится
            state.evm.remove(&coin);
        }
        self.refresh(Some(coin));
        Ok(json!({"txid": txid}))
    }

    /// Заменить первый перевод из очереди сети: тем же с ценой газа выше или, при отмене,
    /// пустым переводом самому себе. Перевод, отправленный не из этого кошелька, можно
    /// только отменить: что в нём было, кошелёк не знает.
    pub(super) fn evm_replace(&self, coin: Coin, cancel: bool) -> Result<Value, String> {
        let (_, config, scan) = self.evm_context(coin)?;
        let evm = self.evm_ready(coin)?;
        let ready = &evm.ready;
        if ready.mined >= ready.nonce {
            return Err(tr!("в очереди сети нет перевода с этого адреса").to_string());
        }
        let key = format!("{}:{}", chains::server_key(coin, config.testnet), evm.from);
        let hashes = config.sent.get(&key).cloned().unwrap_or_default();
        let chain_id = Self::evm_chain(coin, config.testnet);
        self.stage(coin, tr!("Собираю замену перевода").to_string());
        let old = queued(&*self.0.tor, &scan.server, &evm.from, &hashes, ready.mined);
        let gas_price = replace_price(old.as_ref().map(|(_, price)| *price), ready.gas_price);
        let tx = match (cancel, old) {
            (false, Some((tx, _))) => Tx {
                gas_price,
                chain_id,
                ..tx
            },
            (false, None) => {
                return Err(tr!(
                    "этот перевод отправлен не отсюда: ускорить нельзя, можно отменить"
                )
                .to_string());
            }
            (true, _) => Tx {
                nonce: ready.mined,
                gas_price,
                gas: PLAIN_GAS,
                to: evm::parse_address(&evm.from)?,
                value: 0,
                data: vec![],
                chain_id,
            },
        };
        self.evm_sign(coin, &tx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TO: &str = "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";

    fn ready(balance: u128) -> Ready {
        Ready {
            nonce: 7,
            mined: 7,
            gas_price: 10_000_000_000,
            balance,
            tokens: vec![],
        }
    }

    fn draft(amount: &str, all: bool) -> EvmDraft {
        EvmDraft {
            to: TO.into(),
            amount: amount.into(),
            all,
            asset: 0,
            speed: 0,
            rate: String::new(),
        }
    }

    #[test]
    fn coin_transfer_leaves_room_for_the_fee() {
        let one = 1_000_000_000_000_000_000u128;
        let fee = 10_000_000_000u128 * 21_000;
        let p = plan(&ready(one), &draft("0.5", false), None, "ETH", 1).unwrap();
        assert_eq!((p.tx.value, p.fee, p.tx.nonce), (one / 2, fee, 7));
        assert_eq!(p.amount, "0.5 ETH");
        // «всё»: остаток за вычетом комиссии, ни единицей больше
        let all = plan(&ready(one), &draft("", true), None, "ETH", 1).unwrap();
        assert_eq!(all.tx.value + all.fee, one);
        // ровно весь остаток суммой: на комиссию уже не хватает
        assert!(plan(&ready(one), &draft("1", false), None, "ETH", 1).is_err());
        // меньше комиссии на счёте: отправлять нечего
        assert!(plan(&ready(fee), &draft("", true), None, "ETH", 1).is_err());
    }

    #[test]
    fn mistakes_in_the_form_are_refused() {
        let one = 1_000_000_000_000_000_000u128;
        let mut bad = draft("0.1", false);
        // опечатка в адресе с контрольной суммой регистра не проходит
        bad.to = TO.replace("d8dA", "d8da");
        assert!(plan(&ready(one), &bad, None, "ETH", 1).is_err());
        assert!(plan(&ready(one), &draft("", false), None, "ETH", 1).is_err());
        // токена с таким номером на адресе нет
        let mut token = draft("1", false);
        token.asset = 3;
        assert!(plan(&ready(one), &token, None, "ETH", 1).is_err());
        // своя цена газа читается из поля; нулевая не принимается
        let mut own = draft("0.1", false);
        own.speed = 3;
        own.rate = "20".into();
        assert_eq!(
            plan(&ready(one), &own, None, "ETH", 1)
                .unwrap()
                .tx
                .gas_price,
            20_000_000_000
        );
        own.rate = "0".into();
        assert!(plan(&ready(one), &own, None, "ETH", 1).is_err());
    }

    #[test]
    fn draft_reads_the_first_recipient() {
        let d = evm_draft(&json!({
            "recipients": [{"to": " 0xabc ", "amount": " 1.5 "}],
            "all": false, "asset": 2, "speed": 3, "rate": "12",
        }));
        assert_eq!((d.to.as_str(), d.amount.as_str()), ("0xabc", "1.5"));
        assert_eq!((d.asset, d.speed, d.rate.as_str()), (2, 3, "12"));
        assert_eq!(unit(Coin::Eth, false), "ETH");
    }
}
