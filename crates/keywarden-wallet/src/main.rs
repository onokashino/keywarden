//! keywarden-wallet: кошелёк Bitcoin поверх Keywarden.
//!
//! Сид-фразы лежат в базе и из keywardend не выходят: кошелёк получает только открытый ключ
//! аккаунта (адреса, баланс) и просит демон подписать транзакцию, а тот показывает человеку,
//! куда и сколько уходит.

mod acctui;
mod advice;
mod contacts;
mod create;
mod evmui;
mod guide;
mod histui;
mod journal;
mod network;
mod overview;
mod seed;
mod sendui;
mod serverui;
mod settings;
mod shell;
mod sidebar;
mod signui;
mod solstake;
mod storage;
mod swapui;
mod tokui;
mod tronres;
mod unlock;
mod window;

use gpui_kit::*;
// логика без окна живёт в библиотеке; старые пути `crate::chains` и прочие остаются в силе
use keywarden_kit::{assets, theme, ui};
pub(crate) use keywarden_wallet_core::{
    activity, btc, chains, config, dex, electrum, history, rates, send, sun, swap, tokens, tor,
};

fn main() {
    keywarden_core::platform::no_core_dumps();
    {
        use tracing_subscriber::Layer as _;
        use tracing_subscriber::layer::SubscriberExt as _;
        use tracing_subscriber::util::SubscriberInitExt as _;
        // в терминал идёт то, что просили через RUST_LOG; в журнал кошелька всё своё
        let terminal = tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "warn".into()),
            );
        tracing_subscriber::registry()
            .with(terminal)
            .with(journal::Layer)
            .init();
    }
    // обращения к Keywarden тоже видны в журнале: только название запроса и итог
    keywarden_kit::client::observe(|name, error, took| {
        let ms = took.as_millis();
        match error {
            None => journal::note(journal::Level::Info, format!("Keywarden: {name} · {ms} ms")),
            Some(e) => journal::note(
                journal::Level::Warn,
                format!("Keywarden: {name} · {ms} ms · {e}"),
            ),
        }
    });
    // у библиотек TLS включены разные наборы возможностей: без явного выбора rustls паникует
    let _ = rustls::crypto::ring::default_provider().install_default();
    // --probe СЕТЬ XPUB|АДРЕС [--test] [--server АДРЕС]: спросить баланс без окна и ключей
    // (проверка связи через Tor и серверов; печатает ответ и время)
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--probe") {
        std::process::exit(probe(&args[i + 1..]));
    }
    // запросы идут в выбранное хранилище: базу Keywarden или своё
    let own = config::Config::load().storage == "own";
    storage::apply(own);
    application().with_assets(assets::AppAssets).run(|cx| {
        gpui_kit::init(cx);
        gpui_kit::component::set_locale(keywarden_core::i18n::current());
        theme::init(cx);
        window::bind_keys(cx);
        let main = open_window(shell::options(cx), cx, |window, cx| {
            ui::hide_from_capture(window, keywarden_core::capture::enabled("keywarden-wallet"));
            cx.new(window::WalletWindow::new)
        })
        .expect("не удалось открыть окно");
        // окно журнала кошелёк не держит: он закрывается вместе с главным окном
        cx.on_window_closed(move |cx, _| {
            if !cx
                .windows()
                .iter()
                .any(|w| w.window_id() == main.0.window_id())
            {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
    config::Config::flush();
    // своё хранилище без окна кошелька открытым не оставляем
    if config::Config::load().storage == "own" {
        let _ = keywarden_kit::client::blocking(&keywarden_core::ipc::Request::Lock);
    }
}

/// Диагностика сети: баланс по открытому ключу аккаунта или адресу, без окна и без Keywarden.
fn probe(args: &[String]) -> i32 {
    use keywarden_core::wallet_derive::Coin;
    let flag = |name: &str| args.iter().position(|a| a == name);
    let (Some(coin), Some(what)) = (
        args.first()
            .and_then(|id| Coin::ALL.into_iter().find(|c| c.id() == id)),
        args.get(1),
    ) else {
        eprintln!(
            "keywarden-wallet --probe btc|ltc|doge|eth|bnb|sol|tron XPUB|ADDRESS [--test] [--server URL]"
        );
        return 2;
    };
    let test = flag("--test").is_some();
    let server = flag("--server")
        .and_then(|i| args.get(i + 1).cloned())
        .unwrap_or_else(|| chains::default_server(coin, test).into());
    let tor = tor::Tor::start();
    let started = std::time::Instant::now();
    while !tor.ready() {
        if let tor::Status::Failed(e) = tor.status() {
            eprintln!("Tor: {e}");
            return 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    eprintln!("Tor: {:.1} s", started.elapsed().as_secs_f32());
    let asked = std::time::Instant::now();
    let many = chains::many_addresses(coin);
    let addresses = if many { vec![] } else { vec![what.clone()] };
    let found = chains::find(
        &*tor,
        &chains::Query {
            server: &server,
            coin,
            kind: chains::script(coin, ""),
            test,
            xpub: many.then_some(what.as_str()),
            addresses: &addresses,
        },
        &chains::Progress::new(0),
    );
    match found {
        Ok(f) => {
            let used = f.addresses.iter().filter(|a| a.used).count();
            println!(
                "{}  {}  addresses: {} checked, {} used  {:.1} s",
                server,
                chains::amount(f.units, coin, test),
                f.addresses.len(),
                used,
                asked.elapsed().as_secs_f32()
            );
            // у Solana: сеть сама проверяет собранный перевод, без подписи и отправки
            if coin == Coin::Sol {
                let to = "11111111111111111111111111111112";
                match acctui::sol_simulate(&*tor, &server, what, to, 1_000_000, None, 0) {
                    Ok(verdict) => println!("transfer check by the network: {verdict}"),
                    Err(e) => {
                        eprintln!("transfer check: {e}");
                        return 1;
                    }
                }
            }
            // у TRON: перевод собирает узел; проверяем, что его ответ мы разбираем до байта
            if coin == Coin::Tron {
                let to = "TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7";
                match acctui::tron_raw(&*tor, &server, what, to, 1) {
                    Ok(raw) => {
                        println!("transfer built by the node parses: {} bytes", raw.len() / 2)
                    }
                    Err(e) => {
                        eprintln!("transfer build: {e}");
                        return 1;
                    }
                }
            }
            // ресурсы адреса и заморозка: её тоже собирает узел, а мы разбираем до байта
            if coin == Coin::Tron {
                match tronres::load(&*tor, &server, what) {
                    Ok(r) => println!("resources: {r:?}"),
                    Err(e) => {
                        eprintln!("resources: {e}");
                        return 1;
                    }
                }
                let kind = keywarden_core::tron::StakeKind::Freeze;
                match tronres::stake_raw(&*tor, &server, what, kind, 1_000_000, true) {
                    Ok(raw) => println!("freeze built by the node parses: {} bytes", raw.len() / 2),
                    // у адреса без монет узел заморозку не соберёт: это не ошибка разбора
                    Err(e) => println!("freeze build: {e}"),
                }
            }
            // и перевод токена: первый известный токен сети, одна минимальная единица
            if let (Coin::Tron, Some(token)) = (coin, keywarden_core::tron::tokens(test).first()) {
                let to = "TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7";
                match acctui::tron_token_raw(
                    &*tor,
                    &server,
                    what,
                    to,
                    token.contract,
                    1,
                    30_000_000,
                ) {
                    Ok(raw) => println!(
                        "{} transfer built by the node parses: {} bytes",
                        token.symbol,
                        raw.len() / 2
                    ),
                    Err(e) => {
                        eprintln!("token transfer build: {e}");
                        return 1;
                    }
                }
            }
            // у Ethereum и BNB: счёт, цена газа и известные токены на адресе
            if matches!(coin, Coin::Eth | Coin::Bnb) {
                let chain = keywarden_core::evm::chain_id(coin == Coin::Bnb, test);
                match evmui::prepare(&*tor, &server, what, keywarden_core::evm::tokens(chain)) {
                    Ok(r) => println!(
                        "nonce {}  gas price {:.2} gwei  tokens: {}",
                        r.nonce,
                        r.gas_price as f64 / 1e9,
                        r.tokens
                            .iter()
                            .map(|(t, v)| format!(
                                "{} {}",
                                keywarden_core::evm::units_text(*v, t.decimals),
                                t.symbol
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    Err(e) => {
                        eprintln!("account: {e}");
                        return 1;
                    }
                }
            }
            // заодно то, что нужно отправке: монеты к трате и комиссии
            if chains::many_addresses(coin) {
                let asked = std::time::Instant::now();
                let path = match (test, coin) {
                    (true, _) => "84'/1'/0'",
                    (_, Coin::Ltc) => "84'/2'/0'",
                    _ => "84'/0'/0'",
                };
                let ready = send::Keys::new(what, "00000000", path, chains::script(coin, ""), test)
                    .and_then(|keys| btc::prepare(&*tor, &server, &keys, &f));
                match ready {
                    Ok(p) => println!(
                        "coins to spend: {}  fee rates sat/vB: {:.1} / {:.1} / {:.1}  {:.1} s",
                        p.utxos.len(),
                        p.rates[0],
                        p.rates[1],
                        p.rates[2],
                        asked.elapsed().as_secs_f32()
                    ),
                    Err(e) => {
                        eprintln!("coins and fees: {e}");
                        return 1;
                    }
                }
            }
            // история и связи адресов: только у сервера Electrum
            if coin == Coin::Btc && electrum::is_electrum(&server) {
                let asked = std::time::Instant::now();
                let query = chains::Query {
                    server: &server,
                    coin,
                    kind: chains::script(coin, ""),
                    test,
                    xpub: Some(what.as_str()),
                    addresses: &[],
                };
                match history::load(&*tor, &query, &f) {
                    Ok(h) => {
                        let l = history::links(&h);
                        println!(
                            "history: {} transactions, net {} sat; alone {}, groups {}, joins {}, reused {}  {:.1} s",
                            h.len(),
                            h.iter().map(|e| e.delta).sum::<i64>(),
                            l.alone.len(),
                            l.groups.len(),
                            l.joins.len(),
                            l.reused.len(),
                            asked.elapsed().as_secs_f32()
                        );
                    }
                    Err(e) => {
                        eprintln!("history: {e}");
                        return 1;
                    }
                }
            }
            0
        }
        Err(e) => {
            eprintln!("{server}: {e} ({:.1} s)", asked.elapsed().as_secs_f32());
            1
        }
    }
}
