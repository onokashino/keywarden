//! Балансы по сетям. Запросы блокирующие и идут только через клиент из `tor`.
//!
//! Серверы по умолчанию публичные: они видят адреса, о которых их спрашивают, но не IP.

use keywarden_core::tr;
use keywarden_core::wallet_derive::{Coin, Script, parse_xpub};
use serde_json::{Value, json};

pub fn symbol(coin: Coin) -> &'static str {
    match coin {
        Coin::Btc => "BTC",
        Coin::Ltc => "LTC",
        Coin::Doge => "DOGE",
        Coin::Eth => "ETH",
        Coin::Bnb => "BNB",
        Coin::Sol => "SOL",
        Coin::Tron => "TRX",
    }
}

pub fn decimals(coin: Coin) -> u32 {
    match coin {
        Coin::Btc | Coin::Ltc | Coin::Doge => 8,
        Coin::Eth | Coin::Bnb => 18,
        Coin::Sol => 9,
        Coin::Tron => 6,
    }
}

/// Вид адреса сети: выбранный человеком, иначе обычный для неё.
pub fn script(coin: Coin, chosen: &str) -> Script {
    match (coin.has_scripts(), chosen) {
        (true, "nested") => Script::Nested,
        (true, "legacy") => Script::Legacy,
        (true, _) => Script::Segwit,
        _ => Script::Legacy,
    }
}

pub fn script_id(s: Script) -> &'static str {
    match s {
        Script::Segwit => "segwit",
        Script::Nested => "nested",
        Script::Legacy => "legacy",
    }
}

/// У этих сетей каждый платёж идёт на новый адрес, а баланс собирается обходом адресов.
pub fn many_addresses(coin: Coin) -> bool {
    matches!(coin, Coin::Btc | Coin::Ltc | Coin::Doge)
}

/// Сервер сети по умолчанию. `test`: её тестовая сеть.
pub fn default_server(coin: Coin, test: bool) -> &'static str {
    match (coin, test) {
        (Coin::Btc, false) => "ssl://electrum.blockstream.info:50002",
        (Coin::Btc, true) => "ssl://blackie.c3-soft.com:57010",
        (Coin::Ltc, false) => "https://litecoinspace.org/api",
        (Coin::Ltc, true) => "https://litecoinspace.org/testnet/api",
        (Coin::Doge, _) => "https://api.blockcypher.com/v1/doge/main",
        (Coin::Eth, false) => "https://ethereum-rpc.publicnode.com",
        (Coin::Eth, true) => "https://ethereum-sepolia-rpc.publicnode.com",
        (Coin::Bnb, false) => "https://bsc-rpc.publicnode.com",
        (Coin::Bnb, true) => "https://bsc-testnet-rpc.publicnode.com",
        (Coin::Sol, false) => "https://solana-rpc.publicnode.com",
        (Coin::Sol, true) => "https://api.devnet.solana.com",
        (Coin::Tron, false) => "https://tron-rpc.publicnode.com",
        (Coin::Tron, true) => "https://nile.trongrid.io",
    }
}

/// Открытые серверы сети, которым не нужен ключ: из них человек выбирает в окне «Сервер».
/// Первым идёт сервер по умолчанию. Все говорят на том же языке, что и он, либо на втором,
/// который кошелёк понимает у этой сети (Electrum или обозреватель).
pub fn known_servers(coin: Coin, test: bool) -> Vec<&'static str> {
    let more: &[&str] = match (coin, test) {
        (Coin::Btc, false) => &[
            "https://blockstream.info/api",
            "https://mempool.space/api",
            "ssl://electrum.emzy.de:50002",
        ],
        (Coin::Btc, true) => &[
            "https://mempool.space/testnet4/api",
            "https://blockstream.info/testnet4/api",
        ],
        (Coin::Eth, false) => &["https://eth.drpc.org", "https://1rpc.io/eth"],
        (Coin::Eth, true) => &["https://1rpc.io/sepolia"],
        (Coin::Bnb, false) => &[
            "https://bsc-dataseed.binance.org",
            "https://bsc.drpc.org",
            "https://1rpc.io/bnb",
        ],
        (Coin::Bnb, true) => &[
            "https://data-seed-prebsc-1-s1.binance.org:8545",
            "https://bsc-testnet.drpc.org",
        ],
        (Coin::Sol, false) => &["https://api.mainnet-beta.solana.com"],
        (Coin::Tron, false) => &["https://api.trongrid.io"],
        _ => &[],
    };
    let mut list = vec![default_server(coin, test)];
    list.extend(more);
    list
}

