//! keywarden-walletd: служба кошелька без окна. Запросы читает со стандартного ввода,
//! ответы и события пишет в стандартный вывод, по строке JSON на сообщение. Живёт, пока
//! жив её ввод: окно закрылось, служба завершилась.

use keywarden_wallet_core::config::Config;
use keywarden_wallet_core::service::{self, Service};
use std::io::{BufRead, Write};
use std::sync::Arc;

fn main() {
    keywarden_core::platform::no_core_dumps();
    {
        use tracing_subscriber::Layer as _;
        use tracing_subscriber::layer::SubscriberExt as _;
        use tracing_subscriber::util::SubscriberInitExt as _;
        // стандартный вывод занят протоколом: сообщения программы идут только в stderr
        let terminal = tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "warn".into()),
            );
        tracing_subscriber::registry()
            .with(terminal)
            .with(keywarden_wallet_core::journal::Layer)
            .init();
    }
    // у библиотек TLS включены разные наборы возможностей: без явного выбора rustls паникует
    let _ = rustls::crypto::ring::default_provider().install_default();
    // запросы идут в выбранное хранилище: базу Keywarden или своё
    if Config::load().storage == "own" {
        keywarden_wallet_core::storage::apply(true);
        // свой движок служба запускает сама; это занимает до пары секунд
        if let Err(e) = keywarden_core::ipc::start_daemon(keywarden_wallet_core::storage::OWN) {
            tracing::warn!("своё хранилище не запустилось: {e}");
        }
    }
    let emit: service::Emit = Arc::new(|message| {
        let mut out = std::io::stdout().lock();
        // окно закрыло свой конец: писать некому, служба завершится по концу ввода
        let _ = writeln!(out, "{message}");
        let _ = out.flush();
    });
    let service = Service::start(emit, service::daemon());
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if !line.trim().is_empty() {
            service.handle_line(&line);
        }
    }
    Config::flush();
}
