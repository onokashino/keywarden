//! Обмен: внутри сети через её роутер (Ethereum, BNB, TRON) и в другую сеть через
//! THORChain (Bitcoin, Litecoin, Dogecoin, Ethereum, BNB, TRON).
//!
//! Служба спрашивает оценку и по ней собирает обмен. Подписывает его Keywarden: он сам
//! разбирает вызов и показывает человеку, что на что меняется и куда придёт результат.

use super::*;
use crate::acct_send::{TRON_RESERVE, abi_address, tron_raw, tron_token_raw, with_memo};
use crate::tronres;
use crate::{dex, sun, swap};
use keywarden_core::dex::Router;
use keywarden_core::evm::{self, Token};

/// Допуск курса на выбор, в сотых долях процента.
const SLIPS: [u32; 3] = [50, 100, 300];

/// Сколько своих адресов сети назначения показывать на выбор.
const OWN_MAX: usize = 8;

/// Что получить: токен или монету этой же сети (0 это монета, дальше токены по порядку)
/// либо монету другой сети.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Asset {
    Here(usize),
    There(Coin),
}

#[derive(Debug, Clone)]
enum Quoted {
    /// обмен внутри сети: оценка роутера и адрес получателя
    Dex(dex::Quote, [u8; 20]),
    /// обмен в другую сеть: сумма в единицах 10^-8 и оценка THORChain
    Thor(u64, swap::Quote),
}