/// Спросить у сервера самое простое, что он обязан знать (номер последнего блока), и
/// замерить, сколько это заняло, в миллисекундах. Запрос идёт тем же путём, что и все
/// остальные, поэтому время честное: вместе с Tor.
pub fn ping(net: &dyn Net, coin: Coin, server: &str) -> Result<u64, String> {
    let started = std::time::Instant::now();
    let base = server.trim_end_matches('/');
    if crate::electrum::is_electrum(server) {
        crate::electrum::connect(net, server, 0)?;
    } else {
        match coin {
            Coin::Btc | Coin::Ltc => {
                let height = get_text(net, server, &format!("{base}/blocks/tip/height"))?;
                height.trim().parse::<u64>().map_err(|_| unexpected())?;
            }
            Coin::Doge => {
                let info = get_json(net, server, base)?;
                info["height"].as_u64().ok_or_else(unexpected)?;
            }
            Coin::Eth | Coin::Bnb => {
                rpc(
                    net,
                    server,
                    server,
                    "eth_blockNumber",
                    serde_json::json!([]),
                )?;
            }
            Coin::Sol => {
                rpc(net, server, server, "getSlot", serde_json::json!([]))?;
            }
            Coin::Tron => {
                let block = post_json(
                    net,
                    server,
                    &format!("{base}/wallet/getnowblock"),
                    serde_json::json!({}),
                )?;
                if !block["block_header"].is_object() {
                    return Err(unexpected());
                }
            }
        }
    }
    Ok(started.elapsed().as_millis() as u64)
}

/// Тестовая сеть монеты: название. У Dogecoin публичного сервера такой сети нет.
pub fn test_network(coin: Coin) -> Option<&'static str> {
    match coin {
        Coin::Btc => Some("Testnet4"),
        Coin::Ltc => Some("Litecoin Testnet"),
        Coin::Doge => None,
        Coin::Eth => Some("Sepolia"),
        Coin::Bnb => Some("BSC Testnet"),
        Coin::Sol => Some("Devnet"),
        Coin::Tron => Some("Nile"),
    }
}

/// Кран тестовой сети: сайт, который бесплатно раздаёт её монеты. Все краны просят
/// капчу или вход, поэтому раздать монеты из самого кошелька нельзя.
pub fn faucet(coin: Coin) -> Option<&'static str> {
    match coin {
        Coin::Btc => Some("https://coinfaucet.eu/en/btc-testnet4/"),
        Coin::Ltc => Some("https://cypherfaucet.com/ltc-testnet"),
        Coin::Doge => None,
        Coin::Eth => Some("https://sepolia-faucet.pk910.de"),
        Coin::Bnb => Some("https://www.bnbchain.org/en/testnet-faucet"),
        Coin::Sol => Some("https://faucet.solana.com"),
        Coin::Tron => Some("https://nileex.io/join/getJoinPage"),
    }
}

/// Ключ настройки «свой сервер»: у тестовой сети он отдельный.
pub fn server_key(coin: Coin, test: bool) -> String {
    if test {
        format!("{}:test", coin.id())
    } else {
        coin.id().into()
    }
}

/// Годится ли адрес как сервер этой сети. Через Tor допустим и http: у onion-адресов
/// шифрование своё. Серверы Electrum (ssl://, tcp://) есть только у Bitcoin и Litecoin.
pub fn server_ok(coin: Coin, url: &str) -> bool {
    url.starts_with("https://")
        || url.starts_with("http://")
        || (matches!(coin, Coin::Btc | Coin::Ltc) && crate::electrum::is_electrum(url))
}

/// Запасной сервер того же вида: только пока человек не указал свой.
fn spare_server(coin: Coin, test: bool, server: &str) -> Option<&'static str> {
    (coin == Coin::Btc && test && server == default_server(coin, test))
        .then_some("https://mempool.ninja/testnet4/api")
}

/// Запасной сервер, когда основной по умолчанию не отвечает: обозреватель вместо Electrum.
pub fn fallback_server(coin: Coin, test: bool, server: &str) -> Option<&'static str> {
    (server == default_server(coin, test) && crate::electrum::is_electrum(server)).then_some(
        match (coin, test) {
            (Coin::Btc, false) => "https://blockstream.info/api",
            (Coin::Ltc, false) => "https://litecoinspace.org/api",
            (Coin::Ltc, true) => "https://litecoinspace.org/testnet/api",
            _ => "https://blockstream.info/testnet4/api",
        },
    )
}

/// Что за сервер нужен сети: подсказка в настройках.
pub fn server_kind(coin: Coin) -> &'static str {
    match coin {
        Coin::Btc | Coin::Ltc => "Electrum, Esplora",
        Coin::Doge => "BlockCypher API",
        Coin::Eth | Coin::Bnb => "JSON-RPC",
        Coin::Sol => "Solana RPC",
        Coin::Tron => "TRON HTTP API",
    }
}

