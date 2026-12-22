//! Настройки кошелька: сети и серверы, Tor, переводы, приватность, безопасность.
//!
//! Настройки самого кошелька лежат в его файле на этом компьютере. Блокировка при простое
//! и подтверждение перед переводом это настройки Keywarden: служба только передаёт их.

use super::*;

/// Через сколько секунд показанная сид-фраза прячется сама: варианты для окна.
const SEED_SECONDS: [u64; 3] = [15, 30, 60];
const AUTOLOCK_MINUTES: [u64; 4] = [0, 5, 15, 60];
const TOR_ROTATE_MINUTES: [u64; 4] = [0, 10, 30, 60];
const REFRESH_MINUTES: [u64; 3] = [0, 5, 15];

/// Порядок строк замера: сначала ответившие, быстрые выше; отказы внизу.
fn rank(reply: &Result<u64, String>) -> (u8, u64) {
    match reply {
        Ok(ms) => (0, *ms),
        Err(_) => (1, 0),
    }
}

fn pick(value: u64, allowed: &[u64]) -> Result<u64, String> {
    allowed
        .contains(&value)
        .then_some(value)
        .ok_or_else(|| tr!("такого значения у настройки нет").to_string())
}

impl Service {
    fn keywarden_prefs(&self) -> Option<Box<ipc::Prefs>> {
        match (self.0.daemon)(&Request::Prefs { set: None }) {
            Ok(Response::Prefs { prefs }) => Some(prefs),
            _ => None,
        }
    }

    /// Всё, что показывает экран настроек.
    pub(super) fn settings(&self) -> Value {
        let prefs = self.keywarden_prefs();
        let state = self.state();
        let config = &state.config;
        let test = config.testnet;
        let networks: Vec<Value> = Coin::ALL
            .into_iter()
            .filter(|c| !test || chains::test_network(*c).is_some())
            .map(|coin| {
                let key = chains::server_key(coin, test);
                json!({
                    "id": coin.id(),
                    "name": coin.label(),
                    "shown": !config.hidden.iter().any(|h| h == coin.id()),
                    // пусто: сервер по умолчанию
                    "server": config.servers.get(&key).cloned().unwrap_or_default(),
                    "default_server": chains::default_server(coin, test),
                    "server_kind": chains::server_kind(coin),
                    "history_server": config.history_servers.get(&key).cloned().unwrap_or_default(),
                    // нет: у сети нет открытого сервера истории
                    "history_default": activity::source(coin, test),
                })
            })
            .collect();
        json!({
            "fiat": config.fiat,
            "fiats": rates::FIATS.iter().map(|(code, sign)| json!({"code": code, "sign": sign})).collect::<Vec<_>>(),
            "refresh_minutes": config.refresh_minutes,
            "refresh_choices": REFRESH_MINUTES,
            "tor_rotate_minutes": config.tor_rotate_minutes,
            "tor_rotate_choices": TOR_ROTATE_MINUTES,
            "testnet": test,
            "show_empty": config.show_empty,
            "hide_balances": config.hide_balances,
            "indexers": config.indexers,
            "send_speed": config.send_speed,
            "evm_speed": config.evm_speed,
            "sol_priority": config.sol_priority,
            "seed_seconds": config.seed_seconds,
            "seed_choices": SEED_SECONDS,
            "frozen": config.frozen.values().map(Vec::len).sum::<usize>(),
            "networks": networks,
            "tor": self.tor_json(),
            // настройки Keywarden на этом компьютере; нет ответа: база заблокирована
            "spend_auth": prefs.as_ref().map(|p| p.wallet_spend_auth),
            "autolock_minutes": prefs.as_ref().map(|p| p.autolock_minutes),
            "autolock_choices": AUTOLOCK_MINUTES,
            "look_colors": super::look::COLORS,
            "look_icons": super::look::ICONS,
        })
    }

    /// Балансы зависят от этой настройки: кошелёк открывается заново, окно узнаёт новый
    /// состав сетей событием `state`.
    fn reopen(&self) {
        {
            let mut state = self.state();
            state.epoch += 1;
            state.last.clear();
            state.scans.clear();
            state.prepared.clear();
            state.rates = None;
        }
        self.event("state", self.overview());
        self.refresh(None);
    }