/// Оценка и то, для чего её спрашивали: по ней потом собирается обмен.
#[derive(Debug, Clone)]
pub(super) struct Asked {
    coin: Coin,
    give: usize,
    get: Asset,
    dest: String,
    bps: u32,
    quoted: Quoted,
    /// все найденные маршруты внутри сети, лучший первым: провайдер и сколько он даёт
    routes: Vec<(&'static str, u128)>,
}

/// Форма обмена, как её описало окно.
struct Form {
    give: usize,
    get: Asset,
    amount: String,
    /// получатель не свой адрес, а вписанный в поле
    dest_other: bool,
    dest: String,
    /// какой из своих адресов сети назначения и сколько свежих показать сверх первого
    dest_own: usize,
    dest_more: usize,
    slip: usize,
    /// провайдер, выбранный человеком; пусто: лучший по курсу
    provider: String,
}

fn form(request: &Value) -> Result<Form, String> {
    let get = match request["there"].as_str() {
        Some(id) => Asset::There(coin_named(id)?),
        None => Asset::Here(request["here"].as_u64().unwrap_or(1) as usize),
    };
    let number = |name: &str| request[name].as_u64().unwrap_or(0) as usize;
    Ok(Form {
        give: number("give"),
        get,
        amount: request["amount"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .replace(',', "."),
        dest_other: request["dest_other"].as_bool().unwrap_or(false),
        dest: request["dest"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string(),
        dest_own: number("dest_own"),
        dest_more: number("dest_more").min(OWN_MAX - 1),
        slip: number("slip").min(2),
        provider: request["provider"].as_str().unwrap_or_default().to_string(),
    })
}

/// Роутер обмена этой сети, если Keywarden умеет читать его вызовы.
fn dex_router(coin: Coin) -> Option<Router> {
    matches!(coin, Coin::Eth | Coin::Bnb)
        .then(|| keywarden_core::dex::router_of(evm::chain_id(coin == Coin::Bnb, false)))
        .flatten()
}

/// Есть ли у сети обмен внутри неё самой.
fn swaps_here(coin: Coin) -> bool {
    coin == Coin::Tron || dex_router(coin).is_some()
}

/// Сети, из которых обмен умеет показать Keywarden.
pub(super) fn can_swap(coin: Coin) -> bool {
    chains::many_addresses(coin) || swaps_here(coin)
}

/// Адрес TRON без служебного байта: в таком виде его знают вызовы контрактов.
fn tron20(address: &str) -> Result<[u8; 20], String> {
    let full = keywarden_core::tron::parse_address(address)?;
    Ok(full[1..].try_into().expect("20 байт"))
}

/// Токены сети, которые можно менять: известные и добавленные человеком.
fn swap_tokens(coin: Coin, config: &Config) -> Vec<Token> {
    let saved = config
        .tokens
        .get(&chains::server_key(coin, false))
        .cloned()
        .unwrap_or_default();
    tokens_with(coin, &saved)
}

fn tokens_with(coin: Coin, saved: &[tokens::Saved]) -> Vec<Token> {
    if coin == Coin::Tron {
        return tokens::tron_list(false, saved)
            .into_iter()
            .map(|t| Token {
                symbol: t.symbol,
                decimals: t.decimals,
                contract: t.contract,
            })
            .collect();
    }
    if dex_router(coin).is_none() {
        return vec![];
    }
    tokens::evm_list(evm::chain_id(coin == Coin::Bnb, false), saved)
}

/// Цена одной целой единицы того, что меняется. Из токенов оцениваются только известные
/// кошельку USDT и USDC: добавленный человеком токен с тем же названием может быть любым.
fn unit_price(coin: Coin, list: &[Token], asset: Asset, prices: &Prices) -> Option<f64> {
    match asset {
        Asset::There(to) => prices.coins.get(&to).copied(),
        Asset::Here(0) => prices.coins.get(&coin).copied(),
        Asset::Here(at) => {
            let token = list.get(at - 1)?;
            let known = tokens_with(coin, &[]).iter().any(|t| {
                t.contract.eq_ignore_ascii_case(token.contract) && t.symbol == token.symbol
            });
            prices.stables.get(token.symbol).copied().filter(|_| known)
        }
    }
}

/// Цены для сверки обмена с рынком.
struct Prices<'a> {
    fiat: &'a str,
    coins: &'a Rates,
    stables: &'a crate::rates::Stables,
}

/// На сколько процентов оценка хуже рынка, после которых окно предупреждает.
const MARKET_WARN: f64 = 5.0;

/// Сверка оценки с рыночным курсом: сколько стоит отданное и полученное. В разнице
/// сидят и комиссии сетей, поэтому мелкий обмен между сетями почти всегда «дороже рынка».
fn market_json(asked: &Asked, list: &[Token], prices: &Prices) -> Value {
    let (give_decimals, get_decimals) = (
        swap_asset(asked.coin, list, asked.give).1,
        match asked.get {
            Asset::Here(at) => swap_asset(asked.coin, list, at).1,
            Asset::There(_) => 8,
        },
    );
    let (give, get) = match &asked.quoted {
        Quoted::Dex(q, _) => (q.amount_in, q.out),
        Quoted::Thor(amount, q) => (u128::from(*amount), u128::from(q.expected)),
    };
    let give_decimals = if matches!(asked.quoted, Quoted::Thor(..)) {
        8
    } else {
        give_decimals
    };
    let (Some(give_price), Some(get_price)) = (
        unit_price(asked.coin, list, Asset::Here(asked.give), prices),
        unit_price(asked.coin, list, asked.get, prices),
    ) else {
        return Value::Null;
    };
    let value =
        |units: u128, decimals: u32, price: f64| units as f64 / 10f64.powi(decimals as i32) * price;
    let given = value(give, give_decimals, give_price);
    let got = value(get, get_decimals, get_price);
    if given <= 0.0 {
        return Value::Null;
    }
    let loss = (1.0 - got / given) * 100.0;
    json!({
        "given": crate::rates::text(give, give_decimals, give_price, prices.fiat),
        "got": crate::rates::text(get, get_decimals, get_price, prices.fiat),
        "loss": format!("{:.1}%", loss.max(0.0)),
        "warn": loss >= MARKET_WARN,
    })
}

/// Название, число знаков и контракт: 0 это монета сети.
fn swap_asset(coin: Coin, list: &[Token], at: usize) -> (String, u32, Option<[u8; 20]>) {
    match at.checked_sub(1).and_then(|i| list.get(i)) {
        Some(t) => (
            t.symbol.to_string(),
            t.decimals,
            if coin == Coin::Tron {
                tron20(t.contract).ok()
            } else {
                evm::parse_address(t.contract).ok()
            },
        ),
        None => (
            chains::symbol(coin).to_string(),
            if coin == Coin::Tron { 6 } else { 18 },
            None,
        ),
    }
}

/// Курс словами: шесть значащих цифр, без хвоста нулей.
fn rate_text(give: u128, give_decimals: u32, get: u128, get_decimals: u32) -> Option<String> {
    let rate = (get as f64 / 10f64.powi(get_decimals as i32))
        / (give as f64 / 10f64.powi(give_decimals as i32));
    if !rate.is_finite() || rate <= 0.0 {
        return None;
    }
    let digits = (5 - rate.log10().floor() as i32).clamp(0, 12) as usize;
    let text = format!("{rate:.digits$}");
    Some(match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => text,
    })
}

/// Подходит ли вписанный адрес сети, в которую придёт результат.
fn fits(coin: Coin, get: Asset, text: &str) -> bool {
    match get {
        Asset::Here(_) if coin == Coin::Tron => tron20(text).is_ok(),
        Asset::Here(_) => evm::parse_address(text).is_ok(),
        Asset::There(to) => keywarden_core::wallet::address_networks(text).contains(&to.id()),
    }
}

/// Сумма для показа: не больше восьми знаков после запятой, без хвоста нулей. У токенов
/// с восемнадцатью знаками остальное только мешает читать.
fn brief(text: String) -> String {
    match text.split_once('.') {
        Some((whole, part)) if part.len() > 8 => {
            let part = part[..8].trim_end_matches('0');
            if part.is_empty() {
                whole.to_string()
            } else {
                format!("{whole}.{part}")
            }
        }
        _ => text,
    }
}

/// Оценка для окна: сколько придёт, курс, нижняя граница и через кого идёт обмен.
/// `have8`: сколько отдаваемого есть для обмена между сетями, в единицах 10^-8.
fn quote_json(asked: &Asked, list: &[Token], now: i64, have8: Option<u128>) -> Value {
    let (give_name, give_decimals, _) = swap_asset(asked.coin, list, asked.give);
    let (get_name, get_decimals) = match asked.get {
        Asset::Here(at) => {
            let (name, decimals, _) = swap_asset(asked.coin, list, at);
            (name, decimals)
        }
        Asset::There(to) => (chains::symbol(to).to_string(), 8),
    };
    // маршруты на выбор: показываются, когда их больше одного
    let providers: Vec<Value> = asked
        .routes
        .iter()
        .enumerate()
        .map(|(at, (name, out))| {
            json!({
                "name": name,
                "get": format!("{} {get_name}", brief(evm::units_text(*out, get_decimals))),
                "best": at == 0,
            })
        })
        .collect();
    match &asked.quoted {
        Quoted::Dex(q, _) => json!({
            "providers": providers,
            "get": format!("{} {get_name}", brief(evm::units_text(q.out, get_decimals))),
            "rate": rate_text(q.amount_in, give_decimals, q.out, get_decimals)
                .map(|rate| format!("1 {give_name} = {rate} {get_name}")),
            "floor": format!(
                "{} {get_name}",
                brief(evm::units_text(dex::floor(q.out, asked.bps), get_decimals))
            ),
            "have": format!("{} {give_name}", brief(evm::units_text(q.have, give_decimals))),
            "short": q.amount_in > q.have,
            // роутеру ещё не разрешено тратить токен: сначала уйдёт разрешение
            "approve": !q.allowed,
            "provider": q.router.name,
            "scope": tr!("внутри сети").to_string(),
            "fee": format!("{}%", q.fee.map_or(0.3, |fee| f64::from(fee) / 10_000.0)),
            "time": tr!("одна транзакция").to_string(),
            "provider_note": tr!(
                "внутри сети одной транзакцией, комиссия пула {percent}% уже в оценке",
                percent = q.fee.map_or(0.3, |fee| f64::from(fee) / 10_000.0)
            )
            .to_string(),
        }),
        Quoted::Thor(amount, q) => json!({
            "get": format!("{} {get_name}", evm::units_text(u128::from(q.expected), 8)),
            "rate": rate_text(u128::from(*amount), 8, u128::from(q.expected), 8)
                .map(|rate| format!("1 {give_name} = {rate} {get_name}")),
            // меньше этого THORChain не отдаст: иначе вернёт отданное за вычетом комиссий сети
            "floor": format!(
                "{} {get_name}",
                evm::units_text(dex::floor(u128::from(q.expected), asked.bps), 8)
            ),
            "have": have8.map(|have| format!("{} {give_name}", evm::units_text(have, 8))),
            "short": have8.is_some_and(|have| u128::from(*amount) > have),
            "approve": false,
            "provider": "THORChain",
            "scope": tr!("между сетями").to_string(),
            "fee": format!("{:.2}%", q.fee_bps as f64 / 100.0),
            "time": tr!("около {minutes} мин", minutes = q.seconds.div_ceil(60).max(1)).to_string(),
            "provider_note": tr!(
                "обмен между сетями без регистрации: комиссии {percent}%, около {minutes} мин",
                percent = format!("{:.2}", q.fee_bps as f64 / 100.0),
                minutes = q.seconds.div_ceil(60).max(1)
            )
            .to_string(),
            "expired": now >= q.expiry,
        }),
    }
}

impl Service {
    /// Адрес отправителя, уже спрошенный для перевода (сети со счетами).
    fn swap_from(&self, coin: Coin) -> Result<String, String> {
        match coin {
            Coin::Tron => self.acct_ready(coin).map(|r| r.from),
            Coin::Eth | Coin::Bnb => self.evm_ready(coin).map(|r| r.from),
            _ => Err(tr!("сначала откройте обмен").to_string()),
        }
    }