/// Сумма в целых монетах: не больше восьми знаков после запятой, без хвостовых нулей.
/// В тестовой сети у названия монеты приставка «t»: эти монеты ничего не стоят.
pub fn amount(units: u128, coin: Coin, test: bool) -> String {
    let d = decimals(coin);
    let base = 10u128.pow(d);
    let frac = format!("{:0width$}", units % base, width = d as usize);
    let frac = frac[..frac.len().min(8)].trim_end_matches('0');
    let t = if test { "t" } else { "" };
    if frac.is_empty() {
        format!("{} {t}{}", units / base, symbol(coin))
    } else {
        format!("{}.{frac} {t}{}", units / base, symbol(coin))
    }
}

/// Один адрес кошелька и что о нём знает сеть.
#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    /// 0 приём, 1 сдача
    pub chain: u32,
    pub index: u32,
    pub address: String,
    pub units: u128,
    /// на адресе была хоть одна операция
    pub used: bool,
    /// номера транзакций адреса и высота блока (0 и меньше: ещё не подтверждена); знает их
    /// только сервер Electrum
    pub txs: Vec<(String, i32)>,
}

/// Что известно о кошельке в одной сети.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Found {
    pub units: u128,
    pub addresses: Vec<Address>,
}

impl Found {
    /// Куда принимать: первый адрес приёма, на который ещё не приходило.
    pub fn receive(&self) -> Option<&Address> {
        self.addresses.iter().find(|a| a.chain == 0 && !a.used)
    }
}

/// Состояние одного адреса: баланс и была ли на нём хоть одна операция.
type Lookup<'a> = &'a (dyn Fn(&str) -> Result<(u128, bool), String> + Sync);

const BATCH: u32 = 10;

/// Ход обхода: сколько адресов проверено и что по ним уже известно. Обход через Tor идёт
/// долго, поэтому найденное показывается сразу, а не когда ответит последний адрес.
#[derive(Default)]
pub struct Progress {
    count: std::sync::atomic::AtomicU32,
    partial: std::sync::Mutex<Found>,
}

impl Progress {
    pub fn new(count: u32) -> Self {
        Self {
            count: count.into(),
            partial: Default::default(),
        }
    }

    pub fn fetch_add(&self, n: u32, order: std::sync::atomic::Ordering) -> u32 {
        self.count.fetch_add(n, order)
    }

    /// Обход начат заново (другая цепочка или сервер): прежнее частичное сбрасывается.
    pub fn store(&self, count: u32, order: std::sync::atomic::Ordering) {
        self.count.store(count, order);
        *self.partial.lock().unwrap_or_else(|p| p.into_inner()) = Found::default();
    }

    /// Ещё один проверенный адрес.
    pub fn note(&self, address: &Address) {
        let mut p = self.partial.lock().unwrap_or_else(|p| p.into_inner());
        p.units += address.units;
        p.addresses.push(address.clone());
    }

    /// Что известно на эту минуту.
    pub fn partial(&self) -> Found {
        self.partial
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

/// Спросить пачку адресов разом: через Tor каждый запрос идёт секунду и дольше.
fn ask(addresses: &[String], lookup: Lookup, done: &Progress) -> Result<Vec<(u128, bool)>, String> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = addresses
            .iter()
            .map(|a| {
                s.spawn(|| {
                    let state = lookup(a);
                    done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    state
                })
            })
            .collect();
        jobs.into_iter()
            .map(|j| j.join().unwrap_or_else(|_| Err(tr!("сбой запроса").into())))
            .collect()
    })
}

/// Обход адресов аккаунта (приём и сдача) до `gap` подряд неиспользованных.
fn scan(
    coin: Coin,
    kind: Script,
    test: bool,
    xpub: &str,
    gap: u32,
    done: &Progress,
    lookup: Lookup,
) -> Result<Found, String> {
    let key = parse_xpub(xpub)?;
    let mut found = Found::default();
    for chain in 0..2 {
        let mut unused = 0;
        let mut start = 0;
        while unused < gap {
            let addresses = (start..start + BATCH)
                .map(|i| key.address_on(coin, kind, chain, i, test))
                .collect::<Result<Vec<_>, _>>()?;
            let states = ask(&addresses, lookup, done)?;
            for (i, (address, (units, used))) in addresses.into_iter().zip(states).enumerate() {
                unused = if used { 0 } else { unused + 1 };
                found.units += units;
                let a = Address {
                    chain,
                    index: start + i as u32,
                    address,
                    units,
                    used,
                    txs: vec![],
                };
                done.note(&a);
                found.addresses.push(a);
            }
            start += BATCH;
        }
    }
    Ok(found)
}

