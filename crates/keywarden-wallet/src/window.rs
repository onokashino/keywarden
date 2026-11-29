//! Окно кошелька: записи «Криптокошелёк» из базы, их адреса во всех сетях и балансы через Tor.

use crate::chains::{self, Found};
use crate::tor::{Status, Tor};
use gpui_kit::component::button::Button;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{Event, Request, Response};
use keywarden_core::model::{EntryKind, EntrySummary};
use keywarden_core::search::Filter;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::client::{self, CallError};
use keywarden_kit::ui;
use std::sync::Arc;
use std::time::Duration;

actions!(
    wallet,
    [
        NextNetwork,
        PrevNetwork,
        CloseNetwork,
        NextWallet,
        PrevWallet,
        Refresh,
        CopyAddress
    ]
);
const CONTEXT: &str = "Wallet";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("down", NextNetwork, Some(CONTEXT)),
        KeyBinding::new("up", PrevNetwork, Some(CONTEXT)),
        KeyBinding::new("escape", CloseNetwork, Some(CONTEXT)),
        KeyBinding::new("alt-down", NextWallet, Some(CONTEXT)),
        KeyBinding::new("alt-up", PrevWallet, Some(CONTEXT)),
        KeyBinding::new("ctrl-r", Refresh, Some(CONTEXT)),
        KeyBinding::new("ctrl-c", CopyAddress, Some(CONTEXT)),
    ]);
}

enum State {
    Loading,
    Locked,
    Unavailable(String),
    Ready,
}

/// Открытое по аккаунту в одной сети.
#[derive(Clone)]
struct Account {
    xpub: Option<String>,
    address: String,
    path: String,
}

enum Balance {
    /// ждём Tor или ответ Keywarden
    Waiting,
    Loading,
    Ready(Found),
    Failed(String),
}

struct Network {
    coin: Coin,
    account: Option<Result<Account, String>>,
    balance: Balance,
}

pub struct WalletWindow {
    state: State,
    wallets: Vec<EntrySummary>,
    selected: Option<String>,
    networks: Vec<Network>,
    /// раскрытая сеть: адрес целиком и QR-код
    open: Option<Coin>,
    copied: Option<Coin>,
    /// номер выбора: ответы на прошлый выбор не должны попасть в текущий
    epoch: u64,
    tor: Arc<Tor>,
    tor_status: Status,
    focus: FocusHandle,
    tasks: Vec<Task<()>>,
}

/// Фирменный цвет сети и её значок из общего набора (у TRON значка нет).
fn brand(coin: Coin) -> (u32, Option<&'static str>) {
    match coin {
        Coin::Btc => (0xF7931A, Some("bitcoin")),
        Coin::Ltc => (0x9AA4B5, Some("litecoin")),
        Coin::Doge => (0xC2A633, Some("dogecoin")),
        Coin::Eth => (0x8C9EFF, Some("ethereum")),
        Coin::Bnb => (0xF0B90B, Some("bnbchain")),
        Coin::Sol => (0x9945FF, Some("solana")),
        Coin::Tron => (0xFF4D5E, None),
    }
}

fn coin_tile(coin: Coin, size: f32) -> Div {
    let (color, slug) = brand(coin);
    let color = rgb(color);
    let tile = div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size * 0.25))
        .border_1()
        .border_color(color.opacity(0.28))
        .bg(color.opacity(0.15));
    match slug {
        Some(slug) => tile.child(
            svg()
                .path(format!("brand/{slug}.svg"))
                .size(px((size * 0.56).round()))
                .text_color(color),
        ),
        None => tile.child(
            div()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(color)
                .child("TRX"),
        ),
    }
}

/// Адрес с серединой, заменённой многоточием: начало и конец человек сверяет глазами.
fn short(address: &str) -> String {
    let n = address.chars().count();
    if n <= 22 {
        return address.to_string();
    }
    let head: String = address.chars().take(10).collect();
    let tail: String = address.chars().skip(n - 8).collect();
    format!("{head}…{tail}")
}