    /// Сколько отдаваемого есть для обмена между сетями, в единицах 10^-8, как считает
    /// THORChain. `None`: отправитель ещё не спрошен.
    fn swap_have8(&self, coin: Coin, give: usize) -> Option<u128> {
        match family(coin) {
            Family::Coins => {
                let (wallet, prepared) = {
                    let state = self.state();
                    (state.wallet.clone()?, state.prepared.get(&coin).cloned()?)
                };
                let free = crate::send::spendable(
                    &prepared.utxos,
                    &self.frozen(&wallet, coin),
                    &Default::default(),
                );
                Some(free.iter().map(|u| u128::from(u.value)).sum())
            }
            // у сети 18 знаков
            Family::Evm => Some(self.evm_ready(coin).ok()?.ready.balance / 10u128.pow(10)),
            // у TRX и USDT 6 знаков
            Family::Acct => {
                let ready = self.acct_ready(coin).ok()?;
                let units = if give == 0 {
                    ready.balance
                } else {
                    let usdt = keywarden_core::swap::TRON_USDT;
                    ready
                        .tokens
                        .iter()
                        .find(|(t, _)| t.contract == usdt)
                        .map_or(0, |(_, have)| *have)
                };
                Some(units * 100)
            }
        }
    }

    /// Свои адреса, куда может прийти результат. У сетей со многими адресами это свежие,
    /// ещё не тронутые адреса приёма (сколько сверх первого, решает `more`), у остальных
    /// все заведённые.
    fn swap_own(&self, coin: Coin, get: Asset, more: usize) -> Vec<String> {
        let to = match get {
            Asset::Here(_) => return self.swap_from(coin).into_iter().collect(),
            Asset::There(to) => to,
        };
        let Some(scan) = self.state().scans.get(&to).cloned() else {
            return vec![];
        };
        let receive = scan.found.addresses.iter().filter(|a| a.chain == 0);
        if chains::many_addresses(to) {
            return receive
                .filter(|a| !a.used)
                .take(1 + more)
                .map(|a| a.address.clone())
                .collect();
        }
        receive.take(OWN_MAX).map(|a| a.address.clone()).collect()
    }