/// Сети с одним адресом на счёт: балансы перечисленных адресов.
fn listed(
    addresses: &[String],
    done: &Progress,
    lookup: &(dyn Fn(&str) -> Result<u128, String> + Sync),
) -> Result<Found, String> {
    let states = ask(addresses, &|a| lookup(a).map(|u| (u, u > 0)), done)?;
    let mut found = Found::default();
    for (i, (address, (units, used))) in addresses.iter().zip(states).enumerate() {
        found.units += units;
        let a = Address {
            chain: 0,
            index: i as u32,
            address: address.clone(),
            units,
            used,
            txs: vec![],
        };
        done.note(&a);
        found.addresses.push(a);
    }
    Ok(found)
}

/// Клиент для запроса: разные ключи дают разные цепочки Tor. `None`, если Tor пропал.
pub type Agents<'a> = &'a (dyn Fn(&str) -> Option<ureq::Agent> + Sync);

/// Выход в сеть. Он один: встроенный Tor.
pub trait Net: Sync {
    /// HTTP-клиент через цепочку с ключом `key`
    fn agent(&self, key: &str) -> Option<ureq::Agent>;
    /// адрес SOCKS и учётные данные цепочки с ключом `key` (для протоколов помимо HTTP)
    fn socks(&self, key: &str) -> Option<crate::tor::Socks>;
}

fn http_error(e: ureq::Error) -> String {
    tracing::debug!("запрос не удался: {e}");
    match e {
        ureq::Error::Status(429, _) => {
            tr!("сервер просит подождать: слишком много запросов").into()
        }
        ureq::Error::Status(code, _) => tr!("сервер ответил ошибкой {code}", code = code),
        ureq::Error::Transport(_) => tr!("нет связи через Tor").into(),
    }
}

/// Запрос с повторами. Каждая попытка идёт новой цепочкой: отказ сервера выходному узлу
/// (лимит запросов, блокировка) или обрыв цепочки лечатся другим узлом.
fn attempt(
    agents: Agents,
    key: &str,
    request: impl Fn(&ureq::Agent) -> Result<ureq::Response, ureq::Error>,
) -> Result<Value, String> {
    serde_json::from_str(&attempt_text(agents, key, request)?).map_err(|_| unexpected())
}

/// То же, но ответ текстом: часть ответов серверов не JSON (транзакция в hex, её номер).
fn attempt_text(
    agents: Agents,
    key: &str,
    request: impl Fn(&ureq::Agent) -> Result<ureq::Response, ureq::Error>,
) -> Result<String, String> {
    const TRIES: u32 = 4;
    // у onion-сервера цепочка одна на всех: запросы по очереди, иначе он отвечает «слишком часто»
    static ONION: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = key
        .ends_with(".onion")
        .then(|| ONION.lock().unwrap_or_else(|p| p.into_inner()));
    let mut last = unexpected();
    for n in 0..TRIES {
        let agent = agents(&format!("{key}#{n}")).ok_or(tr!("нет связи через Tor"))?;
        let started = std::time::Instant::now();
        let reply = request(&agent);
        // журнал: куда ходили и чем кончилось; сам запрос и ответ в него не пишутся
        match &reply {
            Ok(r) => crate::journal::request("→", r.get_url(), started, Ok(())),
            Err(ureq::Error::Status(code, r)) => {
                crate::journal::request("→", r.get_url(), started, Err(&format!("HTTP {code}")))
            }
            Err(e) => crate::journal::note(
                crate::journal::Level::Error,
                format!("no reply · {} ms · {e}", started.elapsed().as_millis()),
            ),
        }
        match reply {
            Ok(r) => return r.into_string().map_err(|e| e.to_string()),
            Err(ureq::Error::Status(code, _)) if !matches!(code, 403 | 429 | 500..=599) => {
                return Err(tr!("сервер ответил ошибкой {code}", code = code));
            }
            Err(e) => {
                // «слишком часто»: сервер считает запросы, пауза нужна заметная
                let slow = matches!(e, ureq::Error::Status(429, _));
                last = http_error(e);
                let pause = if slow { 2500 } else { 400 };
                std::thread::sleep(std::time::Duration::from_millis(pause * u64::from(n + 1)));
            }
        }
    }
    Err(last)
}

// ошибка ureq большая, но живёт только до разбора в `attempt`
#[allow(clippy::result_large_err)]
fn get(agents: Agents, key: &str, url: &str) -> Result<Value, String> {
    attempt(agents, circuit(key, url), |a| a.get(url).call())
}

#[allow(clippy::result_large_err)]
pub fn get_json(net: &dyn Net, key: &str, url: &str) -> Result<Value, String> {
    get(&|k| net.agent(k), key, url)
}

#[allow(clippy::result_large_err)]
pub fn get_text(net: &dyn Net, key: &str, url: &str) -> Result<String, String> {
    attempt_text(&|k| net.agent(k), circuit(key, url), |a| a.get(url).call())
}

