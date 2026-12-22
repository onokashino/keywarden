//! Мелочи вокруг кошелька: запросы на оплату, журнал и советы.

use super::*;
use crate::config::PayRequest;
use crate::journal::{self, Level};

/// Сколько последних строк журнала показывать: больше экран всё равно не вмещает разумно.
const JOURNAL_SHOWN: usize = 600;

fn requests_key(wallet: &str, coin: Coin, test: bool) -> String {
    format!("{wallet}:{}", chains::server_key(coin, test))
}

/// Запросы на оплату для окна. Статус считается по тому, что лежит на адресе сейчас;
/// ушедшее дальше уже не видно.
fn requests_json(list: &[PayRequest], found: Option<&Found>, coin: Coin, test: bool) -> Value {
    let rows: Vec<Value> = list
        .iter()
        .map(|r| {
            let got = found.and_then(|f| f.addresses.iter().find(|a| a.address == r.address));
            let (status, text) = match got {
                Some(a) if a.units >= u128::from(r.units) => ("paid", tr!("оплачен")),
                Some(a) if a.units > 0 => ("less", tr!("пришло меньше")),
                Some(a) if a.used => ("used", tr!("были поступления")),
                Some(_) => ("waiting", tr!("ждёт")),
                None => ("unknown", tr!("неизвестно")),
            };
            json!({
                "address": r.address,
                "amount": chains::amount(u128::from(r.units), coin, test),
                "when": when(r.created),
                "status": status,
                "status_text": text.to_string(),
            })
        })
        .collect();
    json!({"requests": rows})
}

/// Что известно о кошельке: из этого выводятся рекомендации.
#[derive(Default)]
struct Facts<'a> {
    tor_failed: bool,
    testnet: bool,
    /// `None`: Keywarden ещё не ответил
    spend_auth: Option<bool>,
    /// открытый кошелёк с сид-фразой: у наблюдения сверять нечего
    wallet: Option<&'a str>,
}

/// Советы по порядку важности. `sticky`: убрать нельзя, исчезнет, когда причина уйдёт.
fn advice_for(f: &Facts) -> Vec<Value> {
    let mut out = vec![];
    let mut add =
        |id: String, warn: bool, title: &str, text: &str, action: (&str, &str), sticky| {
            out.push(json!({
                "id": id,
                "warn": warn,
                "title": title,
                "text": text,
                "action": action.0,
                "action_text": action.1,
                "sticky": sticky,
            }))
        };
    if f.tor_failed {
        add(
            "tor".into(),
            true,
            tr!("Tor не работает"),
            tr!(
                "Без него кошелёк в сеть не выходит: балансы не обновятся. Проверьте подключение к интернету"
            ),
            ("settings", tr!("Настройки")),
            true,
        );
    }
    if f.testnet {
        add(
            "testnet".into(),
            true,
            tr!("Вы в Testnet"),
            tr!("Монеты здесь не настоящие. Адреса отличаются от адресов Mainnet"),
            ("mainnet", tr!("В Mainnet")),
            true,
        );
    }
    if f.spend_auth == Some(false) {
        add(
            "spend-auth".into(),
            true,
            tr!("Переводы не защищены PIN"),
            tr!(
                "Сейчас для перевода хватит нажатия в окне подтверждения. С PIN чужой человек за открытым компьютером ничего не отправит"
            ),
            ("spend_auth", tr!("Включить")),
            false,
        );
    }
    if let Some(id) = f.wallet {
        add(
            format!("backup:{id}"),
            false,
            tr!("Проверьте копию сид-фразы"),
            tr!(
                "Если компьютер и база пропадут, кошелёк вернёт только записанная фраза. Сверьте бумагу с экраном"
            ),
            ("seed", tr!("Показать фразу")),
            false,
        );
    }
    out
}

impl Service {
    fn requests_context(&self, coin: Coin) -> Result<(String, bool, Option<Found>), String> {
        let state = self.state();
        let wallet = state
            .wallet
            .clone()
            .ok_or_else(|| tr!("кошелёк не выбран").to_string())?;
        let found = state.scans.get(&coin).map(|s| s.found.clone());
        Ok((wallet, state.config.testnet, found))
    }

    /// Сохранённые запросы на оплату и что по ним пришло.
    pub(super) fn requests(&self, coin: Coin) -> Result<Value, String> {
        let (wallet, test, found) = self.requests_context(coin)?;
        let state = self.state();
        let list = state
            .config
            .requests
            .get(&requests_key(&wallet, coin, test))
            .cloned()
            .unwrap_or_default();
        Ok(requests_json(&list, found.as_ref(), coin, test))
    }