    /// Поменять одну настройку кошелька. Ответ: настройки целиком.
    pub(super) fn set_setting(&self, request: &Value) -> Result<Value, String> {
        let key = text(request, "key")?;
        let value = &request["value"];
        let flag = || {
            value
                .as_bool()
                .ok_or_else(|| tr!("такого значения у настройки нет").to_string())
        };
        let number = || {
            value
                .as_u64()
                .ok_or_else(|| tr!("такого значения у настройки нет").to_string())
        };
        let speed = || {
            number()
                .and_then(|n| pick(n, &[0, 1, 2]))
                .map(|n| n as usize)
        };
        let mut reopen = false;
        {
            let mut state = self.state();
            let config = &mut state.config;
            match key.as_str() {
                "fiat" => {
                    let code = value.as_str().unwrap_or_default();
                    if !code.is_empty() && !rates::FIATS.iter().any(|(known, _)| *known == code) {
                        return Err(tr!("такого значения у настройки нет").to_string());
                    }
                    config.fiat = code.to_string();
                    reopen = true;
                }
                "testnet" => {
                    config.testnet = flag()?;
                    reopen = true;
                }
                "hide_balances" => {
                    config.hide_balances = flag()?;
                    reopen = true;
                }
                "show_empty" => config.show_empty = flag()?,
                "indexers" => config.indexers = flag()?,
                "refresh_minutes" => config.refresh_minutes = pick(number()?, &REFRESH_MINUTES)?,
                "tor_rotate_minutes" => {
                    config.tor_rotate_minutes = pick(number()?, &TOR_ROTATE_MINUTES)?
                }
                "seed_seconds" => config.seed_seconds = pick(number()?, &SEED_SECONDS)?,
                "send_speed" => config.send_speed = speed()?,
                "evm_speed" => config.evm_speed = speed()?,
                "sol_priority" => config.sol_priority = speed()?,
                other => return Err(tr!("неизвестный запрос {name}", name = other).to_string()),
            }
            config.save();
        }
        if reopen {
            self.reopen();
        } else if key == "show_empty" {
            self.event("state", self.overview());
        }
        Ok(self.settings())
    }

    /// Показывать сеть или нет: выключенная не показывается и не опрашивается.
    pub(super) fn show_network(&self, coin: Coin, on: bool) -> Result<Value, String> {
        {
            let mut state = self.state();
            state.config.hidden.retain(|h| h != coin.id());
            if !on {
                state.config.hidden.push(coin.id().into());
            }
            state.config.save();
        }
        self.reopen();
        Ok(self.settings())
    }

    /// Свой сервер сети или сервер истории; пустой адрес возвращает сервер по умолчанию.
    pub(super) fn set_server(&self, coin: Coin, url: &str, history: bool) -> Result<Value, String> {
        let url = url.trim();
        {
            let mut state = self.state();
            let key = chains::server_key(coin, state.config.testnet);
            if history {
                if url.is_empty() {
                    state.config.history_servers.remove(&key);
                } else if url.starts_with("https://") || url.starts_with("http://") {
                    state.config.history_servers.insert(key, url.into());
                } else {
                    return Err(tr!(
                        "{network}: адрес сервера истории начинается с https:// или http://",
                        network = coin.label()
                    )
                    .to_string());
                }
            } else if url.is_empty() || url == chains::default_server(coin, state.config.testnet) {
                state.config.servers.remove(&key);
            } else if chains::server_ok(coin, url) {
                state.config.servers.insert(key, url.into());
            } else {
                return Err(tr!(
                    "{network}: адрес сервера начинается с https:// или http://, у Electrum с ssl:// или tcp://",
                    network = coin.label()
                )
                .to_string());
            }
            state.config.save();
        }
        self.refresh(Some(coin));
        Ok(self.settings())
    }

    /// Замерить открытые серверы сети тем же путём, каким ходит кошелёк: через Tor.
    pub(super) fn ping_servers(&self, coin: Coin) -> Result<Value, String> {
        let (test, own) = {
            let state = self.state();
            let test = state.config.testnet;
            (
                test,
                state
                    .config
                    .servers
                    .get(&chains::server_key(coin, test))
                    .cloned(),
            )
        };
        let default = chains::default_server(coin, test);
        let mut servers: Vec<String> = chains::known_servers(coin, test)
            .into_iter()
            .map(str::to_string)
            .collect();
        // свой сервер тоже в списке: видно, как он отвечает рядом с открытыми
        if let Some(own) = &own
            && !servers.contains(own)
        {
            servers.push(own.clone());
        }
        let chosen = own.unwrap_or_else(|| default.to_string());
        let mut replies: Vec<(String, Result<u64, String>)> = std::thread::scope(|scope| {
            let jobs: Vec<_> = servers
                .iter()
                .map(|server| scope.spawn(move || chains::ping(&*self.0.tor, coin, server)))
                .collect();
            servers
                .iter()
                .cloned()
                .zip(jobs.into_iter().map(|job| {
                    job.join()
                        .unwrap_or_else(|_| Err(tr!("не отвечает").to_string()))
                }))
                .collect()
        });
        replies.sort_by_key(|(_, reply)| rank(reply));
        let fastest = replies
            .first()
            .filter(|(_, reply)| reply.is_ok())
            .map(|(server, _)| server.clone());
        Ok(json!({
            "servers": replies.iter().map(|(server, reply)| json!({
                "url": server,
                "ms": reply.as_ref().ok(),
                "error": reply.as_ref().err(),
                "default": server == default,
                "chosen": *server == chosen,
                "fastest": fastest.as_ref() == Some(server),
            })).collect::<Vec<_>>(),
        }))
    }