/// Запрос, у которого и отказ приходит осмысленным JSON (оценка обмена): тело ответа
/// читается при любом коде. Без повторов: отказ здесь это ответ, а не сбой.
#[allow(clippy::result_large_err)]
pub fn get_json_any(net: &dyn Net, key: &str, url: &str) -> Result<Value, String> {
    let agent = net
        .agent(circuit(key, url))
        .ok_or(tr!("нет связи через Tor"))?;
    let started = std::time::Instant::now();
    let reply = match agent.get(url).call() {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(e) => {
            crate::journal::request("→", url, started, Err(&e.to_string()));
            return Err(http_error(e));
        }
    };
    crate::journal::request("→", url, started, Ok(()));
    reply.into_json().map_err(|_| unexpected())
}

/// Отправить текст (подписанную транзакцию). Без повторов по своей воле: повторная отправка
/// той же транзакции безвредна, но ошибку сервера человек должен увидеть как есть.
#[allow(clippy::result_large_err)]
pub fn post_text(net: &dyn Net, key: &str, url: &str, body: &str) -> Result<String, String> {
    let agent = net
        .agent(circuit(key, url))
        .ok_or(tr!("нет связи через Tor"))?;
    let started = std::time::Instant::now();
    let sent = agent.post(url).send_string(body);
    // отправка транзакции: в журнале только куда и итог, сами данные в него не идут
    crate::journal::request(
        "→ broadcast",
        url,
        started,
        match &sent {
            Ok(_) => Ok(()),
            Err(_) => Err("refused"),
        },
    );
    match sent {
        Ok(r) => r.into_string().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            tracing::debug!("сервер отклонил отправку: {code} {text}");
            Err(tr!(
                "сеть не приняла перевод: {reason}",
                reason = text.trim()
            ))
        }
        Err(e) => Err(http_error(e)),
    }
}

/// Ключ цепочки Tor для запроса. Обычному серверу каждый адрес кошелька достаётся своей
/// цепочкой. К onion-серверу цепочка строится долго и десятки сразу не поднимаются, поэтому
/// она одна на сервер: IP он не видит и так, но адреса одного кошелька связать сможет.
fn circuit<'a>(key: &'a str, url: &'a str) -> &'a str {
    let host = url.split('/').nth(2).unwrap_or(url);
    if host.ends_with(".onion") { host } else { key }
}

#[allow(clippy::result_large_err)]
fn post(agents: Agents, key: &str, url: &str, body: Value) -> Result<Value, String> {
    attempt(agents, circuit(key, url), |a| {
        a.post(url).send_json(body.clone())
    })
}

/// Отправка подписанной транзакции: одна попытка. Повтор после обрыва мог бы стать
/// вторым платежом, если сеть первую отправку приняла, а ответ потерялся.
pub fn post_json_once(net: &dyn Net, key: &str, url: &str, body: Value) -> Result<Value, String> {
    let agent = net
        .agent(circuit(key, url))
        .ok_or(tr!("нет связи через Tor"))?;
    let started = std::time::Instant::now();
    let sent = agent.post(url).send_json(body);
    // в журнале только куда и итог: сама транзакция в него не идёт
    crate::journal::request(
        "→ broadcast",
        url,
        started,
        match &sent {
            Ok(_) => Ok(()),
            Err(_) => Err("refused"),
        },
    );
    match sent {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r.into_json().map_err(|_| unexpected()),
        Err(e) => Err(tr!(
            "Сеть не ответила ({reason}). Перевод мог уйти: проверьте историю, прежде чем отправлять снова",
            reason = http_error(e)
        )),
    }
}

/// JSON-RPC отправки транзакции: одна попытка (см. `post_json_once`).
pub fn rpc_once(
    net: &dyn Net,
    key: &str,
    server: &str,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    crate::journal::note(crate::journal::Level::Info, format!("JSON-RPC {method}"));
    let reply = post_json_once(
        net,
        key,
        server.trim_end_matches('/'),
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
    )?;
    rpc_result(method, &reply)
}

/// Запрос с телом JSON к серверу сети (TRON): ответ как есть.
pub fn post_json(net: &dyn Net, key: &str, url: &str, body: Value) -> Result<Value, String> {
    post(&|k| net.agent(k), key, url, body)
}

/// Запрос JSON-RPC (Ethereum, BNB): ответ это поле `result`, ошибка сети приходит словами.
pub fn rpc(
    net: &dyn Net,
    key: &str,
    server: &str,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    // какой метод спросили: сам адрес сервера запишет слой запросов
    crate::journal::note(crate::journal::Level::Info, format!("JSON-RPC {method}"));
    let reply = post(
        &|k| net.agent(k),
        key,
        server.trim_end_matches('/'),
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
    )?;
    rpc_result(method, &reply)
}

fn rpc_result(method: &str, reply: &Value) -> Result<Value, String> {
    if let Some(message) = reply["error"]["message"].as_str() {
        tracing::debug!("{method}: {message}");
        return Err(tr!("сеть отклонила запрос: {reason}", reason = message));
    }
    match &reply["result"] {
        Value::Null => Err(unexpected()),
        result => Ok(result.clone()),
    }
}