    /// Куда придёт результат: выбранный свой адрес или вписанный чужой, уже проверенный.
    fn swap_dest(&self, coin: Coin, form: &Form) -> Result<String, String> {
        let network = match form.get {
            Asset::Here(_) => coin,
            Asset::There(to) => to,
        };
        if !form.dest_other {
            return self
                .swap_own(coin, form.get, form.dest_more)
                .get(form.dest_own)
                .cloned()
                .ok_or_else(|| {
                    tr!(
                        "Адрес в сети {network} ещё не известен: откройте её и дождитесь баланса",
                        network = network.label()
                    )
                    .to_string()
                });
        }
        if !fits(coin, form.get, &form.dest) {
            return Err(tr!(
                "Это не адрес сети {network}: проверьте его",
                network = network.label()
            )
            .to_string());
        }
        Ok(form.dest.clone())
    }

    /// Открыть обмен: подготовить отправителя, как для перевода, и рассказать окну, что на
    /// что здесь меняется.
    pub(super) fn swap_open(&self, coin: Coin, index: u32) -> Result<Value, String> {
        self.swap_info(coin)?;
        // подпись и отправка идут тем же путём, что перевод: ему нужны адрес и монеты
        match family(coin) {
            Family::Coins => self.send_prepare(coin)?,
            Family::Evm => self.evm_prepare(coin, index)?,
            Family::Acct => self.acct_prepare(coin, index)?,
        };
        Ok(json!({"prepared": true}))
    }

    /// Что на что меняется в этой сети. Сеть для этого не спрашивается: окно рисует форму
    /// сразу, а отправитель готовится следом.
    pub(super) fn swap_info(&self, coin: Coin) -> Result<Value, String> {
        if !can_swap(coin) {
            return Err(tr!("из этой сети обмена нет").to_string());
        }
        let config = self.state().config.clone();
        if config.testnet {
            return Err(
                tr!("Обмен работает только в Mainnet: в Testnet менять нечего").to_string(),
            );
        }
        let list = swap_tokens(coin, &config);
        let name = |at: usize| swap_asset(coin, &list, at).0;
        let here = swaps_here(coin);
        let give: Vec<String> = if here {
            (0..=list.len()).map(name).collect()
        } else {
            vec![name(0)]
        };
        let there: Vec<Value> = Coin::ALL
            .into_iter()
            .filter(|c| *c != coin && can_swap(*c) && visible(&config, *c))
            .map(|c| json!({"id": c.id(), "name": c.label(), "symbol": chains::symbol(c)}))
            .collect();
        Ok(json!({
            "give": give,
            "here": if here { give.clone() } else { vec![] },
            "there": there,
            "slips": SLIPS.map(|bps| format!("{}%", f64::from(bps) / 100.0)),
            // внутри сети курс точнее: допуск меньше
            "slip": if here { 1 } else { 2 },
        }))
    }

