//! Служба кошелька без окна. Окно пишет ей запросы строками JSON и читает ответы и события:
//!
//! - запрос `{"id": 7, "cmd": "open", "wallet": "..."}`;
//! - ответ `{"id": 7, "ok": {...}}` или `{"id": 7, "error": "текст"}`;
//! - событие `{"event": "network", ...}`: служба шлёт его сама, когда что-то узнала.
//!
//! Долгая работа (Tor, обход адресов) идёт в своих потоках и приходит событиями: запрос
//! отвечает сразу. Суммы в минимальных единицах сети передаются строкой: в число JSON
//! они не помещаются без потери точности.

use crate::chains::{self, Found};
use crate::config::{CoinPrefs, Config};
use crate::rates::{self, Rates};
use crate::tokens::{self, Held, Origin, Saved};
use crate::tor::{Status, Tor};
use crate::{activity, electrum, history};
use keywarden_core::ipc::{self, Request, Response};
use keywarden_core::model::{EntryKind, EntryPatch, FieldSet};
use keywarden_core::search::Filter;
use keywarden_core::tr;
use keywarden_core::wallet_derive::{Coin, Script, default_path, parse_xpub};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Куда служба пишет ответы и события.
pub type Emit = Arc<dyn Fn(Value) + Send + Sync>;

mod acct_send;
mod approvals;
mod btc_send;
mod contacts;
mod create;
mod evm_send;
mod guide;
mod links;
mod look;
mod notes;
mod seed;
mod settings;
mod sign;
mod stake;
mod store;
mod swap;

/// Отказ Keywarden: текст для показа и признак, что сначала нужен PIN или мастер-пароль.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub message: String,
    pub needs_auth: bool,
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        refusal.message
    }
}

/// Обращение к Keywarden: в работе это сокет демона, в тестах подставной ответ.
pub type Daemon = Arc<dyn Fn(&Request) -> Result<Response, Refusal> + Send + Sync>;

/// Запрос к демону Keywarden с текстом ошибки, годным для показа.
pub fn daemon() -> Daemon {
    Arc::new(|request| match ipc::call(request) {
        Ok(Response::Error { code, message }) => Err(Refusal {
            message,
            needs_auth: code == ipc::ErrorCode::NeedsAuth,
        }),
        Ok(reply) => Ok(reply),
        Err(e) => Err(Refusal {
            message: tr!("Keywarden не отвечает: {e}", e = e).to_string(),
            needs_auth: false,
        }),
    })
}

#[derive(Default)]
struct State {
    wallet: Option<String>,
    /// растёт с каждым выбором кошелька: ответы прежнего кошелька отбрасываются
    epoch: u64,
    /// растёт у сети с каждым её новым опросом: ответ прежнего опроса отбрасывается,
    /// а остальные сети продолжают работу
    generation: HashMap<Coin, u64>,
    rates: Option<(String, Rates)>,
    /// цены USDT и USDC в тех же деньгах: по ним обмен сверяется с рынком
    stables: rates::Stables,
    /// настройки держим в памяти: файл пишется в фоне, и чтение сразу после записи
    /// вернуло бы прежнее
    config: Config,
    /// метки своих адресов: (сеть, адрес) -> метка; хранятся полями записи кошелька
    labels: HashMap<(String, String), String>,
    /// адресаты кошелька: тоже поля его записи
    contacts: Vec<contacts::Contact>,
    /// последнее сообщение о каждой сети: по нему метка обновляется без нового опроса
    last: HashMap<Coin, Value>,
    /// итог последнего обхода сети: из него берут адреса история и токены
    scans: HashMap<Coin, Scan>,
    /// монеты и комиссии, спрошенные для перевода (Bitcoin, Litecoin, Dogecoin)
    prepared: HashMap<Coin, crate::btc::Prepared>,
    /// счёт адреса и цена газа, спрошенные для перевода (Ethereum, BNB)
    evm: HashMap<Coin, evm_send::EvmReady>,
    /// остатки и ресурсы адреса, спрошенные для перевода (Solana, TRON)
    acct: HashMap<Coin, acct_send::AcctReady>,
    /// счета стейка Solana из последнего ответа сети: по ним собираются остановка и вывод
    staking: Option<crate::solstake::Staking>,
    /// загруженные операции сетей: по ним строятся связи адресов и выгрузка в CSV
    history: HashMap<Coin, Vec<history::Entry>>,
    moves: HashMap<Coin, Vec<activity::Move>>,
    /// последняя оценка обмена: по ней он собирается
    swap: Option<swap::Asked>,
    /// номер последнего запроса оценки: оценки идут параллельно, и сохраняется только
    /// ответ на последний, тот, что окно и показывает
    swap_asked: u64,
    /// собранный перевод, который ждёт PIN или мастер-пароля
    pending: HashMap<Coin, String>,
    /// перевод наблюдаемого кошелька, отданный на подпись в другой кошелёк: вернуться
    /// должен ровно он
    exported: HashMap<Coin, bitcoin::Transaction>,
    /// ждущий перевод это обмен THORChain: до этого времени (unix) адрес хранилища верен.
    /// Без проверки PIN, введённый через час, подписал бы отправку на старое хранилище
    swap_until: Option<(Coin, i64)>,
    /// фраза нового кошелька: живёт от создания до сохранения записи или отмены
    generated: Option<keywarden_core::secret::Secret>,
}

/// Что нужно помнить об обходе сети, чтобы потом спросить её историю и токены.
#[derive(Clone)]
struct Scan {
    found: Found,
    xpub: Option<String>,
    /// отпечаток главного ключа и путь счёта: по ним Keywarden находит ключи для подписи
    fingerprint: String,
    path: String,
    kind: Script,
    server: String,
    /// только наблюдение: подписывает не Keywarden, а аппаратный кошелёк через PSBT
    watch: bool,
}

struct Inner {
    emit: Emit,
    daemon: Daemon,
    tor: Arc<Tor>,
    state: Mutex<State>,
    rates_once: Mutex<()>,
}

#[derive(Clone)]
pub struct Service(Arc<Inner>);

/// Открытое по сети от Keywarden: то, из чего считаются адреса.
struct Account {
    xpub: Option<String>,
    address: String,
    fingerprint: String,
    path: String,
    /// адреса даны записью (наблюдение или отдельный ключ), выводить их не из чего
    listed: Option<Vec<String>>,
    watch: bool,
    /// в записи приватный ключ одного адреса: пути вывода у него нет
    key: bool,
}

/// Какой опрос сети сейчас идёт: по нему поток узнаёт, что его ответ уже не нужен.
#[derive(Clone, Copy)]
struct Ticket {
    epoch: u64,
    coin: Coin,
    generation: u64,
}

fn text(v: &Value, key: &str) -> Result<String, String> {
    v[key]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| tr!("в запросе нет поля {key}", key = key).to_string())
}

fn coin_of(v: &Value) -> Result<Coin, String> {
    coin_named(&text(v, "coin")?)
}

fn coin_named(id: &str) -> Result<Coin, String> {
    Coin::ALL
        .into_iter()
        .find(|c| c.id() == id)
        .ok_or_else(|| tr!("неизвестная сеть {id}", id = id).to_string())
}

fn visible(config: &Config, coin: Coin) -> bool {
    !config.hidden.iter().any(|h| h == coin.id())
        && (!config.testnet || chains::test_network(coin).is_some())
}