    /// Новая личность Tor: все следующие запросы пойдут новыми цепочками.
    pub(super) fn new_identity(&self) -> Result<Value, String> {
        self.0.tor.new_identity();
        Ok(json!({}))
    }

    pub(super) fn unfreeze_all(&self) -> Result<Value, String> {
        {
            let mut state = self.state();
            state.config.frozen.clear();
            state.config.save();
        }
        Ok(self.settings())
    }

    /// Переименовать открытый кошелёк: название видно только владельцу.
    pub(super) fn rename_wallet(&self, title: &str) -> Result<Value, String> {
        let title = title.trim();
        if title.is_empty() {
            return Err(tr!("Дайте кошельку название").to_string());
        }
        let wallet = self
            .state()
            .wallet
            .clone()
            .ok_or_else(|| tr!("кошелёк не выбран").to_string())?;
        let patch = EntryPatch {
            set: vec![FieldSet::new("Title", title.to_string())],
            ..Default::default()
        };
        (self.0.daemon)(&Request::Update { id: wallet, patch })?;
        Ok(json!({}))
    }

    /// Убрать открытый кошелёк из хранилища: запись уходит в корзину базы, монеты остаются
    /// в сети, доступ к ним даёт сид-фраза.
    pub(super) fn delete_wallet(&self) -> Result<Value, String> {
        let wallet = self
            .state()
            .wallet
            .clone()
            .ok_or_else(|| tr!("кошелёк не выбран").to_string())?;
        (self.0.daemon)(&Request::Delete { id: wallet })?;
        let mut state = self.state();
        state.wallet = None;
        state.epoch += 1;
        state.last.clear();
        state.scans.clear();
        Ok(json!({}))
    }

    /// Настройки Keywarden на этом компьютере: подтверждение перед переводом и блокировка
    /// при простое.
    pub(super) fn set_keywarden_prefs(&self, request: &Value) -> Result<Value, String> {
        let mut prefs = self
            .keywarden_prefs()
            .ok_or_else(|| tr!("Keywarden не отдал настройки: база заблокирована").to_string())?;
        if let Some(on) = request["spend_auth"].as_bool() {
            prefs.wallet_spend_auth = on;
        }
        if let Some(minutes) = request["autolock_minutes"].as_u64() {
            prefs.autolock_minutes = pick(minutes, &AUTOLOCK_MINUTES)?;
        }
        (self.0.daemon)(&Request::Prefs { set: Some(*prefs) })?;
        Ok(self.settings())
    }

    /// То, что кошелёк делает сам по расписанию: смена личности Tor и обновление балансов.
    /// Зовётся из потока, который следит за Tor; `rotated` и `refreshed`: когда это было.
    pub(super) fn on_schedule(
        &self,
        rotated: &mut std::time::Instant,
        refreshed: &mut std::time::Instant,
    ) {
        if !self.0.tor.ready() {
            return;
        }
        let (rotate, refresh, open) = {
            let state = self.state();
            (
                state.config.tor_rotate_minutes,
                state.config.refresh_minutes,
                state.wallet.is_some(),
            )
        };
        let due = |since: &std::time::Instant, minutes: u64| {
            minutes > 0 && since.elapsed() >= Duration::from_secs(minutes * 60)
        };
        if due(rotated, rotate) {
            *rotated = std::time::Instant::now();
            self.0.tor.new_identity();
        }
        if due(refreshed, refresh) {
            *refreshed = std::time::Instant::now();
            if open {
                self.refresh(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_servers_come_first_and_dead_ones_last() {
        let mut replies = [
            ("dead", Err("нет".to_string())),
            ("slow", Ok(900)),
            ("fast", Ok(120)),
        ];
        replies.sort_by_key(|(_, reply)| rank(reply));
        assert_eq!(replies.map(|(name, _)| name), ["fast", "slow", "dead"]);
    }

    #[test]
    fn only_offered_values_are_accepted() {
        assert_eq!(pick(15, &REFRESH_MINUTES), Ok(15));
        // значение не из списка окна: скорее ошибка, чем пожелание
        assert!(pick(7, &REFRESH_MINUTES).is_err());
        assert!(pick(3, &[0, 1, 2]).is_err());
    }
}