    /// Свои адреса назначения и, если сумма указана, оценка обмена.
    pub(super) fn swap_quote(&self, coin: Coin, request: &Value) -> Result<Value, String> {
        let form = form(request)?;
        let own = self.swap_own(coin, form.get, form.dest_more);
        let mine = {
            let mut state = self.state();
            state.swap = None;
            state.swap_asked += 1;
            state.swap_asked
        };
        if form.amount.is_empty() || (form.dest_other && form.dest.is_empty()) {
            return Ok(json!({"own": own}));
        }
        let quoted = self.swap_ask(coin, &form);
        let config = self.state().config.clone();
        let list = swap_tokens(coin, &config);
        let mut body = match quoted {
            Ok(asked) => {
                let have8 = self.swap_have8(coin, asked.give);
                let mut body = quote_json(&asked, &list, chrono::Utc::now().timestamp(), have8);
                {
                    let state = self.state();
                    if let Some((fiat, coins)) = &state.rates {
                        let prices = Prices {
                            fiat,
                            coins,
                            stables: &state.stables,
                        };
                        body["market"] = market_json(&asked, &list, &prices);
                    }
                }
                // пока шёл ответ, человек поправил сумму: эту оценку уже никто не видит
                let mut state = self.state();
                if state.swap_asked == mine {
                    state.swap = Some(asked);
                }
                body
            }
            Err(e) => json!({"error": e}),
        };
        body["own"] = json!(own);
        Ok(body)
    }

    fn swap_ask(&self, coin: Coin, form: &Form) -> Result<Asked, String> {
        let (_, config, scan) = self.evm_context(coin)?;
        let net = &*self.0.tor;
        let dest = self.swap_dest(coin, form)?;
        let list = swap_tokens(coin, &config);
        let positive = |decimals: u32| match evm::parse_units(&form.amount, decimals)? {
            0 => Err(tr!("Укажите сумму больше нуля").to_string()),
            amount => Ok(amount),
        };
        let mut named = vec![];
        let quoted = match form.get {
            Asset::Here(to) if coin == Coin::Tron => {
                let (_, decimals, give_token) = swap_asset(coin, &list, form.give);
                let (_, _, get_token) = swap_asset(coin, &list, to);
                let amount = positive(decimals)?;
                let recipient = tron20(&dest)?;
                let from = self.swap_from(coin)?;
                let mut routes =
                    sun::quotes(net, &scan.server, &from, (give_token, get_token), amount)?;
                named = routes.iter().map(|q| (q.router.name, q.out)).collect();
                // выбор человека, пока такой маршрут есть; иначе лучший по курсу
                let at = routes
                    .iter()
                    .position(|q| q.router.name == form.provider)
                    .unwrap_or(0);
                Quoted::Dex(routes.swap_remove(at), recipient)
            }
            Asset::Here(to) => {
                let router =
                    dex_router(coin).ok_or_else(|| tr!("из этой сети обмена нет").to_string())?;
                let (_, decimals, give_token) = swap_asset(coin, &list, form.give);
                let (_, _, get_token) = swap_asset(coin, &list, to);
                let amount = positive(decimals)?;
                let recipient = evm::parse_address(&dest)?;
                let from = self.swap_from(coin)?;
                let pair = (give_token, get_token);
                let server = scan.server.as_str();
                let v3 = keywarden_core::dex::v3_of(router.chain);
                // оба роутера спрашиваются разом: через Tor каждый запрос идёт секунды
                let (old, new) = std::thread::scope(|s| {
                    let from = from.as_str();
                    let old = s.spawn(move || dex::quote(net, server, &router, from, pair, amount));
                    let new = v3.map(|v| {
                        s.spawn(move || dex::quote_v3(net, server, &v, from, pair, amount))
                    });
                    (old.join(), new.map(|t| t.join()))
                });
                let lost = || Err(tr!("сервер ответил не так, как ожидалось").to_string());
                let mut found = vec![old.unwrap_or_else(|_| lost())];
                found.extend(new.map(|n| n.unwrap_or_else(|_| lost())));
                let mut routes: Vec<dex::Quote> =
                    found.iter().filter_map(|q| q.clone().ok()).collect();
                if routes.is_empty() {
                    return Err(found
                        .remove(0)
                        .expect_err("оценок нет: все ответы это ошибки"));
                }
                routes.sort_by_key(|q| std::cmp::Reverse(q.out));
                named = routes.iter().map(|q| (q.router.name, q.out)).collect();
                // выбор человека, пока такой маршрут есть; иначе лучший по курсу
                let at = routes
                    .iter()
                    .position(|q| q.router.name == form.provider)
                    .unwrap_or(0);
                Quoted::Dex(routes.swap_remove(at), recipient)
            }
            Asset::There(to) => {
                let usdt = keywarden_core::swap::TRON_USDT;
                let token = form.give.checked_sub(1).and_then(|i| list.get(i));
                if coin == Coin::Tron && token.is_some_and(|t| t.contract != usdt) {
                    return Err(
                        tr!("В другую сеть из токенов TRON меняется только USDT").to_string()
                    );
                }
                if form.give != 0 && coin != Coin::Tron {
                    return Err(tr!(
                        "В другую сеть меняется только монета сети: отдайте {coin}",
                        coin = chains::symbol(coin)
                    )
                    .to_string());
                }
                let amount = match crate::send::parse_amount(&form.amount)? {
                    // у TRX и USDT шесть знаков: мельче сеть не переведёт
                    a if coin == Coin::Tron => a - a % 100,
                    a => a,
                };
                let from = keywarden_core::swap::source(coin, form.give != 0);
                let q = swap::quote(net, &from, to, amount, &dest)?;
                if amount < q.min_in {
                    let name = swap_asset(coin, &list, form.give).0;
                    return Err(tr!(
                        "Слишком мало: комиссии съедят всё. Нужно не меньше {amount}",
                        amount = format!("{} {name}", evm::units_text(u128::from(q.min_in), 8))
                    )
                    .to_string());
                }
                Quoted::Thor(amount, q)
            }
        };
        Ok(Asked {
            coin,
            give: form.give,
            get: form.get,
            dest,
            bps: SLIPS[form.slip],
            quoted,
            routes: named,
        })
    }

