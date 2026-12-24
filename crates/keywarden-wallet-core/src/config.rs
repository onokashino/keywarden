//! Настройки кошелька на этом компьютере: `wallet.json` рядом с конфигом Keywarden.
//! Секретов здесь нет: серверы, какие сети показывать, выбранный вид адреса.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Выбор по одной сети одного кошелька.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CoinPrefs {
    /// segwit, nested, legacy; пусто: вид по умолчанию для сети
    pub script: String,
    pub account: u32,
    /// сколько адресов показывать у сетей с одним адресом на счёт (Ethereum, Solana, TRON)
    pub addresses: u32,
}

impl Default for CoinPrefs {
    fn default() -> Self {
        Self {
            script: String::new(),
            account: 0,
            addresses: 1,
        }
    }
}

/// Запрос на оплату: на какой адрес и сколько ждём.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PayRequest {
    pub address: String,
    /// в минимальных единицах сети
    pub units: u64,
    /// когда создан, секунды Unix
    pub created: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// где лежат ключи: "keywarden" (и пусто) или "own", своё хранилище кошелька
    pub storage: String,
    /// свой сервер сети (id сети -> адрес); нет записи: сервер по умолчанию
    pub servers: BTreeMap<String, String>,
    /// сети, которые не показываются и не опрашиваются
    pub hidden: Vec<String>,
    pub hide_balances: bool,
    /// кошелёк работает в тестовых сетях: монеты там ничего не стоят
    pub testnet: bool,
    /// менять личность Tor каждые столько минут; 0: только вручную
    pub tor_rotate_minutes: u64,
    /// обновлять балансы каждые столько минут; 0: только вручную
    pub refresh_minutes: u64,
    /// рекомендации, которые человек убрал
    pub dismissed: Vec<String>,
    /// через сколько секунд показанная сид-фраза прячется сама
    pub seed_seconds: u64,
    /// id записи -> id сети -> выбор
    pub wallets: BTreeMap<String, BTreeMap<String, CoinPrefs>>,
    /// сеть (как у серверов) -> токены, добавленные человеком
    pub tokens: BTreeMap<String, Vec<crate::tokens::Saved>>,
    /// «кошелёк:сеть» -> замороженные монеты («транзакция:выход»): в переводы не берутся
    pub frozen: BTreeMap<String, Vec<String>>,
    /// «сеть:адрес» -> номера последних отправленных переводов (Ethereum, BNB): по ним
    /// находится застрявший перевод, чтобы его ускорить
    pub sent: BTreeMap<String, Vec<String>>,
    /// сеть (как у серверов) -> контракты, разрешения которым человек попросил проверять
    pub spenders: BTreeMap<String, Vec<String>>,
    /// с какой скорости начинает форма перевода: Bitcoin и родственные (0 сутки, 1 час,
    /// 2 следующий блок), Ethereum и BNB (0..2), приоритет Solana (0 без доплаты)
    pub send_speed: usize,
    pub evm_speed: usize,
    pub sol_priority: usize,
    /// спрашивать историю и токены у серверов-обозревателей; выключено: только ноды сетей
    pub indexers: bool,
    /// свой сервер истории сети (ключ как у серверов)
    pub history_servers: BTreeMap<String, String>,
    /// показывать в списке и сети без монет
    pub show_empty: bool,
    /// сохранённые запросы на оплату: «кошелёк:сеть» -> список
    pub requests: BTreeMap<String, Vec<PayRequest>>,
    /// в каких деньгах показывать стоимость монет (usd, eur, rub); пусто: не показывать
    /// и курсы не спрашивать
    pub fiat: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            storage: String::new(),
            servers: BTreeMap::new(),
            hidden: vec![],
            hide_balances: false,
            testnet: false,
            tor_rotate_minutes: 0,
            refresh_minutes: 0,
            dismissed: vec![],
            seed_seconds: 30,
            wallets: BTreeMap::new(),
            tokens: BTreeMap::new(),
            frozen: BTreeMap::new(),
            sent: BTreeMap::new(),
            spenders: BTreeMap::new(),
            send_speed: 1,
            evm_speed: 1,
            sol_priority: 0,
            indexers: true,
            history_servers: BTreeMap::new(),
            show_empty: false,
            requests: BTreeMap::new(),
            fiat: "usd".into(),
        }
    }
}

enum Job {
    Write(Vec<u8>),
    Flush(std::sync::mpsc::Sender<()>),
}

/// Один поток пишет настройки по очереди: порядок сохранений не путается.
fn writer() -> &'static std::sync::mpsc::Sender<Job> {
    static WRITER: std::sync::OnceLock<std::sync::mpsc::Sender<Job>> = std::sync::OnceLock::new();
    WRITER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for job in rx {
                match job {
                    Job::Write(data) => {
                        let p = path();
                        if let Some(dir) = p.parent() {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        if let Err(e) = keywarden_core::vault::write_private(&p, &data) {
                            tracing::warn!("настройки кошелька не сохранены: {e}");
                        }
                    }
                    Job::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        tx
    })
}

fn path() -> PathBuf {
    keywarden_core::platform::config_dir().join("wallet.json")
}

impl Config {
    pub fn load() -> Self {
        std::fs::read(path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Сохранить. Запись на диск ждёт подтверждения от диска, а под нагрузкой это секунды:
    /// она идёт в своём потоке, поток окна не ждёт.
    pub fn save(&self) {
        let data = serde_json::to_vec_pretty(self).expect("сериализуется");
        let _ = writer().send(Job::Write(data));
    }

    /// Дождаться, пока всё сохранённое окажется на диске (перед выходом).
    pub fn flush() {
        let (done, wait) = std::sync::mpsc::channel();
        if writer().send(Job::Flush(done)).is_ok() {
            let _ = wait.recv();
        }
    }

    pub fn coin(&self, wallet: &str, coin: &str) -> CoinPrefs {
        self.wallets
            .get(wallet)
            .and_then(|w| w.get(coin))
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_coin(&mut self, wallet: &str, coin: &str, f: impl FnOnce(&mut CoinPrefs)) {
        f(self
            .wallets
            .entry(wallet.into())
            .or_default()
            .entry(coin.into())
            .or_default());
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_file_without_new_keys_still_loads() {
        let c: Config = serde_json::from_str(r#"{"hidden":["doge"]}"#).unwrap();
        assert_eq!(c.hidden, ["doge"]);
        assert_eq!(c.seed_seconds, 30);
        assert_eq!(c.coin("x", "btc"), CoinPrefs::default());
    }
}