fn unexpected() -> String {
    tr!("сервер ответил не так, как ожидалось").into()
}

/// Esplora (Bitcoin, Litecoin): подтверждённое и ещё не подтверждённое вместе.
fn esplora(v: &Value) -> Result<(u128, bool), String> {
    let mut units = 0i128;
    let mut used = false;
    for part in ["chain_stats", "mempool_stats"] {
        let n = |k: &str| v[part][k].as_u64().ok_or_else(unexpected);
        units += n("funded_txo_sum")? as i128 - n("spent_txo_sum")? as i128;
        used |= n("tx_count")? > 0;
    }
    Ok((units.max(0) as u128, used))
}

fn blockcypher(v: &Value) -> Result<(u128, bool), String> {
    let n = |k: &str| v[k].as_u64().ok_or_else(unexpected);
    Ok((n("final_balance")? as u128, n("final_n_tx")? > 0))
}

fn evm(v: &Value) -> Result<u128, String> {
    let hex = v["result"].as_str().ok_or_else(unexpected)?;
    u128::from_str_radix(hex.trim_start_matches("0x"), 16).map_err(|_| unexpected())
}

fn solana(v: &Value) -> Result<u128, String> {
    v["result"]["value"]
        .as_u64()
        .map(u128::from)
        .ok_or_else(unexpected)
}

/// У адреса TRON без единой операции ответ пустой: это ноль, а не ошибка.
fn tron(v: &Value) -> Result<u128, String> {
    match &v["balance"] {
        Value::Null if v.is_object() => Ok(0),
        b => b.as_u64().map(u128::from).ok_or_else(unexpected),
    }
}

/// О чём спрашивать сеть: один кошелёк в одной сети.
pub struct Query<'a> {
    pub server: &'a str,
    pub coin: Coin,
    pub kind: Script,
    /// тестовая сеть
    pub test: bool,
    pub xpub: Option<&'a str>,
    pub addresses: &'a [String],
}

/// Балансы кошелька в сети. Сети с обходом адресов считают их из `xpub`, остальным
/// адреса передаются списком. О каждом адресе сервер спрашивается отдельной цепочкой Tor:
/// связать адреса одного кошелька между собой он не может.
pub fn find(net: &dyn Net, q: &Query, done: &Progress) -> Result<Found, String> {
    // адрес вида ssl://узел:порт или tcp://узел:порт: сервер Electrum, один сеанс на весь обход
    if crate::electrum::is_electrum(q.server) {
        return crate::electrum::scan(net, q, done);
    }
    let agents: Agents = &|key| net.agent(key);
    let Query {
        coin,
        kind,
        test,
        xpub,
        addresses,
        ..
    } = *q;
    let server = q.server.trim_end_matches('/');
    let rpc = |a: &str, method: &str, params: Value| {
        post(
            agents,
            a,
            server,
            json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
        )
    };
    let xpub = || xpub.ok_or_else(unexpected);
    match coin {
        Coin::Btc | Coin::Ltc => scan(coin, kind, test, xpub()?, 20, done, &|a| {
            // сервер по умолчанию часто отказывает узлам Tor: тогда спрашиваем запасной
            let first = get(agents, a, &format!("{server}/address/{a}"));
            let reply = match (first, spare_server(coin, test, server)) {
                (Err(_), Some(spare)) => {
                    get(agents, &format!("{a}@"), &format!("{spare}/address/{a}"))
                }
                (first, _) => first,
            };
            esplora(&reply?)
        }),
        // у бесплатного сервера Dogecoin жёсткий лимит запросов: обход короче
        Coin::Doge => scan(coin, kind, test, xpub()?, 10, done, &|a| {
            blockcypher(&get(agents, a, &format!("{server}/addrs/{a}/balance"))?)
        }),
        Coin::Eth | Coin::Bnb => listed(addresses, done, &|a| {
            evm(&rpc(a, "eth_getBalance", json!([a, "latest"]))?)
        }),
        Coin::Sol => listed(addresses, done, &|a| {
            solana(&rpc(a, "getBalance", json!([a]))?)
        }),
        Coin::Tron => listed(addresses, done, &|a| {
            tron(&post(
                agents,
                a,
                &format!("{server}/wallet/getaccount"),
                json!({"address": a, "visible": true}),
            )?)
        }),
    }
}