impl WalletWindow {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            state: State::Loading,
            wallets: vec![],
            selected: None,
            networks: vec![],
            open: None,
            copied: None,
            epoch: 0,
            tor: Tor::start(),
            tor_status: Status::Starting,
            focus: cx.focus_handle(),
            tasks: vec![],
        };
        this.tasks.push(client::subscribe(cx, |this, e, cx| {
            if matches!(e, Event::Locked | Event::Unlocked | Event::Changed) {
                this.load(cx);
            }
        }));
        // Tor поднимается в своём потоке: следим за ним и начинаем запросы, как только готов
        this.tasks.push(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    let now = this.tor.status();
                    if now != this.tor_status {
                        this.tor_status = now;
                        this.fetch_all(false, cx);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        }));
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let req = Request::Search {
            query: String::new(),
            limit: 500,
            filter: Filter {
                kind: Some(EntryKind::CryptoWallet),
                ..Default::default()
            },
        };
        self.tasks.push(client::call(cx, req, |this, res, cx| {
            match res {
                Ok(Response::Entries { entries }) => {
                    this.state = State::Ready;
                    this.wallets = entries;
                    let current = this
                        .selected
                        .clone()
                        .filter(|id| this.wallets.iter().any(|w| &w.id == id));
                    match current.or_else(|| this.wallets.first().map(|w| w.id.clone())) {
                        // тот же кошелёк после правки базы: балансы заново не спрашиваем
                        Some(id) if this.selected.as_deref() == Some(id.as_str()) => {}
                        Some(id) => this.select(id, cx),
                        None => {
                            this.selected = None;
                            this.networks.clear();
                        }
                    }
                }
                Ok(_) => {}
                Err(CallError::Locked) => {
                    this.state = State::Locked;
                    this.selected = None;
                    this.networks.clear();
                    this.epoch += 1;
                }
                Err(e) => this.state = State::Unavailable(e.message()),
            }
            cx.notify();
        }));
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        self.epoch += 1;
        let epoch = self.epoch;
        self.selected = Some(id.clone());
        self.open = None;
        self.copied = None;
        self.networks = Coin::ALL
            .into_iter()
            .map(|coin| Network {
                coin,
                account: None,
                balance: Balance::Waiting,
            })
            .collect();
        for coin in Coin::ALL {
            let req = Request::WalletAccount {
                id: id.clone(),
                coin: coin.id().into(),
                network: "bitcoin".into(),
                script: match chains::script(coin) {
                    keywarden_core::wallet_derive::Script::Segwit => "segwit",
                    _ => "legacy",
                }
                .into(),
                account: 0,
            };
            self.tasks.push(client::call(cx, req, move |this, res, cx| {
                if this.epoch != epoch {
                    return;
                }
                let account = match res {
                    Ok(Response::WalletAccount {
                        xpub,
                        address,
                        path,
                        ..
                    }) => Ok(Account {
                        xpub,
                        address,
                        path,
                    }),
                    Ok(_) => Err(tr!("неожиданный ответ Keywarden").into()),
                    Err(e) => Err(e.message()),
                };
                if let Some(n) = this.networks.iter_mut().find(|n| n.coin == coin) {
                    n.account = Some(account);
                }
                this.fetch(coin, false, cx);
                cx.notify();
            }));
        }
        cx.notify();
    }

    fn fetch_all(&mut self, again: bool, cx: &mut Context<Self>) {
        for coin in Coin::ALL {
            self.fetch(coin, again, cx);
        }
    }

    /// Спросить баланс сети. `again`: спросить, даже если ответ уже есть.
    fn fetch(&mut self, coin: Coin, again: bool, cx: &mut Context<Self>) {
        if !self.tor.ready() {
            return;
        }
        let tor = self.tor.clone();
        let Some(n) = self.networks.iter_mut().find(|n| n.coin == coin) else {
            return;
        };
        let Some(Ok(account)) = n.account.clone() else {
            return;
        };
        match n.balance {
            Balance::Loading => return,
            Balance::Ready(_) | Balance::Failed(_) if !again => return,
            _ => {}
        }
        n.balance = Balance::Loading;
        let epoch = self.epoch;
        self.tasks.push(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    chains::find(
                        &|key| tor.agent(key),
                        coin,
                        account.xpub.as_deref(),
                        &account.address,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                if let Some(n) = this.networks.iter_mut().find(|n| n.coin == coin) {
                    n.balance = match found {
                        Ok(f) => Balance::Ready(f),
                        Err(e) => {
                            tracing::debug!("{}: {e}", coin.id());
                            Balance::Failed(e)
                        }
                    };
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Адрес для получения в сети: свежий, если обход адресов уже прошёл, иначе первый.
    fn receive(n: &Network) -> Option<String> {
        match (&n.account, &n.balance) {
            (_, Balance::Ready(f)) if !f.receive.is_empty() => Some(f.receive.clone()),
            (Some(Ok(a)), _) => Some(a.address.clone()),
            _ => None,
        }
    }

    /// Стрелки вверх и вниз: раскрыть соседнюю сеть.
    fn step_network(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.networks.len() as isize;
        if n == 0 {
            return;
        }
        let at = self
            .open
            .and_then(|c| self.networks.iter().position(|x| x.coin == c));
        let next = match at {
            Some(i) => (i as isize + by).rem_euclid(n),
            None if by > 0 => 0,
            None => n - 1,
        };
        self.open = Some(self.networks[next as usize].coin);
        self.copied = None;
        cx.notify();
    }

    fn step_wallet(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.wallets.len() as isize;
        let at = self
            .wallets
            .iter()
            .position(|w| Some(w.id.as_str()) == self.selected.as_deref());
        if let Some(i) = at.filter(|_| n > 1) {
            let id = self.wallets[(i as isize + by).rem_euclid(n) as usize]
                .id
                .clone();
            self.select(id, cx);
        }
    }

    fn copy_address(&mut self, coin: Coin, cx: &mut Context<Self>) {
        let address = self
            .networks
            .iter()
            .find(|n| n.coin == coin)
            .and_then(Self::receive);
        if let Some(address) = address {
            cx.write_to_clipboard(ClipboardItem::new_string(address));
            self.copied = Some(coin);
            cx.notify();
        }
    }

    fn notice(icon: IconName, title: String, text: String, cx: &App) -> Div {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(ui::icon_tile(icon, 48., theme))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(420.))
                    .text_center()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(text),
            )
    }

    fn tor_line(&self, theme: &Theme) -> Div {
        let (color, text) = match &self.tor_status {
            Status::Starting => (theme.warning, tr!("Tor подключается").to_string()),
            Status::Ready => (theme.success, tr!("Через Tor").to_string()),
            Status::Failed(e) => (theme.danger, tr!("Tor не работает: {e}", e = e)),
        };
        h_flex()
            .gap_2()
            .px_2()
            .py_2()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(color))
            .child(div().min_w_0().child(text))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        v_flex()
            .w(px(240.))
            .flex_shrink_0()
            .h_full()
            .p_2()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .gap_1()
                    .children(self.wallets.iter().map(|w| {
                        let active = self.selected.as_deref() == Some(w.id.as_str());
                        let id = w.id.clone();
                        h_flex()
                            .id(SharedString::from(format!("wallet-{}", w.id)))
                            .gap_2()
                            .px_2()
                            .py_1p5()
                            .rounded_md()
                            .cursor_pointer()
                            .when(active, |d| d.bg(theme.secondary))
                            .hover(|d| d.bg(theme.secondary))
                            .child(ui::icon_tile(IconName::Wallet, 28., &theme))
                            .child(div().min_w_0().truncate().text_sm().child(w.title.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.selected.as_deref() != Some(id.as_str()) {
                                    this.select(id.clone(), cx);
                                }
                            }))
                    })),
            )
            .child(self.tor_line(&theme))
    }

    /// Правая часть строки сети: баланс, ожидание или причина, по которой его нет.
    fn balance_cell(n: &Network, theme: &Theme) -> AnyElement {
        let muted = |text: String| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        };
        match (&n.account, &n.balance) {
            (Some(Err(_)), _) => muted(tr!("нет в этом кошельке").into()),
            (_, Balance::Ready(f)) => div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .font_family(theme.mono_font_family.clone())
                .child(chains::amount(f.units, n.coin))
                .into_any_element(),
            (_, Balance::Failed(e)) => div()
                .max_w(px(260.))
                .truncate()
                .text_xs()
                .text_color(theme.danger)
                .child(e.clone())
                .into_any_element(),
            (_, Balance::Loading) => Spinner::new()
                .small()
                .color(theme.muted_foreground)
                .into_any_element(),
            (_, Balance::Waiting) => muted(tr!("ждёт Tor").into()),
        }
    }

    fn network_row(&self, n: &Network, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let coin = n.coin;
        let open = self.open == Some(coin);
        let receive = Self::receive(n);
        let row = h_flex()
            .id(SharedString::from(format!("net-{}", coin.id())))
            .gap_3()
            .px_3()
            .py_2p5()
            .cursor_pointer()
            .hover(|d| d.bg(theme.secondary.opacity(0.5)))
            .child(coin_tile(coin, 34.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(coin.label()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .font_family(theme.mono_font_family.clone())
                            .child(match (&n.account, &receive) {
                                (Some(Err(e)), _) => e.clone(),
                                (_, Some(a)) => short(a),
                                _ => String::new(),
                            }),
                    ),
            )
            .child(Self::balance_cell(n, &theme))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open = (this.open != Some(coin)).then_some(coin);
                this.copied = None;
                cx.notify();
            }));
        let card = v_flex()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.list_even)
            .overflow_hidden()
            .child(row);
        let (true, Some(address)) = (open, receive) else {
            return card;
        };
        let path = match &n.account {
            Some(Ok(a)) => a.path.clone(),
            _ => String::new(),
        };
        card.child(
            h_flex()
                .gap_5()
                .p_4()
                .items_start()
                .border_t_1()
                .border_color(theme.border)
                .child(ui::qr_element(&address))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .child(ui::field_label(tr!("Адрес для получения"), &theme))
                        .child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(theme.secondary)
                                .text_sm()
                                .font_family(theme.mono_font_family.clone())
                                .child(address),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new(SharedString::from(format!("copy-{}", coin.id())))
                                        .outline()
                                        .label(if self.copied == Some(coin) {
                                            tr!("Скопировано")
                                        } else {
                                            tr!("Скопировать")
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_address(coin, cx)
                                        })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "refresh-{}",
                                        coin.id()
                                    )))
                                    .outline()
                                    .label(tr!("Обновить баланс"))
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| this.fetch(coin, true, cx),
                                    )),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .font_family(theme.mono_font_family.clone())
                                .child(format!("m/{path}")),
                        )
                        .when(coin.has_scripts() || coin == Coin::Doge, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr!("Адрес меняется после каждого поступления: так переводы труднее связать между собой")),
                            )
                        }),
                ),
        )
    }

    fn detail(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let title = self
            .wallets
            .iter()
            .find(|w| Some(w.id.as_str()) == self.selected.as_deref())
            .map(|w| w.title.clone())
            .unwrap_or_default();
        let rows: Vec<Div> = self
            .networks
            .iter()
            .map(|n| self.network_row(n, cx))
            .collect();
        v_flex()
            .id("detail")
            .flex_1()
            .min_w_0()
            .h_full()
            .p_6()
            .gap_4()
            .overflow_y_scroll()
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        Button::new("refresh")
                            .outline()
                            .label(tr!("Обновить"))
                            .on_click(cx.listener(|this, _, _, cx| this.fetch_all(true, cx))),
                    ),
            )
            .child(v_flex().gap_2().children(rows))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr!("Отправки пока нет: кошелёк только показывает балансы и адреса. Ключи остаются в Keywarden")),
            )
    }
}