    /// Ещё один свой адрес в сети назначения: из того же сида, следующий по счёту. У сетей
    /// со многими адресами свежий адрес уже известен из обхода: окно просто берёт следующий.
    pub(super) fn swap_more(&self, to: Coin) -> Result<Value, String> {
        if chains::many_addresses(to) {
            return Ok(json!({}));
        }
        self.set_prefs(to, |p| {
            p.addresses = (p.addresses.max(1) + 1).min(OWN_MAX as u32)
        })
    }

    /// Собрать обмен по последней оценке и отдать на подпись Keywarden.
    pub(super) fn swap_go(&self, coin: Coin) -> Result<Value, String> {
        let asked = self
            .state()
            .swap
            .take()
            .filter(|asked| asked.coin == coin)
            .ok_or_else(|| tr!("Оценка устарела: спросите курс заново").to_string())?;
        let (_, _, scan) = self.evm_context(coin)?;
        let (net, server) = (&*self.0.tor, &scan.server);
        let now = chrono::Utc::now().timestamp();
        self.stage(coin, tr!("Собираю обмен").to_string());
        match asked.quoted {
            Quoted::Dex(q, to) => {
                if q.amount_in > q.have {
                    return Err(tr!("Для обмена столько на адресе нет").to_string());
                }
                let from = self.swap_from(coin)?;
                if coin == Coin::Tron {
                    let (contract, value, data) = sun::call(&q, to, asked.bps, now.max(0) as u64);
                    return self.tron_call(coin, &from, &contract, value, &data);
                }
                let chain = evm::chain_id(coin == Coin::Bnb, false);
                let tx = dex::call(&q, to, asked.bps, chain, now.max(0) as u64);
                let tx = dex::finish(net, server, &from, tx)?;
                self.evm_sign(coin, &tx)
            }
            Quoted::Thor(amount, q) => {
                let Asset::There(to) = asked.get else {
                    return Err(tr!("Оценка устарела: спросите курс заново").to_string());
                };
                // адрес хранилища меняется: по старой оценке отправлять нельзя
                if now >= q.expiry {
                    return Err(tr!("Оценка устарела: спросите курс заново").to_string());
                }
                let memo = swap::memo(to, &asked.dest, &q, asked.bps);
                // у EVM срок записан в самой транзакции; у остальных его проверит send_auth
                self.state().swap_until = Some((coin, q.expiry));
                match family(coin) {
                    Family::Coins => self.send_swap(coin, &q.inbound, amount, &memo.text()),
                    Family::Evm => {
                        let from = self.swap_from(coin)?;
                        let tx = thor_deposit(coin, &q, amount, memo, now.max(0) as u64)?;
                        let tx = dex::finish(net, server, &from, tx)?;
                        self.evm_sign(coin, &tx)
                    }
                    // THORChain считает в единицах 10^-8, сеть в 10^-6
                    Family::Acct => {
                        self.tron_swap(coin, &q.inbound, amount / 100, memo, asked.give != 0)
                    }
                }
            }
        }
    }

    /// Вызов контракта обмена в TRON: хватит ли TRX на выполнение, потолок комиссии, подпись.
    pub(super) fn tron_call(
        &self,
        coin: Coin,
        from: &str,
        contract: &[u8; 20],
        value: u64,
        data: &[u8],
    ) -> Result<Value, String> {
        let (_, _, scan) = self.evm_context(coin)?;
        let (net, server) = (&*self.0.tor, &scan.server);
        // сколько TRX на адресе и чем он заплатит за выполнение
        let r = tronres::load(net, server, from)?;
        let balance = sun::balance(net, server, from)?;
        let energy = sun::energy(net, server, from, contract, value, data)?;
        let burn = r.burn_for_token(energy);
        if burn.saturating_add(value) > balance {
            return Err(tr!(
                "не хватает TRX на комиссию: нужно около {fee}",
                fee = chains::amount(u128::from(burn), Coin::Tron, false)
            )
            .to_string());
        }
        // потолок с запасом: расход энергии может немного вырасти к моменту отправки
        let limit = (energy * r.energy_price * 6 / 5).max(1_000_000);
        let raw = sun::raw(net, server, from, contract, value, data, limit)?;
        self.acct_sign(coin, raw)
    }