/// Ссылка с запросом платежа: адрес и сумма в одном QR, приложение отправителя заполнит
/// перевод само. `None`: сумма не число или у сети нет общепринятого вида такой ссылки.
pub fn payment_link(coin: Coin, address: &str, amount: &str) -> Option<String> {
    let units = keywarden_core::evm::parse_units(amount.trim(), decimals(coin)).ok()?;
    if units == 0 {
        return None;
    }
    let text = keywarden_core::evm::units_text(units, decimals(coin));
    Some(match coin {
        Coin::Btc => format!("bitcoin:{address}?amount={text}"),
        Coin::Ltc => format!("litecoin:{address}?amount={text}"),
        Coin::Doge => format!("dogecoin:{address}?amount={text}"),
        // у этих сетей сумма пишется в минимальных единицах; у BNB ещё и номер сети
        Coin::Eth => format!("ethereum:{address}?value={units}"),
        Coin::Bnb => format!("ethereum:{address}@56?value={units}"),
        Coin::Sol => format!("solana:{address}?amount={text}"),
        Coin::Tron => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn payment_link_carries_the_amount_the_way_each_network_writes_it() {
        assert_eq!(
            payment_link(Coin::Btc, "bc1qxyz", " 0.0150 ").as_deref(),
            Some("bitcoin:bc1qxyz?amount=0.015")
        );
        assert_eq!(
            payment_link(Coin::Bnb, "0xabc", "1.5").as_deref(),
            Some("ethereum:0xabc@56?value=1500000000000000000")
        );
        assert_eq!(payment_link(Coin::Btc, "bc1qxyz", "0"), None);
        assert_eq!(payment_link(Coin::Btc, "bc1qxyz", "много"), None);
        assert_eq!(payment_link(Coin::Tron, "T1", "1"), None);
    }

    // BIP84, фраза «abandon ... about»
    const XPUB: &str = "xpub6CatWdiZiodmUeTDp8LT5or8nmbKNcuyvz7WyksVFkKB4RHwCD3XyuvPEbvqAQY3rAPshWcMLoP2fMFMKHPJ4ZeZXYVUhLv1VMrjPC7PW6V";

    fn address(chain: u32, i: u32) -> String {
        parse_xpub(XPUB)
            .unwrap()
            .address(Coin::Btc, Script::Segwit, chain, i)
            .unwrap()
    }

    #[test]
    fn amounts() {
        assert_eq!(amount(0, Coin::Btc, false), "0 BTC");
        assert_eq!(amount(123_456_789, Coin::Btc, false), "1.23456789 BTC");
        assert_eq!(amount(150_000_000, Coin::Doge, false), "1.5 DOGE");
        assert_eq!(amount(1_500_000, Coin::Tron, false), "1.5 TRX");
        // 18 знаков у эфира обрезаются до восьми
        assert_eq!(
            amount(1_234_567_891_234_567_891, Coin::Eth, false),
            "1.23456789 ETH"
        );
        assert_eq!(amount(2_000_000_000, Coin::Sol, false), "2 SOL");
        assert_eq!(amount(150_000_000, Coin::Btc, true), "1.5 tBTC");
    }

    #[test]
    fn empty_wallet_asks_one_gap_per_chain() {
        let asked = Mutex::new(Vec::new());
        let found = scan(
            Coin::Btc,
            Script::Segwit,
            false,
            XPUB,
            20,
            &Progress::new(0),
            &|a| {
                asked.lock().unwrap().push(a.to_string());
                Ok((0, false))
            },
        )
        .unwrap();
        assert_eq!(asked.lock().unwrap().len(), 40);
        assert_eq!(found.units, 0);
        assert_eq!(
            found.receive().unwrap().address,
            "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"
        );
    }

    #[test]
    fn scan_sums_both_chains_and_skips_used_receive_addresses() {
        let (r0, r1, r25, c3) = (address(0, 0), address(0, 1), address(0, 25), address(1, 3));
        let found = scan(
            Coin::Btc,
            Script::Segwit,
            false,
            XPUB,
            20,
            &Progress::new(0),
            &|a| {
                Ok(match a {
                    a if a == r0 => (0, true),
                    a if a == r1 => (500, true),
                    // после пропуска в 23 адреса: находится, потому что пачки идут по десять
                    a if a == r25 => (7, true),
                    a if a == c3 => (1_000, true),
                    _ => (0, false),
                })
            },
        )
        .unwrap();
        assert_eq!(found.units, 1_507);
        let receive = found.receive().unwrap();
        assert_eq!((receive.index, &receive.address), (2, &address(0, 2)));
        assert_eq!(found.addresses.iter().filter(|a| a.used).count(), 4);
    }

    #[test]
    fn a_failed_request_fails_the_scan() {
        assert!(
            scan(
                Coin::Btc,
                Script::Segwit,
                false,
                XPUB,
                20,
                &Progress::new(0),
                &|_| Err("нет связи".into())
            )
            .is_err()
        );
        assert!(
            listed(&["a".into()], &Progress::new(0), &|_| Err(
                "нет связи".into()
            ))
            .is_err()
        );
    }

    #[test]
    fn listed_addresses_keep_their_order() {
        let found = listed(&["a".into(), "b".into()], &Progress::new(0), &|a| {
            Ok(if a == "b" { 5 } else { 0 })
        })
        .unwrap();
        assert_eq!(found.units, 5);
        assert_eq!(found.addresses[1].index, 1);
        assert!(found.addresses[1].used && !found.addresses[0].used);
        // у таких сетей адрес один и тот же: принимать можно и на использованный
        assert_eq!(found.receive().unwrap().address, "a");
    }

    #[test]
    fn spare_server_only_for_the_default_one() {
        assert!(spare_server(Coin::Btc, true, default_server(Coin::Btc, true)).is_some());
        assert!(spare_server(Coin::Btc, false, "http://mynode.onion/api").is_none());
        assert!(spare_server(Coin::Ltc, false, default_server(Coin::Ltc, false)).is_none());
    }

    #[test]
    fn test_networks_have_their_own_servers_and_addresses() {
        for coin in Coin::ALL {
            let has = test_network(coin).is_some();
            assert_eq!(faucet(coin).is_some(), has, "{}", coin.id());
            assert_eq!(
                default_server(coin, true) != default_server(coin, false),
                has,
                "{}",
                coin.id()
            );
        }
        assert_eq!(server_key(Coin::Btc, true), "btc:test");
        let found = scan(
            Coin::Btc,
            Script::Segwit,
            true,
            XPUB,
            20,
            &Progress::new(0),
            &|_| Ok((0, false)),
        )
        .unwrap();
        assert!(found.receive().unwrap().address.starts_with("tb1q"));
    }

    #[test]
    fn onion_servers_share_one_circuit() {
        assert_eq!(
            circuit("addr", "https://example.org/api/address/addr"),
            "addr"
        );
        assert_eq!(
            circuit("addr", "http://abc.onion/api/address/addr"),
            "abc.onion"
        );
    }

    #[test]
    fn address_kinds() {
        assert_eq!(script(Coin::Btc, ""), Script::Segwit);
        assert_eq!(script(Coin::Ltc, "nested"), Script::Nested);
        assert_eq!(script(Coin::Eth, "segwit"), Script::Legacy);
        assert_eq!(script_id(script(Coin::Btc, "legacy")), "legacy");
    }

    #[test]
    fn replies() {
        let e = json!({"chain_stats": {"funded_txo_sum": 900, "spent_txo_sum": 400, "tx_count": 3},
                       "mempool_stats": {"funded_txo_sum": 0, "spent_txo_sum": 100, "tx_count": 1}});
        assert_eq!(esplora(&e), Ok((400, true)));
        assert!(esplora(&json!({"error": "x"})).is_err());
        assert_eq!(
            blockcypher(&json!({"final_balance": 5, "final_n_tx": 0})),
            Ok((5, false))
        );
        assert_eq!(
            evm(&json!({"result": "0xde0b6b3a7640000"})),
            Ok(1_000_000_000_000_000_000)
        );
        assert!(evm(&json!({"error": {"code": -32000}})).is_err());
        assert_eq!(
            solana(&json!({"result": {"value": 39_869_364u64}})),
            Ok(39_869_364)
        );
        assert_eq!(
            tron(&json!({"balance": 14_494_935_477u64})),
            Ok(14_494_935_477)
        );
        assert_eq!(tron(&json!({})), Ok(0));
        assert!(tron(&json!("oops")).is_err());
    }

    struct Direct;
    impl Net for Direct {
        fn agent(&self, _: &str) -> Option<ureq::Agent> {
            Some(ureq::agent())
        }
        fn socks(&self, _: &str) -> Option<crate::tor::Socks> {
            None
        }
    }

    #[test]
    fn known_servers_start_with_the_default_and_fit_their_network() {
        for coin in Coin::ALL {
            for test in [false, true] {
                let list = known_servers(coin, test);
                assert_eq!(list[0], default_server(coin, test));
                for server in &list {
                    assert!(server_ok(coin, server), "{server}");
                    assert_eq!(list.iter().filter(|s| s == &server).count(), 1, "{server}");
                }
            }
        }
    }

    /// Живые сети: `cargo test -p keywarden-wallet every_known -- --ignored --nocapture`.
    /// Серверы Electrum здесь не проверить: кошелёк ходит к ним только через Tor.
    #[test]
    #[ignore]
    fn every_known_server_answers() {
        let mut dead = vec![];
        for coin in Coin::ALL {
            for test in [false, true] {
                for server in known_servers(coin, test) {
                    if crate::electrum::is_electrum(server) {
                        continue;
                    }
                    match ping(&Direct, coin, server) {
                        Ok(ms) => println!("{server}: {ms} ms"),
                        Err(e) => dead.push(format!("{server}: {e}")),
                    }
                }
            }
        }
        assert!(dead.is_empty(), "{dead:#?}");
    }
}