/// Адреса сети с одним адресом на счёт, выведенные из открытого ключа.
fn derive_listed(xpub: &str, coin: Coin, count: u32, test: bool) -> Option<Vec<String>> {
    let key = parse_xpub(xpub).ok()?;
    (0..count)
        .map(|i| {
            key.address_on(coin, chains::script(coin, ""), 0, i, test)
                .ok()
        })
        .collect()
}

/// Сеть в названиях полей с метками: id монеты, в тестовой сети с буквой t впереди.
fn label_net(coin: Coin, test: bool) -> String {
    format!("{}{}", if test { "t" } else { "" }, coin.id())
}

/// С чего начинается название поля записи с меткой своего адреса.
const LABEL: &str = "label:";

/// Поле записи -> (сеть и адрес, метка). Чужие поля не трогаются.
fn parse_label(field: &str, value: &str) -> Option<((String, String), String)> {
    let (net, address) = field.strip_prefix(LABEL)?.split_once(':')?;
    Some(((net.into(), address.into()), value.into()))
}

/// Путь вывода адреса. У ключа и наблюдения пути нет; у Solana номер адреса это номер счёта.
fn address_path(coin: Coin, base: Option<&str>, chain: u32, index: u32) -> Option<String> {
    let base = base?;
    Some(match coin {
        Coin::Sol => default_path(Coin::Sol, chains::script(Coin::Sol, ""), index, 0),
        _ => format!("m/{base}/{chain}/{index}"),
    })
}

/// Что окну нужно знать об адресах сверх самого списка.
struct Extra<'a> {
    /// основа пути счёта (например 84'/0'/0'); нет у ключа и наблюдения
    base: Option<&'a str>,
    labels: &'a HashMap<(String, String), String>,
    /// «Скрывать балансы на экране»: суммы уходят окну уже закрытыми
    hide: bool,
}

/// Сумма для окна; при скрытых балансах вместо числа точки.
fn shown(units: u128, coin: Coin, test: bool, hide: bool) -> String {
    if hide {
        format!("•••• {}", chains::symbol(coin))
    } else {
        chains::amount(units, coin, test)
    }
}

/// Баланс сети для окна: сумма, адреса, адрес для получения.
fn found_json(
    found: &Found,
    coin: Coin,
    test: bool,
    price: Option<(&str, f64)>,
    extra: &Extra,
) -> Value {
    let receive = found
        .receive()
        .or_else(|| found.addresses.iter().find(|a| a.chain == 0))
        .map(|a| a.address.clone());
    let net = label_net(coin, test);
    json!({
        "units": found.units.to_string(),
        "text": shown(found.units, coin, test, extra.hide),
        "fiat": price.filter(|_| !extra.hide).map(|(fiat, price)| rates::text(found.units, chains::decimals(coin), price, fiat)),
        // стоимость числом: окно складывает из неё общую сумму кошелька (для показа, не для расчётов)
        "fiat_value": price.filter(|_| !extra.hide).map(|(_, price)| found.units as f64 / 10f64.powi(chains::decimals(coin) as i32) * price),
        "empty": found.units == 0,
        "receive": receive,
        "addresses": found.addresses.iter().map(|a| json!({
            "chain": a.chain,
            "index": a.index,
            "address": a.address,
            "units": a.units.to_string(),
            "text": shown(a.units, coin, test, extra.hide),
            "funded": a.units > 0,
            "used": a.used,
            "path": address_path(coin, extra.base, a.chain, a.index),
            "label": extra.labels.get(&(net.clone(), a.address.clone())),
        })).collect::<Vec<_>>(),
    })
}

/// Выбор человека по сети: вид адреса, счёт, число адресов. Идёт в каждом сообщении о сети.
fn prefs_json(coin: Coin, prefs: &CoinPrefs, test: bool) -> Value {
    json!({
        // у этих сетей каждый платёж идёт на новый адрес, а «новый адрес» это следующий свободный
        "many": chains::many_addresses(coin),
        "scripts": coin.has_scripts(),
        "script": chains::script_id(chains::script(coin, &prefs.script)),
        "account": prefs.account,
        "count": prefs.addresses.max(1),
        "faucet": if test { chains::faucet(coin) } else { None },
    })
}

/// Как в сети собирается перевод.
enum Family {
    /// монеты-выходы: Bitcoin, Litecoin, Dogecoin
    Coins,
    /// счета с номером перевода и газом: Ethereum, BNB Smart Chain
    Evm,
    /// счета без номера перевода: Solana, TRON
    Acct,
}

fn family(coin: Coin) -> Family {
    match coin {
        Coin::Btc | Coin::Ltc | Coin::Doge => Family::Coins,
        Coin::Eth | Coin::Bnb => Family::Evm,
        Coin::Sol | Coin::Tron => Family::Acct,
    }
}

/// У Dogecoin узлы замену перевода не передают.
fn can_replace(coin: Coin) -> bool {
    matches!(coin, Coin::Btc | Coin::Ltc)
}

/// У этих сетей на адресе лежат ещё и токены.
fn has_tokens(coin: Coin) -> bool {
    matches!(coin, Coin::Eth | Coin::Bnb | Coin::Sol | Coin::Tron)
}

/// Сервер истории сети: свой из настроек или встроенный. `None`: такого нет или запросы
/// к серверам истории выключены.
fn indexer(config: &Config, coin: Coin) -> Option<String> {
    if !config.indexers {
        return None;
    }
    config
        .history_servers
        .get(&chains::server_key(coin, config.testnet))
        .cloned()
        .or_else(|| activity::source(coin, config.testnet).map(str::to_string))
}

/// Когда была операция, по часам пользователя; пусто, если сервер времени не сообщил.
fn when(time: i64) -> String {
    match chrono::DateTime::from_timestamp(time, 0) {
        Some(at) if time > 0 => at
            .with_timezone(&chrono::Local)
            .format("%d.%m.%Y %H:%M")
            .to_string(),
        _ => String::new(),
    }
}

/// Сумма операции со знаком: плюс пришло, минус ушло.
fn signed(incoming: bool, amount: String) -> String {
    format!("{}{amount}", if incoming { "+" } else { "−" })
}

/// Операции сети со счетами (Ethereum, BNB, Solana, TRON) для окна.
fn moves_json(moves: &[activity::Move]) -> Value {
    moves
        .iter()
        .map(|m| {
            json!({
                "txid": m.txid,
                "when": when(m.time),
                "incoming": m.delta > 0,
                "text": signed(m.delta > 0, activity::amount(m.delta.unsigned_abs(), m.decimals, &m.asset)),
                "peer": m.peer,
                "failed": m.failed,
                "pending": false,
            })
        })
        .collect()
}