    /// Сохранить запрос на оплату. У каждого запроса свой адрес, иначе не понять, какой
    /// из них оплатили: окно после этого переходит к следующему свободному адресу.
    pub(super) fn keep_request(
        &self,
        coin: Coin,
        address: &str,
        amount: &str,
    ) -> Result<Value, String> {
        let (wallet, test, _) = self.requests_context(coin)?;
        let units = crate::send::parse_amount(amount.trim())
            .map_err(|_| tr!("Сумма не распознана").to_string())?;
        {
            let mut state = self.state();
            let list = state
                .config
                .requests
                .entry(requests_key(&wallet, coin, test))
                .or_default();
            if !list.iter().any(|r| r.address == address) {
                list.insert(
                    0,
                    PayRequest {
                        address: address.into(),
                        units,
                        created: chrono::Utc::now().timestamp(),
                    },
                );
            }
            state.config.save();
        }
        self.requests(coin)
    }

    pub(super) fn drop_request(&self, coin: Coin, address: &str) -> Result<Value, String> {
        let (wallet, test, _) = self.requests_context(coin)?;
        {
            let mut state = self.state();
            if let Some(list) = state
                .config
                .requests
                .get_mut(&requests_key(&wallet, coin, test))
            {
                list.retain(|r| r.address != address);
            }
            state.config.save();
        }
        self.requests(coin)
    }

    /// Журнал кошелька: что он делает прямо сейчас. Секретов в нём нет, адреса и номера
    /// транзакций сокращены ещё при записи.
    pub(super) fn journal(&self) -> Value {
        let lines = journal::snapshot();
        let skip = lines.len().saturating_sub(JOURNAL_SHOWN);
        let lines: Vec<Value> = lines
            .iter()
            .skip(skip)
            .map(|line| {
                json!({
                    "at": line.at,
                    "level": match line.level {
                        Level::Info => "info",
                        Level::Warn => "warn",
                        Level::Error => "error",
                    },
                    "text": line.text,
                })
            })
            .collect();
        json!({"version": journal::version(), "lines": lines})
    }

    /// Советы открытому кошельку, без тех, что человек уже убрал.
    pub(super) fn advice(&self) -> Value {
        let spend_auth = match (self.0.daemon)(&Request::Prefs { set: None }) {
            Ok(Response::Prefs { prefs }) => Some(prefs.wallet_spend_auth),
            _ => None,
        };
        let state = self.state();
        // у кошелька для наблюдения сид-фразы нет: сверять нечего
        let watch = state.last.values().any(|last| last["watch"] == true);
        let facts = Facts {
            tor_failed: matches!(self.0.tor.status(), crate::tor::Status::Failed(_)),
            testnet: state.config.testnet,
            spend_auth,
            wallet: state.wallet.as_deref().filter(|_| !watch),
        };
        let list: Vec<Value> = advice_for(&facts)
            .into_iter()
            .filter(|a| {
                a["sticky"] == true
                    || !state
                        .config
                        .dismissed
                        .iter()
                        .any(|id| a["id"] == id.as_str())
            })
            .collect();
        json!({"advice": list})
    }

    pub(super) fn dismiss_advice(&self, id: &str) -> Value {
        {
            let mut state = self.state();
            if !state.config.dismissed.iter().any(|d| d == id) {
                state.config.dismissed.push(id.into());
                state.config.save();
            }
        }
        self.advice()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chains::Address;

    fn ids(f: &Facts) -> Vec<String> {
        advice_for(f)
            .iter()
            .map(|a| a["id"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn a_tidy_wallet_gets_no_advice() {
        let tidy = Facts {
            spend_auth: Some(true),
            ..Default::default()
        };
        assert!(ids(&tidy).is_empty());
        // Keywarden ещё не ответил: про PIN не пугаем
        assert!(ids(&Facts::default()).is_empty());
    }

    #[test]
    fn advice_follows_the_state() {
        let f = Facts {
            tor_failed: true,
            testnet: true,
            spend_auth: Some(false),
            wallet: Some("w1"),
        };
        assert_eq!(ids(&f), ["tor", "testnet", "spend-auth", "backup:w1"]);
        // о Tor и тестовой сети молчать нельзя: такие советы не убираются
        let sticky: Vec<bool> = advice_for(&f).iter().map(|a| a["sticky"] == true).collect();
        assert_eq!(sticky, [true, true, false, false]);
    }

    #[test]
    fn request_status_is_read_from_the_address() {
        let address = |name: &str, units: u128, used: bool| Address {
            chain: 0,
            index: 0,
            address: name.into(),
            units,
            used,
            txs: vec![],
        };
        let found = Found {
            units: 0,
            addresses: vec![
                address("paid", 150_000, true),
                address("less", 10, true),
                address("used", 0, true),
                address("waiting", 0, false),
            ],
        };
        let list: Vec<PayRequest> = ["paid", "less", "used", "waiting", "gone"]
            .into_iter()
            .map(|a| PayRequest {
                address: a.into(),
                units: 100_000,
                created: 0,
            })
            .collect();
        let body = requests_json(&list, Some(&found), Coin::Btc, false);
        let statuses: Vec<&str> = body["requests"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["status"].as_str())
            .collect();
        assert_eq!(statuses, ["paid", "less", "used", "waiting", "unknown"]);
        assert_eq!(body["requests"][0]["amount"], "0.001 BTC");
        assert_eq!(requests_key("w1", Coin::Btc, false), "w1:btc");
    }
}
