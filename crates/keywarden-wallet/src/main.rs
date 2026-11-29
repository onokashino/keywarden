//! keywarden-wallet: кошелёк Bitcoin поверх Keywarden.
//!
//! Сид-фразы лежат в базе и из keywardend не выходят: кошелёк получает только открытый ключ
//! аккаунта (адреса, баланс) и просит демон подписать транзакцию, а тот показывает человеку,
//! куда и сколько уходит.

mod advice;
mod chains;
mod config;
mod create;
mod guide;
mod network;
mod seed;
mod settings;
mod shell;
mod storage;
mod tor;
mod unlock;
mod window;

use gpui_kit::*;
use keywarden_kit::{assets, theme};

fn main() {
    keywarden_core::platform::no_core_dumps();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    // запросы идут в выбранное хранилище: базу Keywarden или своё
    let own = config::Config::load().storage == "own";
    storage::apply(own);
    application().with_assets(assets::AppAssets).run(|cx| {
        gpui_kit::init(cx);
        gpui_kit::component::set_locale(keywarden_core::i18n::current());
        theme::init(cx);
        window::bind_keys(cx);
        open_window(shell::options(cx), cx, |_, cx| {
            cx.new(window::WalletWindow::new)
        })
        .expect("не удалось открыть окно");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
    // своё хранилище без окна кошелька открытым не оставляем
    if config::Config::load().storage == "own" {
        let _ = keywarden_kit::client::blocking(&keywarden_core::ipc::Request::Lock);
    }
}