    /// Обмен из TRON через THORChain: перевод TRX или USDT (`token`) на адрес хранилища с
    /// пометкой, что и куда вернуть. `units`: сумма в минимальных единицах, у обоих 10^-6.
    fn tron_swap(
        &self,
        coin: Coin,
        inbound: &str,
        units: u64,
        memo: keywarden_core::swap::Memo,
        token: bool,
    ) -> Result<Value, String> {
        let (_, _, scan) = self.evm_context(coin)?;
        let (net, server) = (&*self.0.tor, &scan.server);
        let ready = self.acct_ready(coin)?;
        let from = &ready.from;
        let usdt = keywarden_core::swap::TRON_USDT;
        let balance = u64::try_from(ready.balance).unwrap_or(u64::MAX);
        let r = tronres::load(net, server, from)?;
        let raw = if token {
            let have = ready
                .tokens
                .iter()
                .find(|(t, _)| t.contract == usdt)
                .map(|(_, have)| *have);
            if have.is_some_and(|have| u128::from(units) > have) {
                return Err(tr!("столько этого токена на адресе нет").to_string());
            }
            let parameter = format!("{}{units:064x}", abi_address(inbound)?);
            let energy = tronres::token_energy(net, server, from, usdt, &parameter)?;
            let burn = r.burn_for_token(energy) + r.memo_fee;
            if burn > balance {
                return Err(tr!(
                    "не хватает TRX на комиссию: нужно около {fee}",
                    fee = chains::amount(u128::from(burn), Coin::Tron, false)
                )
                .to_string());
            }
            let limit = (energy * r.energy_price * 6 / 5).max(1_000_000);
            let raw = tron_token_raw(net, server, from, inbound, usdt, u128::from(units), limit)?;
            with_memo(&raw, memo, true)?
        } else {
            // запас с верхом: пометка платная, а место в блоке с ней дороже
            let fee = r.memo_fee + TRON_RESERVE;
            if units == 0 || units.saturating_add(fee) > balance {
                return Err(tr!("не хватает средств вместе с комиссией").to_string());
            }
            let raw = tron_raw(net, server, from, inbound, units)?;
            with_memo(&raw, memo, false)?
        };
        self.acct_sign(coin, raw)
    }
}

/// Обмен из Ethereum и BNB в другую сеть: монета уходит вызовом роутера THORChain.
/// Номер перевода, газ и его цену потом впишет `dex::finish`.
fn thor_deposit(
    coin: Coin,
    q: &swap::Quote,
    amount: u64,
    memo: keywarden_core::swap::Memo,
    now: u64,
) -> Result<evm::Tx, String> {
    let chain_id = evm::chain_id(coin == Coin::Bnb, false);
    let router = keywarden_core::swap::evm_router(chain_id)
        .ok_or_else(|| tr!("такую пару здесь не поменять").to_string())?;
    // сервер называет роутер сам: по устаревшему обмен бы не состоялся
    let named = q.router.as_deref().and_then(|r| evm::parse_address(r).ok());
    if named != Some(router) {
        return Err(tr!("Контракт обмена в сети сменился: обновите Keywarden").to_string());
    }
    // THORChain считает в единицах 10^-8, сеть в 10^-18
    let value = u128::from(amount) * 10u128.pow(10);
    let deposit = keywarden_core::swap::Deposit {
        vault: evm::parse_address(&q.inbound)?,
        amount: value,
        memo,
        expiry: now + 900,
    };
    Ok(evm::Tx {
        nonce: 0,
        gas_price: 0,
        gas: 0,
        to: router,
        value,
        data: deposit.data(),
        chain_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ETH: &str = "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045";
    const BTC: &str = "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu";

    fn thor(expiry: i64) -> swap::Quote {
        swap::Quote {
            inbound: ETH.into(),
            router: None,
            expected: 2_500_000,
            min_in: 10_000,
            expiry,
            seconds: 601,
            fee_bps: 135,
        }
    }

    #[test]
    fn rate_keeps_six_digits_and_drops_zeros() {
        assert_eq!(
            rate_text(1_000_000, 6, 2_500_000, 6).as_deref(),
            Some("2.5")
        );
        assert_eq!(
            rate_text(100_000_000, 8, 6_512_345_678_900, 8).as_deref(),
            Some("65123.5")
        );
        assert_eq!(rate_text(0, 8, 1, 8), None);
    }

    #[test]
    fn form_reads_what_to_get() {
        let there = form(&json!({"there": "btc", "amount": " 0,5 ", "slip": 9})).unwrap();
        assert_eq!(there.get, Asset::There(Coin::Btc));
        assert_eq!((there.amount.as_str(), there.slip), ("0.5", 2));
        let here = form(&json!({"here": 2, "give": 1, "dest_more": 99})).unwrap();
        assert_eq!((here.get, here.give), (Asset::Here(2), 1));
        assert_eq!(here.dest_more, OWN_MAX - 1);
        assert!(form(&json!({"there": "нет такой"})).is_err());
    }

    #[test]
    fn typed_address_must_belong_to_the_target_network() {
        assert!(fits(Coin::Eth, Asset::Here(1), ETH));
        assert!(!fits(Coin::Tron, Asset::Here(1), ETH));
        assert!(fits(Coin::Eth, Asset::There(Coin::Btc), BTC));
        assert!(!fits(Coin::Eth, Asset::There(Coin::Btc), ETH));
    }

    #[test]
    fn networks_that_swap() {
        assert!(can_swap(Coin::Btc) && can_swap(Coin::Tron) && can_swap(Coin::Eth));
        assert!(!can_swap(Coin::Sol));
        assert!(swaps_here(Coin::Bnb) && !swaps_here(Coin::Doge));
    }

    #[test]
    fn quote_is_compared_with_the_market() {
        // 1 ETH за 0.025 BTC: при ETH 2500 и BTC 100000 это ровно рынок
        let mut asked = Asked {
            coin: Coin::Eth,
            give: 0,
            get: Asset::There(Coin::Btc),
            dest: BTC.into(),
            bps: 300,
            quoted: Quoted::Thor(100_000_000, thor(1_000)),
            routes: vec![],
        };
        let coins = HashMap::from([(Coin::Eth, 2500.0), (Coin::Btc, 100_000.0)]);
        let stables = HashMap::new();
        let prices = Prices {
            fiat: "usd",
            coins: &coins,
            stables: &stables,
        };
        let fair = market_json(&asked, &[], &prices);
        assert_eq!(
            (fair["loss"].as_str(), fair["warn"].as_bool()),
            (Some("0.0%"), Some(false))
        );
        // при BTC 120000 те же 0.025 BTC стоят дороже: обмен выгоднее рынка, не тревожим
        let dear = HashMap::from([(Coin::Eth, 2500.0), (Coin::Btc, 120_000.0)]);
        let prices_dear = Prices {
            coins: &dear,
            ..prices
        };
        assert_eq!(market_json(&asked, &[], &prices_dear)["warn"], false);
        // а при ETH 3000 за тот же эфир дают на 16.7% меньше рынка
        let cheap = HashMap::from([(Coin::Eth, 3000.0), (Coin::Btc, 100_000.0)]);
        let prices_cheap = Prices {
            coins: &cheap,
            ..prices
        };
        let bad = market_json(&asked, &[], &prices_cheap);
        assert_eq!(
            (bad["loss"].as_str(), bad["warn"].as_bool()),
            (Some("16.7%"), Some(true))
        );
        // цены одной из сторон нет: сверять не с чем
        asked.get = Asset::There(Coin::Sol);
        assert!(market_json(&asked, &[], &prices).is_null());
    }

    #[test]
    fn cross_network_quote_is_described_for_the_window() {
        let asked = Asked {
            coin: Coin::Eth,
            give: 0,
            get: Asset::There(Coin::Btc),
            dest: BTC.into(),
            bps: 300,
            quoted: Quoted::Thor(100_000_000, thor(1_000)),
            routes: vec![],
        };
        let body = quote_json(&asked, &[], 999, Some(50_000_000));
        assert_eq!(body["get"], "0.025 BTC");
        // отдаётся 1 ETH, а на адресе половина: обменять нечем
        assert_eq!(
            (body["short"].clone(), body["have"].clone()),
            (json!(true), json!("0.5 ETH"))
        );
        // допуск 3%: меньше этого обмен не отдаст
        assert_eq!(body["floor"], "0.02425 BTC");
        assert_eq!(
            quote_json(&asked, &[], 999, Some(100_000_000))["short"],
            false
        );
        assert_eq!(brief("44.208479772499155411".into()), "44.20847977");
        assert_eq!(brief("5.000000000000000001".into()), "5");
        assert_eq!(body["rate"], "1 ETH = 0.025 BTC");
        assert_eq!(body["provider"], "THORChain");
        assert_eq!(body["expired"], false);
        assert_eq!(quote_json(&asked, &[], 1_000, None)["expired"], true);
    }

    #[test]
    fn thorchain_deposit_goes_to_the_known_router_only() {
        let memo = swap::memo(Coin::Btc, BTC, &thor(0), 300);
        // сервер не назвал роутер или назвал чужой: обмен не собирается
        assert!(thor_deposit(Coin::Eth, &thor(0), 100_000_000, memo.clone(), 0).is_err());
        let router = keywarden_core::swap::evm_router(1).unwrap();
        let named = swap::Quote {
            router: Some(evm::address_text(&router)),
            ..thor(0)
        };
        let tx = thor_deposit(Coin::Eth, &named, 100_000_000, memo, 50).unwrap();
        assert_eq!((tx.to, tx.value), (router, 1_000_000_000_000_000_000));
        assert!(!tx.data.is_empty());
    }
}