/// Операции сети с обходом адресов (Bitcoin, Litecoin, Dogecoin) для окна, новые сверху.
/// `own`: номера переводов, которые отправил этот кошелёк.
fn entries_json(entries: &[history::Entry], coin: Coin, test: bool, own: &[String]) -> Value {
    let mut sorted: Vec<&history::Entry> = entries.iter().collect();
    // неподтверждённые (высота 0 и меньше) идут первыми, дальше от новых блоков к старым
    sorted.sort_by_key(|e| if e.height <= 0 { i32::MIN } else { -e.height });
    sorted
        .into_iter()
        .map(|e| {
            json!({
                "txid": e.txid,
                "when": if e.height > 0 { tr!("блок {n}", n = e.height).to_string() } else { String::new() },
                "incoming": e.delta > 0,
                "text": signed(e.delta > 0, chains::amount(u128::from(e.delta.unsigned_abs()), coin, test)),
                "peer": "",
                "failed": false,
                "pending": e.height <= 0,
                // перевод, который ещё не в блоке, можно вернуть себе, а ускорить только
                // отправленный отсюда: чужой мог подсунуть сервер со своим получателем
                "replaceable": e.height <= 0 && !e.spent.is_empty() && can_replace(coin),
                "own": own.contains(&e.txid),
                // поступающий перевод ускоряет своя транзакция, которая тратит пришедшее
                "speedable": e.height <= 0 && e.delta > 0 && can_replace(coin),
            })
        })
        .collect()
}

fn origin_id(origin: Origin) -> &'static str {
    match origin {
        Origin::Known => "known",
        Origin::Added => "added",
        Origin::Found => "found",
        Origin::Unknown => "unknown",
    }
}

/// Токены сети для окна: сумма по всем адресам и то, что лежит на каждом адресе.
/// Неизвестные токены (их рассылают как мусор) в строку адреса не идут.
fn tokens_json(held: &Held, hide: bool) -> Value {
    let amount = |r: &tokens::Row| match hide {
        true => format!("•••• {}", r.symbol),
        false => activity::amount(r.units, r.decimals, &r.symbol),
    };
    let rows: Vec<Value> = tokens::total(held)
        .iter()
        .map(|r| {
            json!({
                "symbol": r.symbol,
                "contract": r.contract,
                "units": r.units.to_string(),
                "text": amount(r),
                "funded": r.units > 0,
                "origin": origin_id(r.origin),
            })
        })
        .collect();
    let by_address: serde_json::Map<String, Value> = held
        .iter()
        .filter_map(|(address, rows)| {
            let texts: Vec<String> = rows
                .iter()
                .filter(|r| r.units > 0 && r.origin != Origin::Unknown)
                .map(amount)
                .collect();
            (!texts.is_empty()).then(|| (address.clone(), texts.join(" · ").into()))
        })
        .collect();
    json!({"tokens": rows, "tokens_by_address": by_address})
}

fn merge(into: &mut Value, from: Value) {
    if let (Some(into), Value::Object(from)) = (into.as_object_mut(), from) {
        into.extend(from);
    }
}