impl Render for WalletWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        window.set_rem_size(theme.font_size);
        let content = match &self.state {
            State::Loading => div().size_full().into_any_element(),
            State::Locked => Self::notice(
                IconName::Lock,
                tr!("База заблокирована").into(),
                tr!("Разблокируйте Keywarden: кошелёк берёт ключи из него").into(),
                cx,
            )
            .into_any_element(),
            State::Unavailable(e) => Self::notice(
                IconName::Wallet,
                tr!("Keywarden не отвечает").into(),
                e.clone(),
                cx,
            )
            .into_any_element(),
            State::Ready if self.wallets.is_empty() => Self::notice(
                IconName::Wallet,
                tr!("Кошельков пока нет").into(),
                tr!(
                    "Добавьте в Keywarden запись «Криптокошелёк» с сид-фразой, и она появится здесь"
                )
                .into(),
                cx,
            )
            .into_any_element(),
            State::Ready => h_flex()
                .size_full()
                .items_start()
                .child(self.sidebar(cx))
                .child(self.detail(cx))
                .into_any_element(),
        };
        if !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NextNetwork, _, cx| this.step_network(1, cx)))
            .on_action(cx.listener(|this, _: &PrevNetwork, _, cx| this.step_network(-1, cx)))
            .on_action(cx.listener(|this, _: &CloseNetwork, _, cx| {
                this.open = None;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NextWallet, _, cx| this.step_wallet(1, cx)))
            .on_action(cx.listener(|this, _: &PrevWallet, _, cx| this.step_wallet(-1, cx)))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| this.fetch_all(true, cx)))
            .on_action(cx.listener(|this, _: &CopyAddress, _, cx| {
                if let Some(coin) = this.open {
                    this.copy_address(coin, cx);
                }
            }))
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.font_family.clone())
            .child(content)
    }
}

pub fn options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(980.), px(720.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Keywarden Wallet".into()),
            ..Default::default()
        }),
        app_id: Some("keywarden-wallet".into()),
        window_min_size: Some(size(px(720.), px(460.))),
        ..Default::default()
    }
}