impl Service {
    /// Запустить службу: Tor стартует сразу, о его состоянии приходят события `tor`.
    pub fn start(emit: Emit, daemon: Daemon) -> Self {
        let service = Self(Arc::new(Inner {
            emit,
            daemon,
            tor: Tor::start(),
            state: Mutex::new(State {
                config: Config::load(),
                ..Default::default()
            }),
            rates_once: Mutex::default(),
        }));
        let watcher = service.clone();
        std::thread::spawn(move || watcher.watch_tor());
        service
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn event(&self, name: &str, mut body: Value) {
        body["event"] = name.into();
        (self.0.emit)(body);
    }

    fn tor_json(&self) -> Value {
        match self.0.tor.status() {
            Status::Starting => json!({"status": "starting"}),
            Status::Ready => json!({"status": "ready"}),
            Status::Failed(e) => json!({"status": "failed", "error": e}),
        }
    }

    /// Следить за Tor: окно узнаёт о смене состояния. Сети открытого кошелька ждут его сами.
    fn watch_tor(&self) {
        let mut last = Value::Null;
        let (mut rotated, mut refreshed) = (std::time::Instant::now(), std::time::Instant::now());
        loop {
            let now = self.tor_json();
            if now != last {
                self.event("tor", now.clone());
                last = now;
            }
            self.on_schedule(&mut rotated, &mut refreshed);
            std::thread::sleep(Duration::from_millis(400));
        }
    }

    /// Разобрать строку запроса и ответить на неё.
    pub fn handle_line(&self, line: &str) {
        let Ok(request) = serde_json::from_str::<Value>(line) else {
            return (self.0.emit)(json!({"error": tr!("запрос не разобран").to_string()}));
        };
        let answer = |service: &Service, request: &Value| {
            let id = request["id"].clone();
            let reply = match service.handle(request) {
                Ok(body) => json!({"id": id, "ok": body}),
                Err(e) => json!({"id": id, "error": e}),
            };
            (service.0.emit)(reply);
        };
        // эти запросы ходят в сеть или ждут человека у окна Keywarden: отвечают из своего
        // потока, чтобы остальные запросы окна не стояли за ними в очереди
        let long = matches!(
            request["cmd"].as_str(),
            Some(
                "send_prepare"
                    | "send_submit"
                    | "send_auth"
                    | "send_replace"
                    | "add_token"
                    | "ping_servers"
                    | "stake_load"
                    | "stake_act"
                    | "swap_open"
                    | "swap_quote"
                    | "swap_go"
                    | "links"
                    | "sign_message"
                    | "transfer"
                    | "approvals"
                    | "revoke"
                    | "send_signed"
            )
        );
        if long {
            let service = self.clone();
            std::thread::spawn(move || answer(&service, &request));
        } else {
            answer(self, &request);
        }
    }

    fn handle(&self, request: &Value) -> Result<Value, String> {
        match request["cmd"].as_str().unwrap_or_default() {
            "state" => Ok(self.overview()),
            "wallets" => self.wallets(),
            "open" => {
                let wallet = text(request, "wallet")?;
                {
                    let mut state = self.state();
                    state.wallet = Some(wallet.clone());
                    state.epoch += 1;
                    state.labels.clear();
                    state.contacts.clear();
                    state.last.clear();
                    state.scans.clear();
                    state.prepared.clear();
                    state.evm.clear();
                    state.acct.clear();
                    state.staking = None;
                    state.swap = None;
                    state.history.clear();
                    state.moves.clear();
                    state.pending.clear();
                }
                self.load_labels(&wallet);
                self.refresh(None);
                Ok(self.overview())
            }
            "refresh" => {
                let coin = request.get("coin").filter(|c| !c.is_null());
                self.refresh(coin.map(|_| coin_of(request)).transpose()?);
                Ok(json!({}))
            }
            // вид адреса: segwit, nested, legacy; нужен кошельку, перенесённому из другой программы
            "set_script" => {
                let script = text(request, "script")?;
                self.set_prefs(coin_of(request)?, |p| p.script = script)
            }
            // номер счёта: на сколько сдвинуть (обычно +1 или -1)
            "set_account" => {
                let by = request["by"].as_i64().unwrap_or(0);
                self.set_prefs(coin_of(request)?, |p| {
                    p.account = (i64::from(p.account) + by).clamp(0, 99) as u32
                })
            }
            // ещё один адрес у сети с одним адресом на счёт (Ethereum, Solana, TRON)
            "add_address" => {
                let coin = coin_of(request)?;
                if chains::many_addresses(coin) {
                    return Err(tr!("у этой сети новый адрес выбирается из свободных").to_string());
                }
                self.set_prefs(coin, |p| p.addresses = (p.addresses.max(1) + 1).min(20))
            }
            "set_label" => self.set_label(
                coin_of(request)?,
                &text(request, "address")?,
                text(request, "label")?.trim(),
            ),
            // адресаты сети и можно ли запомнить адрес, набранный в поле «Кому»
            "contacts" => Ok(self.contacts(
                coin_of(request)?,
                request["address"].as_str().unwrap_or_default(),
            )),
            "all_contacts" => Ok(self.all_contacts()),
            "save_contact" => self.save_contact(
                coin_of(request)?,
                &text(request, "name")?,
                &text(request, "address")?,
            ),
            "forget_contact" => self.forget_contact(
                coin_of(request)?,
                &text(request, "name")?,
                request["address"].as_str().unwrap_or_default(),
            ),
            // перевод: у сетей с монетами-выходами и у сетей со счетами он собирается по-разному
            "send_prepare" => {
                let coin = coin_of(request)?;
                // новый перевод: срок прежнего обмена к нему не относится
                self.state().swap_until = None;
                match family(coin) {
                    Family::Coins => self.send_prepare(coin),
                    Family::Evm => {
                        self.evm_prepare(coin, request["from_index"].as_u64().unwrap_or(0) as u32)
                    }
                    Family::Acct => {
                        self.acct_prepare(coin, request["from_index"].as_u64().unwrap_or(0) as u32)
                    }
                }
            }
            "send_plan" => {
                let coin = coin_of(request)?;
                match family(coin) {
                    Family::Coins => self.send_plan(coin, &btc_send::draft(request)?),
                    Family::Evm => self.evm_plan(coin, &evm_send::evm_draft(request)),
                    Family::Acct => self.acct_plan(coin, &evm_send::evm_draft(request)),
                }
            }
            "send_submit" => {
                let coin = coin_of(request)?;
                match family(coin) {
                    Family::Coins => self.send_submit(coin, &btc_send::draft(request)?),
                    Family::Evm => self.evm_submit(coin, &evm_send::evm_draft(request)),
                    Family::Acct => self.acct_submit(coin, &evm_send::evm_draft(request)),
                }
            }
            "send_auth" => self.send_auth(
                coin_of(request)?,
                keywarden_core::secret::Secret::new(text(request, "secret")?),
            ),
            // ускорить или отменить перевод, который ждёт в очереди сети
            "send_replace" => {
                let coin = coin_of(request)?;
                match family(coin) {
                    Family::Evm => {
                        self.evm_replace(coin, request["cancel"].as_bool().unwrap_or(false))
                    }
                    Family::Coins if request["child"] == true => {
                        self.send_child(coin, &text(request, "txid")?)
                    }
                    Family::Coins => self.send_replace(
                        coin,
                        &text(request, "txid")?,
                        request["cancel"].as_bool().unwrap_or(false),
                    ),
                    Family::Acct => Err(tr!("в этой сети перевод не ждёт в очереди").to_string()),
                }
            }
            // подпись сообщения ключом своего адреса и проверка чужой подписи
            "sign_message" => self.sign_message(
                coin_of(request)?,
                &text(request, "address")?,
                request["message"].as_str().unwrap_or_default(),
            ),
            "elevate" => self.elevate(keywarden_core::secret::Secret::new(text(
                request, "secret",
            )?)),
            "verify_message" => self.verify_message(
                coin_of(request)?,
                request["address"].as_str().unwrap_or_default(),
                request["message"].as_str().unwrap_or_default(),
                request["signature"].as_str().unwrap_or_default(),
            ),
            // запросы на оплату: ссылка с суммой для QR и сохранённые запросы
            "payment_link" => Ok(json!({
                "link": chains::payment_link(
                    coin_of(request)?,
                    &text(request, "address")?,
                    request["amount"].as_str().unwrap_or_default(),
                ),
            })),
            "requests" => self.requests(coin_of(request)?),
            "keep_request" => self.keep_request(
                coin_of(request)?,
                &text(request, "address")?,
                request["amount"].as_str().unwrap_or_default(),
            ),
            "drop_request" => self.drop_request(coin_of(request)?, &text(request, "address")?),
            // что видно со стороны и выгрузка истории
            "links" => self.links(coin_of(request)?),
            "export_csv" => self.export_csv(coin_of(request)?),
            "journal" => Ok(self.journal()),
            "journal_clear" => {
                crate::journal::clear();
                Ok(self.journal())
            }
            // где лежат ключи и перенос кошельков между хранилищами
            "storage" => Ok(self.storage()),
            "set_storage" => self.set_storage(request["own"].as_bool().unwrap_or(false)),
            "transfer" => self.transfer(keywarden_core::secret::Secret::new(text(
                request, "password",
            )?)),
            "guide" => Ok(guide::guides()),
            "advice" => Ok(self.advice()),
            "dismiss_advice" => Ok(self.dismiss_advice(&text(request, "id")?)),
            // обмен: что на что меняется, оценка и сам обмен по ней
            "swap_open" => self.swap_open(
                coin_of(request)?,
                request["from_index"].as_u64().unwrap_or(0) as u32,
            ),
            "swap_info" => self.swap_info(coin_of(request)?),
            "swap_quote" => self.swap_quote(coin_of(request)?, request),
            "swap_more" => self.swap_more(coin_named(&text(request, "to")?)?),
            "swap_go" => self.swap_go(coin_of(request)?),
            // стейкинг: что есть у адреса и операция над этим
            "stake_load" => self.stake_load(
                coin_of(request)?,
                request["from_index"].as_u64().unwrap_or(0) as u32,
            ),
            "stake_act" => self.stake_act(coin_of(request)?, request),
            "send_signed" => self.send_signed(coin_of(request)?, &text(request, "text")?),
            "approvals" => self.approvals(
                coin_of(request)?,
                request["index"].as_u64().unwrap_or(0) as u32,
            ),
            "watch_spender" => self.watch_spender(
                coin_of(request)?,
                &text(request, "address")?,
                request["on"].as_bool().unwrap_or(true),
            ),
            "revoke" => self.revoke(
                coin_of(request)?,
                request["index"].as_u64().unwrap_or(0) as u32,
                &text(request, "token")?,
                &text(request, "spender")?,
            ),
            "toggle_frozen" => self.toggle_frozen(coin_of(request)?, &text(request, "id")?),
            // сид-фраза открытого кошелька: только после PIN или мастер-пароля
            "seed" => self.seed(
                request["secret"]
                    .as_str()
                    .map(keywarden_core::secret::Secret::new),
                request["by_pin"].as_bool().unwrap_or(true),
            ),
            "copy_seed" => self.copy_seed(),
            // настройки кошелька и то, что он передаёт в настройки Keywarden
            "settings" => Ok(self.settings()),
            "set_setting" => self.set_setting(request),
            "show_network" => {
                self.show_network(coin_of(request)?, request["on"].as_bool().unwrap_or(true))
            }
            "set_server" => self.set_server(
                coin_of(request)?,
                &text(request, "url")?,
                request["history"].as_bool().unwrap_or(false),
            ),
            "ping_servers" => self.ping_servers(coin_of(request)?),
            "new_identity" => self.new_identity(),
            "unfreeze_all" => self.unfreeze_all(),
            "set_look" => self.set_look(
                request["color"].as_u64().unwrap_or(0) as usize,
                request["icon"].as_str().unwrap_or_default(),
            ),
            "rename_wallet" => self.rename_wallet(&text(request, "title")?),
            "delete_wallet" => self.delete_wallet(),
            "set_keywarden_prefs" => self.set_keywarden_prefs(request),
            // новый кошелёк: создать фразу, проверить введённое, сохранить запись
            "generate" => self.generate(request["words"].as_u64().unwrap_or(12)),
            "forget_generated" => self.forget_generated(),
            "check_seed" => Ok(create::check_json(&text(request, "text")?)),
            "create_wallet" => self.create_wallet(request),
            // операции сети: окно просит их, когда открыт экран монеты
            "activity" => {
                let coin = coin_of(request)?;
                let again = request["again"].as_bool().unwrap_or(false);
                self.request_activity(coin, again);
                Ok(json!({}))
            }
            // свой токен по адресу контракта: название и точность спрашиваются у сети
            "add_token" => self.add_token(coin_of(request)?, &text(request, "contract")?),
            "remove_token" => self.remove_token(coin_of(request)?, &text(request, "contract")?),
            "qr" => {
                let (size, cells) = keywarden_core::totp::qr_matrix_strong(&text(request, "text")?)
                    .ok_or_else(|| tr!("текст не помещается в QR-код").to_string())?;
                let cells: String = cells
                    .iter()
                    .map(|dark| if *dark { '1' } else { '0' })
                    .collect();
                Ok(json!({"size": size, "cells": cells}))
            }
            other => Err(tr!("неизвестный запрос {name}", name = other).to_string()),
        }
    }

    /// Общее состояние: Tor, тестовые сети, показываемые сети.
    fn overview(&self) -> Value {
        let state = self.state();
        let config = &state.config;
        json!({
            "tor": self.tor_json(),
            "testnet": config.testnet,
            "fiat": config.fiat,
            "hide_balances": config.hide_balances,
            // показывать в списке и сети без монет
            "show_empty": config.show_empty,
            "wallet": state.wallet,
            "coins": Coin::ALL.into_iter().filter(|c| visible(config, *c)).map(|c| json!({
                "id": c.id(),
                "name": c.label(),
                "symbol": chains::symbol(c),
            })).collect::<Vec<_>>(),
        })
    }

    fn wallets(&self) -> Result<Value, String> {
        let request = Request::Search {
            query: String::new(),
            limit: 500,
            filter: Filter {
                kind: Some(EntryKind::CryptoWallet),
                ..Default::default()
            },
        };
        match (self.0.daemon)(&request)? {
            Response::Entries { entries } => Ok(json!({
                // папка записи в базе: по ней окно собирает кошельки в группы
                "wallets": entries
                    .iter()
                    .enumerate()
                    .map(|(at, e)| {
                        let mut wallet = self.look(&e.id, at);
                        wallet["id"] = json!(e.id);
                        wallet["title"] = json!(e.title);
                        wallet["group"] = json!(e.group);
                        wallet
                    })
                    .collect::<Vec<_>>(),
            })),
            _ => Err(tr!("неожиданный ответ Keywarden").to_string()),
        }
    }

    /// Метки своих адресов и адресаты лежат полями записи кошелька: читаем их вместе с
    /// открытием. Без них кошелёк работает, поэтому ошибка чтения не мешает остальному.
    fn load_labels(&self, wallet: &str) {
        let request = Request::Get {
            id: wallet.into(),
            reveal: false,
        };
        if let Ok(Response::Entry { entry }) = (self.0.daemon)(&request) {
            let mut state = self.state();
            state.labels = entry
                .fields
                .iter()
                .filter_map(|f| parse_label(&f.name, f.value.as_ref()?.expose()))
                .collect();
            state.contacts = entry
                .fields
                .iter()
                .filter_map(|f| contacts::parse(&f.name, f.value.as_ref()?.expose()))
                .collect();
        }
    }

    /// Сохранить метку адреса; пустая метка убирает её. Метка видна только владельцу
    /// и хранится в базе, в записи кошелька.
    fn set_label(&self, coin: Coin, address: &str, label: &str) -> Result<Value, String> {
        let (wallet, test) = {
            let state = self.state();
            (state.wallet.clone(), state.config.testnet)
        };
        let wallet = wallet.ok_or_else(|| tr!("кошелёк не выбран").to_string())?;
        let net = label_net(coin, test);
        let name = format!("{LABEL}{net}:{address}");
        let patch = if label.is_empty() {
            EntryPatch {
                remove: vec![name],
                ..Default::default()
            }
        } else {
            EntryPatch {
                set: vec![FieldSet {
                    name,
                    value: label.to_string().into(),
                    protected: Some(false),
                }],
                ..Default::default()
            }
        };
        (self.0.daemon)(&Request::Update {
            id: wallet.clone(),
            patch,
        })?;
        // сеть заново не спрашиваем: правим метку в последнем сообщении и шлём его ещё раз
        let again = {
            let mut state = self.state();
            let key = (net, address.to_string());
            if label.is_empty() {
                state.labels.remove(&key);
            } else {
                state.labels.insert(key, label.into());
            }
            state.last.get_mut(&coin).map(|body| {
                for a in body["addresses"].as_array_mut().into_iter().flatten() {
                    if a["address"] == address {
                        a["label"] = if label.is_empty() {
                            Value::Null
                        } else {
                            label.into()
                        };
                    }
                }
                body.clone()
            })
        };
        if let Some(mut body) = again {
            body["wallet"] = wallet.into();
            body["coin"] = coin.id().into();
            self.event("network", body);
        }
        Ok(json!({}))
    }

    /// Поменять выбор по сети (вид адреса, счёт, число адресов) и спросить сеть заново.
    fn set_prefs(&self, coin: Coin, change: impl FnOnce(&mut CoinPrefs)) -> Result<Value, String> {
        {
            let mut state = self.state();
            let wallet = state
                .wallet
                .clone()
                .ok_or_else(|| tr!("кошелёк не выбран").to_string())?;
            state.config.set_coin(&wallet, coin.id(), change);
            state.config.save();
        }
        self.refresh(Some(coin));
        Ok(json!({}))
    }

    /// Курсы нужны всем сетям сразу: спрашиваем один раз, остальные потоки ждут ответа.
    /// Неудача запоминается пустым списком: стоимость просто не показывается.
    fn ensure_rates(&self, config: &Config) {
        if config.fiat.is_empty() || config.testnet {
            return;
        }
        let _one = self.0.rates_once.lock().unwrap_or_else(|p| p.into_inner());
        if self
            .state()
            .rates
            .as_ref()
            .is_some_and(|(fiat, _)| *fiat == config.fiat)
        {
            return;
        }
        let (found, stables) = rates::load(&*self.0.tor, &config.fiat).unwrap_or_default();
        let mut state = self.state();
        state.rates = Some((config.fiat.clone(), found));
        state.stables = stables;
    }

    /// Спросить сети открытого кошелька заново: все или одну. Каждая сеть идёт своим потоком
    /// и сообщает о себе событиями `network`.
    fn refresh(&self, only: Option<Coin>) {
        let mut state = self.state();
        let Some(wallet) = state.wallet.clone() else {
            return;
        };
        let config = state.config.clone();
        for coin in Coin::ALL
            .into_iter()
            .filter(|c| visible(&config, *c) && only.is_none_or(|o| o == *c))
        {
            let generation = {
                let generation = state.generation.entry(coin).or_default();
                *generation += 1;
                *generation
            };
            let ticket = Ticket {
                epoch: state.epoch,
                coin,
                generation,
            };
            let (service, wallet, config) = (self.clone(), wallet.clone(), config.clone());
            std::thread::spawn(move || service.load_network(&wallet, &config, ticket));
        }
    }

    fn stale(&self, ticket: Ticket) -> bool {
        let state = self.state();
        state.epoch != ticket.epoch
            || state.generation.get(&ticket.coin) != Some(&ticket.generation)
    }

    /// Сообщить окну о сети. Сообщение запоминается: по нему потом правится метка адреса.
    fn network_event(&self, wallet: &str, ticket: Ticket, mut body: Value) {
        if self.stale(ticket) {
            return;
        }
        {
            let mut state = self.state();
            let prefs = state.config.coin(wallet, ticket.coin.id());
            merge(
                &mut body,
                prefs_json(ticket.coin, &prefs, state.config.testnet),
            );
            state.last.insert(ticket.coin, body.clone());
        }
        body["wallet"] = wallet.into();
        body["coin"] = ticket.coin.id().into();
        self.event("network", body);
    }

    /// Дополнить уже отправленное сообщение о сети: токены и операции приходят позже баланса.
    fn network_patch(&self, wallet: &str, ticket: Ticket, patch: Value) {
        if self.stale(ticket) {
            return;
        }
        if let Some(last) = self.state().last.get_mut(&ticket.coin) {
            merge(last, patch.clone());
        }
        let mut body = patch;
        body["wallet"] = wallet.into();
        body["coin"] = ticket.coin.id().into();
        self.event("network", body);
    }

    /// Токены на адресах сети. Идёт следом за балансом в том же потоке.
    fn load_tokens(&self, wallet: &str, config: &Config, ticket: Ticket, scan: &Scan) {
        let coin = ticket.coin;
        let test = config.testnet;
        let saved: Vec<Saved> = config
            .tokens
            .get(&chains::server_key(coin, test))
            .cloned()
            .unwrap_or_default();
        let addresses: Vec<String> = scan
            .found
            .addresses
            .iter()
            .map(|a| a.address.clone())
            .collect();
        let loaded = tokens::load_all(
            &*self.0.tor,
            coin,
            test,
            &scan.server,
            &addresses,
            &saved,
            indexer(config, coin).as_deref(),
        );
        let patch = match loaded {
            Ok(held) => {
                let mut patch = tokens_json(&held, config.hide_balances);
                patch["tokens_state"] = "ready".into();
                patch
            }
            Err(e) => json!({"tokens_state": "failed", "tokens_error": e}),
        };
        self.network_patch(wallet, ticket, patch);
    }

    /// Спросить операции сети, если их ещё нет (`again`: спросить заново).
    fn request_activity(&self, coin: Coin, again: bool) {
        let (wallet, config, ticket, scan, known) = {
            let state = self.state();
            let known = state
                .last
                .get(&coin)
                .is_some_and(|l| matches!(l["activity_state"].as_str(), Some("ready" | "loading")));
            (
                state.wallet.clone(),
                state.config.clone(),
                Ticket {
                    epoch: state.epoch,
                    coin,
                    generation: state.generation.get(&coin).copied().unwrap_or(0),
                },
                state.scans.get(&coin).cloned(),
                known,
            )
        };
        // без баланса спрашивать не о чем: адреса и номера транзакций берутся из обхода
        let (Some(wallet), Some(scan)) = (wallet, scan) else {
            return;
        };
        if known && !again {
            return;
        }
        self.network_patch(&wallet, ticket, json!({"activity_state": "loading"}));
        let service = self.clone();
        std::thread::spawn(move || {
            let patch = match service.load_activity(&config, coin, &scan, &wallet) {
                Ok(moves) => json!({"activity_state": "ready", "activity": moves}),
                Err(Reason::Off(why)) => json!({"activity_state": "off", "activity_error": why}),
                Err(Reason::Failed(e)) => json!({"activity_state": "failed", "activity_error": e}),
            };
            service.network_patch(&wallet, ticket, patch);
        });
    }

    fn load_activity(
        &self,
        config: &Config,
        coin: Coin,
        scan: &Scan,
        wallet: &str,
    ) -> Result<Value, Reason> {
        let test = config.testnet;
        if chains::many_addresses(coin) {
            // номера транзакций адресов знает только сервер Electrum
            if !electrum::is_electrum(&scan.server) {
                return Err(Reason::Off(
                    tr!("Операции этой сети показывает только сервер Electrum: его выбирают в настройках сети").to_string(),
                ));
            }
            let query = chains::Query {
                server: &scan.server,
                coin,
                kind: scan.kind,
                test,
                xpub: scan.xpub.as_deref(),
                addresses: &[],
            };
            let entries =
                history::load(&*self.0.tor, &query, &scan.found).map_err(Reason::Failed)?;
            let own = config.sent.get(&btc_send::sent_key(coin, test, wallet));
            let body = entries_json(&entries, coin, test, own.map_or(&[][..], |l| &l[..]));
            self.state().history.insert(coin, entries);
            return Ok(body);
        }
        let Some(server) = indexer(config, coin) else {
            return Err(Reason::Off(if config.indexers {
                tr!("У этой сети нет открытого сервера истории").to_string()
            } else {
                tr!("Запросы к серверам истории выключены в настройках").to_string()
            }));
        };
        let mut all = vec![];
        for a in &scan.found.addresses {
            all.extend(
                activity::load(&*self.0.tor, coin, test, &server, &a.address)
                    .map_err(Reason::Failed)?,
            );
        }
        all.sort_by_key(|m| std::cmp::Reverse(m.time));
        let mut body = moves_json(&all);
        self.state().moves.insert(coin, all);
        self.mark_lookalikes(coin, &mut body);
        Ok(body)
    }

    /// Добавить свой токен: сеть подтверждает, что по адресу контракта он есть.
    fn add_token(&self, coin: Coin, contract: &str) -> Result<Value, String> {
        if !has_tokens(coin) {
            return Err(tr!("у этой сети нет токенов").to_string());
        }
        let contract = tokens::normal_contract(coin, contract)?;
        let (config, scan) = {
            let state = self.state();
            (state.config.clone(), state.scans.get(&coin).cloned())
        };
        let server = scan
            .map(|s| s.server)
            .ok_or_else(|| tr!("сначала дождитесь баланса сети").to_string())?;
        let saved = tokens::describe(&*self.0.tor, coin, &server, &contract)?;
        let key = chains::server_key(coin, config.testnet);
        {
            let mut state = self.state();
            let list = state.config.tokens.entry(key).or_default();
            if !list.iter().any(|t| t.contract == saved.contract) {
                list.push(saved.clone());
            }
            state.config.save();
        }
        self.refresh(Some(coin));
        Ok(json!({"symbol": saved.symbol}))
    }

    fn remove_token(&self, coin: Coin, contract: &str) -> Result<Value, String> {
        {
            let mut state = self.state();
            let key = chains::server_key(coin, state.config.testnet);
            if let Some(list) = state.config.tokens.get_mut(&key) {
                list.retain(|t| t.contract != contract);
            }
            state.config.save();
        }
        self.refresh(Some(coin));
        Ok(json!({}))
    }

    fn account(
        &self,
        wallet: &str,
        coin: Coin,
        config: &Config,
        account: u32,
    ) -> Result<Account, String> {
        let prefs = config.coin(wallet, coin.id());
        let request = Request::WalletAccount {
            id: wallet.into(),
            coin: coin.id().into(),
            network: if config.testnet { "testnet" } else { "bitcoin" }.into(),
            script: chains::script_id(chains::script(coin, &prefs.script)).into(),
            account,
        };
        match (self.0.daemon)(&request)? {
            Response::WalletAccount {
                xpub,
                address,
                fingerprint,
                path,
                watch,
            } => Ok(Account {
                listed: watch
                    .as_ref()
                    .filter(|_| xpub.is_none())
                    .map(|w| w.addresses.clone()),
                watch: watch.as_ref().is_some_and(|w| !w.key),
                key: watch.as_ref().is_some_and(|w| w.key),
                xpub,
                address,
                fingerprint,
                path,
            }),
            _ => Err(tr!("неожиданный ответ Keywarden").to_string()),
        }
    }

    /// Одна сеть кошелька: открытый ключ от Keywarden, затем баланс через Tor.
    fn load_network(&self, wallet: &str, config: &Config, ticket: Ticket) {
        let coin = ticket.coin;
        let prefs = config.coin(wallet, coin.id());
        let test = config.testnet;
        let count = prefs.addresses.max(1);
        // у Solana каждый адрес это отдельный счёт: спрашиваем столько, сколько показываем
        let asked: Result<Vec<Account>, String> = if coin == Coin::Sol {
            (0..count)
                .map(|i| self.account(wallet, coin, config, i))
                .collect()
        } else {
            self.account(wallet, coin, config, prefs.account)
                .map(|a| vec![a])
        };
        let accounts = match asked {
            Ok(accounts) => accounts,
            Err(e) => {
                return self.network_event(wallet, ticket, json!({"state": "failed", "error": e}));
            }
        };
        let first = &accounts[0];
        let about = json!({
            "address": first.address,
            "path": first.path,
            "watch": first.watch,
        });
        let mut waiting = about.clone();
        waiting["state"] = "loading".into();
        self.network_event(wallet, ticket, waiting);
        // без Tor в сеть не ходим: ждём его, пока этот опрос ещё нужен
        while !self.0.tor.ready() {
            if self.stale(ticket) || matches!(self.0.tor.status(), Status::Failed(_)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        let addresses = if chains::many_addresses(coin) {
            Some(vec![])
        } else if coin == Coin::Sol {
            Some(accounts.iter().map(|a| a.address.clone()).collect())
        } else if let Some(listed) = &first.listed {
            Some(listed.clone())
        } else {
            first
                .xpub
                .as_deref()
                .and_then(|xpub| derive_listed(xpub, coin, count, test))
        };
        let server = config
            .servers
            .get(&chains::server_key(coin, test))
            .cloned()
            .unwrap_or_else(|| chains::default_server(coin, test).into());
        // у ключа и наблюдения пути вывода нет
        let base = (!first.key && !first.watch).then_some(first.path.as_str());
        // у наблюдаемого ypub или zpub вид адресов задан самим ключом
        let kind = first
            .xpub
            .as_deref()
            .filter(|_| first.watch)
            .and_then(|x| keywarden_core::wallet_derive::parse_xpub(x).ok())
            .and_then(|k| k.script)
            .unwrap_or_else(|| chains::script(coin, &prefs.script));
        let body_of = |found: &Found, price: Option<(&str, f64)>| {
            let state = self.state();
            let mut body = found_json(
                found,
                coin,
                test,
                price,
                &Extra {
                    base,
                    labels: &state.labels,
                    hide: config.hide_balances,
                },
            );
            merge(&mut body, about.clone());
            body
        };
        let found = addresses
            .ok_or_else(|| tr!("неожиданный ответ Keywarden").to_string())
            .and_then(|addresses| {
                let query = chains::Query {
                    server: &server,
                    coin,
                    kind,
                    test,
                    xpub: first.xpub.as_deref(),
                    addresses: &addresses,
                };
                let progress = chains::Progress::default();
                // обход через Tor идёт долго: уже проверенные адреса окно видит сразу
                std::thread::scope(|scope| {
                    let job = scope.spawn(|| chains::find(&*self.0.tor, &query, &progress));
                    let mut seen = 0;
                    while !job.is_finished() {
                        std::thread::sleep(Duration::from_millis(500));
                        let partial = progress.partial();
                        if partial.addresses.len() != seen && !job.is_finished() {
                            seen = partial.addresses.len();
                            let mut body = body_of(&partial, None);
                            body["state"] = "loading".into();
                            // сумма ещё не вся: прятать сеть как пустую рано
                            body["empty"] = false.into();
                            self.network_event(wallet, ticket, body);
                        }
                    }
                    job.join()
                        .unwrap_or_else(|_| Err(tr!("обход сети прервался").to_string()))
                })
            });
        if self.stale(ticket) {
            return;
        }
        if found.is_ok() {
            self.ensure_rates(config);
        }
        let scan = found.as_ref().ok().map(|found| Scan {
            found: found.clone(),
            xpub: first.xpub.clone(),
            fingerprint: first.fingerprint.clone(),
            path: first.path.clone(),
            kind,
            server: server.clone(),
            watch: first.watch,
        });
        let body = match found {
            Ok(found) => {
                let rates = self.state().rates.clone();
                let price = rates.as_ref().and_then(|(fiat, rates)| {
                    (!config.hide_balances && *fiat == config.fiat)
                        .then(|| rates.get(&coin).map(|p| (fiat.as_str(), *p)))
                        .flatten()
                });
                let mut body = body_of(&found, price);
                body["state"] = "ready".into();
                body
            }
            Err(e) => {
                let mut body = about.clone();
                body["state"] = "failed".into();
                body["error"] = e.into();
                body
            }
        };
        self.network_event(wallet, ticket, body);
        if let Some(scan) = scan {
            if self.stale(ticket) {
                return;
            }
            self.state().scans.insert(coin, scan.clone());
            if has_tokens(coin) {
                self.load_tokens(wallet, config, ticket, &scan);
            }
        }
    }
}

/// Почему операций нет: их здесь не бывает (выключено, нет сервера) или сеть не ответила.
enum Reason {
    Off(String),
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chains::Address;

    #[test]
    fn balance_for_the_window_keeps_exact_units_and_picks_a_receive_address() {
        let address = |index: u32, units: u128, used: bool| Address {
            chain: 0,
            index,
            address: format!("addr{index}"),
            units,
            used,
            txs: vec![],
        };
        let none = HashMap::new();
        let plain = Extra {
            base: None,
            labels: &none,
            hide: false,
        };
        // больше 2^53: числом JSON такая сумма прошла бы с потерей точности
        let big = 123_456_789_012_345_678_901u128;
        let found = Found {
            units: big,
            addresses: vec![address(0, big, true), address(1, 0, false)],
        };
        let v = found_json(&found, Coin::Eth, false, None, &plain);
        assert_eq!(v["units"], big.to_string());
        assert_eq!(v["receive"], "addr1");
        assert_eq!(v["addresses"][0]["used"], true);
        assert!(v["fiat"].is_null());
        assert_eq!(v["empty"], false);
        // стоимость числом идёт только вместе с курсом
        assert!(v["fiat_value"].is_null());
        let priced = found_json(&found, Coin::Eth, false, Some(("usd", 2000.0)), &plain);
        assert!((priced["fiat_value"].as_f64().unwrap() - 246_913.578).abs() < 0.01);
        // все адреса заняты: принимаем на первый адрес приёма
        let found = Found {
            units: 5,
            addresses: vec![address(0, 5, true)],
        };
        assert_eq!(
            found_json(&found, Coin::Eth, false, None, &plain)["receive"],
            "addr0"
        );
    }

    #[test]
    fn requests_name_their_mistakes() {
        assert!(text(&json!({"wallet": 5}), "wallet").is_err());
        assert_eq!(coin_of(&json!({"coin": "tron"})).unwrap(), Coin::Tron);
        assert!(coin_of(&json!({"coin": "nope"})).is_err());
    }

    #[test]
    fn hidden_and_testless_networks_are_not_shown() {
        let mut config = Config {
            hidden: vec!["ltc".into()],
            ..Default::default()
        };
        assert!(visible(&config, Coin::Btc));
        assert!(!visible(&config, Coin::Ltc));
        // у Dogecoin нет тестовой сети: в тестовом режиме его не показываем
        config.testnet = true;
        assert!(!visible(&config, Coin::Doge));
    }

    #[test]
    fn addresses_carry_paths_and_labels() {
        let found = Found {
            units: 7,
            addresses: vec![Address {
                chain: 1,
                index: 4,
                address: "bc1qchange".into(),
                units: 7,
                used: true,
                txs: vec![],
            }],
        };
        let mut labels = HashMap::new();
        labels.insert(
            ("btc".to_string(), "bc1qchange".to_string()),
            "аренда".to_string(),
        );
        // метка тестовой сети к адресу основной не относится
        labels.insert(
            ("tbtc".to_string(), "bc1qchange".to_string()),
            "не та".to_string(),
        );
        let extra = Extra {
            base: Some("84'/0'/0'"),
            labels: &labels,
            hide: false,
        };
        let v = found_json(&found, Coin::Btc, false, None, &extra);
        assert_eq!(v["addresses"][0]["path"], "m/84'/0'/0'/1/4");
        assert_eq!(v["addresses"][0]["label"], "аренда");
        assert_eq!(v["addresses"][0]["funded"], true);
        // скрытые балансы: ни суммы, ни стоимости, а адреса и метки на месте
        let hidden = found_json(
            &found,
            Coin::Btc,
            false,
            Some(("usd", 50_000.0)),
            &Extra {
                base: None,
                labels: &labels,
                hide: true,
            },
        );
        assert_eq!(hidden["text"], "•••• BTC");
        assert!(hidden["fiat"].is_null() && hidden["fiat_value"].is_null());
        assert_eq!(hidden["addresses"][0]["text"], "•••• BTC");
        assert_eq!(hidden["addresses"][0]["label"], "аренда");
        // у ключа и наблюдения пути нет; у Solana номер адреса это номер счёта
        assert_eq!(address_path(Coin::Btc, None, 0, 0), None);
        assert_eq!(
            address_path(Coin::Sol, Some("44'/501'/0'/0'"), 0, 3).unwrap(),
            "m/44'/501'/3'/0'"
        );
    }

    #[test]
    fn operations_for_the_window_carry_sign_and_order() {
        let moves = [activity::Move {
            txid: "abc".into(),
            time: 0,
            delta: -1_500_000,
            asset: "USDT".into(),
            decimals: 6,
            peer: "T...".into(),
            failed: true,
        }];
        let v = moves_json(&moves);
        assert_eq!(v[0]["text"], "−1.5 USDT");
        assert_eq!(
            (v[0]["incoming"].clone(), v[0]["failed"].clone()),
            (false.into(), true.into())
        );
        // сервер времени не сообщил: строка пустая, а не 1970 год
        assert_eq!(v[0]["when"], "");
        let entry = |txid: &str, height: i32, delta: i64| history::Entry {
            txid: txid.into(),
            height,
            delta,
            spent: vec![],
            received: vec![],
            outs: vec![],
        };
        let v = entries_json(
            &[
                entry("old", 100, 5_000),
                entry("new", 200, -700),
                entry("wait", 0, 300),
            ],
            Coin::Btc,
            false,
            &["new".to_string()],
        );
        let order: Vec<&str> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["txid"].as_str().unwrap())
            .collect();
        assert_eq!(order, ["wait", "new", "old"]);
        assert_eq!(v[0]["pending"], true);
        assert_eq!(v[1]["text"], "−0.000007 BTC");
        assert_eq!(v[2]["incoming"], true);
        assert_eq!(
            (v[1]["own"].as_bool(), v[0]["own"].as_bool()),
            (Some(true), Some(false))
        );
    }

    #[test]
    fn tokens_for_the_window_hide_unknown_ones_on_addresses() {
        let row = |symbol: &str, units: u128, origin: Origin| tokens::Row {
            symbol: symbol.into(),
            decimals: 6,
            contract: format!("c-{symbol}"),
            units,
            origin,
        };
        let held: Held = vec![
            (
                "addr1".into(),
                vec![
                    row("USDT", 2_000_000, Origin::Known),
                    row("SCAM", 9, Origin::Unknown),
                ],
            ),
            ("addr2".into(), vec![row("USDT", 500_000, Origin::Known)]),
        ];
        let v = tokens_json(&held, false);
        // скрытые балансы: вместо числа точки, название остаётся
        assert_eq!(
            tokens_json(&held, true)["tokens_by_address"]["addr2"],
            "•••• USDT"
        );
        let usdt = v["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["symbol"] == "USDT")
            .unwrap();
        // сумма по всем адресам; точное число строкой
        assert_eq!(
            (usdt["units"].clone(), usdt["text"].clone()),
            ("2500000".into(), "2.5 USDT".into())
        );
        assert_eq!(v["tokens_by_address"]["addr1"], "2 USDT");
        assert_eq!(v["tokens_by_address"]["addr2"], "0.5 USDT");
    }

    #[test]
    fn history_server_obeys_the_switch() {
        let mut config = Config {
            indexers: true,
            ..Default::default()
        };
        assert!(indexer(&config, Coin::Eth).is_some());
        // у Bitcoin открытого сервера истории нет: её отдаёт Electrum
        assert!(indexer(&config, Coin::Btc).is_none());
        config.history_servers.insert(
            chains::server_key(Coin::Eth, false),
            "https://own.example".into(),
        );
        assert_eq!(indexer(&config, Coin::Eth).unwrap(), "https://own.example");
        config.indexers = false;
        assert!(indexer(&config, Coin::Eth).is_none());
    }

    #[test]
    fn label_fields_are_told_from_other_fields() {
        assert_eq!(
            parse_label("label:tbtc:tb1qabc", "за сервер"),
            Some((("tbtc".into(), "tb1qabc".into()), "за сервер".into()))
        );
        assert_eq!(parse_label("contact:btc:Иван", "bc1q"), None);
        assert_eq!(parse_label("label:без-адреса", "x"), None);
        assert_eq!(label_net(Coin::Tron, true), "ttron");
    }

    #[test]
    fn choice_for_the_window_names_the_script_only_where_it_exists() {
        let prefs = CoinPrefs {
            script: "nested".into(),
            account: 2,
            addresses: 0,
        };
        let btc = prefs_json(Coin::Btc, &prefs, false);
        assert_eq!(
            (btc["many"].clone(), btc["scripts"].clone()),
            (true.into(), true.into())
        );
        assert_eq!(btc["script"], "nested");
        assert_eq!(btc["account"], 2);
        // меньше одного адреса не бывает
        assert_eq!(btc["count"], 1);
        assert!(btc["faucet"].is_null());
        let eth = prefs_json(Coin::Eth, &prefs, false);
        assert_eq!(
            (eth["many"].clone(), eth["scripts"].clone()),
            (false.into(), false.into())
        );
    }
}
