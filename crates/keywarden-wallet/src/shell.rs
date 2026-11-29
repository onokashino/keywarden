//! Оболочка окна в стиле основного Keywarden: боковая панель с кошельками, строка с крошками
//! и действиями, список сетей слева от страницы сети.

use crate::chains;
use crate::create::Mode;
use crate::tor::Status;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;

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

pub(crate) fn coin_tile(coin: Coin, size: f32) -> Div {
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
                .text_size(px((size * 0.28).round()))
                .font_weight(FontWeight::BOLD)
                .text_color(color)
                .child("TRX"),
        ),
    }
}

/// Адрес с серединой, заменённой многоточием: начало и конец человек сверяет глазами.
pub(crate) fn short(address: &str) -> String {
    let n = address.chars().count();
    if n <= 24 {
        return address.to_string();
    }
    let head: String = address.chars().take(11).collect();
    let tail: String = address.chars().skip(n - 9).collect();
    format!("{head}…{tail}")
}

impl WalletWindow {
    /// Сумма для показа: в режиме «скрывать балансы» точки вместо цифр.
    pub(crate) fn money(&self, units: u128, coin: Coin) -> String {
        if self.config.hide_balances {
            let t = if self.config.testnet { "t" } else { "" };
            format!("•••• {t}{}", chains::symbol(coin))
        } else {
            chains::amount(units, coin, self.config.testnet)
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

    pub(crate) fn tor_text(&self, theme: &Theme) -> (Hsla, String) {
        match &self.tor_status {
            Status::Starting => (theme.warning, tr!("Tor подключается").to_string()),
            Status::Ready => (theme.success, tr!("Через Tor").to_string()),
            Status::Failed(e) => (theme.danger, tr!("Tor не работает: {e}", e = e)),
        }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let (dot, tor) = self.tor_text(&theme);
        let on_wallet = matches!(self.page, Page::Wallet);
        v_flex()
            .w(px(264.))
            .flex_shrink_0()
            .h_full()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .h(px(72.))
                    .flex_shrink_0()
                    .px_4()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(ui::icon_tile(IconName::Wallet, 40., &theme))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Keywarden Wallet"),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(
                                        div().size(px(7.)).flex_shrink_0().rounded_full().bg(dot),
                                    )
                                    .child(div().min_w_0().truncate().child(tor)),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .id("wallets")
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .pb_3()
                    .gap_0p5()
                    .overflow_y_scroll()
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .pt_5()
                            .pb_1p5()
                            .pl_3()
                            .pr_1()
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.muted_foreground)
                                    .child(tr!("КОШЕЛЬКИ")),
                            )
                            .child(
                                Button::new("new-wallet-side")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Plus)
                                    .tooltip(tr!("Новый кошелёк"))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.open_create(Mode::New, w, cx)
                                    })),
                            ),
                    )
                    .children(self.wallets.iter().map(|w| {
                        let active = on_wallet && self.selected.as_deref() == Some(w.id.as_str());
                        let id = w.id.clone();
                        h_flex()
                            .id(SharedString::from(format!("wallet-{}", w.id)))
                            .relative()
                            .h(px(34.))
                            .flex_shrink_0()
                            .gap_3()
                            .px_3()
                            .rounded_lg()
                            .text_sm()
                            .cursor_pointer()
                            .text_color(if active {
                                theme.sidebar_accent_foreground
                            } else {
                                theme.sidebar_foreground
                            })
                            .when(active, |d| d.bg(theme.sidebar_accent))
                            .when(!active, |d| d.hover(|d| d.bg(theme.secondary)))
                            .when(active, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(-13.))
                                        .top(px(7.))
                                        .w(px(3.))
                                        .h(px(18.))
                                        .rounded_full()
                                        .bg(theme.primary),
                                )
                            })
                            .child(Icon::new(IconName::Wallet).small().text_color(if active {
                                theme.primary
                            } else {
                                theme.muted_foreground
                            }))
                            .child(div().flex_1().truncate().child(w.title.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.selected.as_deref() != Some(id.as_str())
                                    || !matches!(this.page, Page::Wallet)
                                {
                                    this.select(id.clone(), cx);
                                }
                            }))
                    })),
            )
            .child(
                h_flex()
                    .h(px(52.))
                    .flex_shrink_0()
                    .px_3()
                    .gap_1()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        Button::new("settings")
                            .ghost()
                            .icon(IconName::Settings)
                            .tooltip(tr!("Настройки кошелька"))
                            .on_click(cx.listener(|this, _, w, cx| this.open_settings(w, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("lock")
                            .ghost()
                            .icon(IconName::Lock)
                            .tooltip(tr!("Заблокировать Keywarden"))
                            .on_click(cx.listener(|this, _, _, cx| this.lock(cx))),
                    ),
            )
    }

    fn topbar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let here = match &self.page {
            Page::Wallet => self.wallet_title(),
            Page::Settings(_) => tr!("Настройки").to_string(),
            Page::Create(_) => tr!("Новый кошелёк").to_string(),
            Page::Seed(_) => tr!("Сид-фраза").to_string(),
        };
        h_flex()
            .h(px(56.))
            .flex_shrink_0()
            .px_6()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .text_sm()
            .child(
                Icon::new(IconName::Wallet)
                    .small()
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(tr!("Кошельки")),
            )
            .when(!here.is_empty(), |d| {
                d.child(
                    Icon::new(IconName::ChevronRight)
                        .xsmall()
                        .text_color(theme.muted_foreground),
                )
                .child(div().min_w_0().truncate().child(here))
            })
            .child(div().flex_1())
            // проверочные сети должны быть видны с любого экрана: монеты там не настоящие
            .when(self.config.testnet, |d| {
                d.child(ui::badge(tr!("проверочные сети"), theme.warning))
            })
            .child(
                Button::new("eye")
                    .ghost()
                    .icon(if self.config.hide_balances {
                        IconName::EyeOff
                    } else {
                        IconName::Eye
                    })
                    .tooltip(if self.config.hide_balances {
                        tr!("Показать суммы")
                    } else {
                        tr!("Скрыть суммы")
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_balances(cx))),
            )
            .child(
                Button::new("refresh")
                    .outline()
                    .icon(IconName::RefreshCw)
                    .label(tr!("Обновить"))
                    .on_click(cx.listener(|this, _, _, cx| this.fetch_all(true, cx))),
            )
            .child(
                Button::new("new-wallet")
                    .primary()
                    .icon(IconName::Plus)
                    .label(tr!("Новый кошелёк"))
                    .on_click(cx.listener(|this, _, w, cx| this.open_create(Mode::New, w, cx))),
            )
    }

    /// Правая часть строки сети: баланс, ожидание или причина, по которой его нет.
    fn balance_cell(&self, n: &Network, theme: &Theme) -> AnyElement {
        let muted = |text: String| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        };
        match (&n.account, &n.balance) {
            (Some(Err(_)), _) => muted(tr!("нет в кошельке").into()),
            (_, Balance::Ready(f)) => div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .font_family(theme.mono_font_family.clone())
                .child(self.money(f.units, n.coin))
                .into_any_element(),
            (_, Balance::Failed(_)) => div()
                .text_xs()
                .text_color(theme.danger)
                .child(tr!("нет связи"))
                .into_any_element(),
            (_, Balance::Loading) => Spinner::new()
                .small()
                .color(theme.muted_foreground)
                .into_any_element(),
            (_, Balance::Waiting) => muted(tr!("ждёт Tor").into()),
        }
    }

    fn network_list(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        v_flex()
            .id("networks")
            .w(px(340.))
            .flex_shrink_0()
            .h_full()
            .p_3()
            .gap_0p5()
            .border_r_1()
            .border_color(theme.border)
            .overflow_y_scroll()
            .children(self.networks.iter().map(|n| {
                let coin = n.coin;
                let active = self.coin == coin;
                h_flex()
                    .id(SharedString::from(format!("net-{}", coin.id())))
                    .h(px(56.))
                    .flex_shrink_0()
                    .gap_3()
                    .px_3()
                    .rounded_lg()
                    .cursor_pointer()
                    .when(active, |d| d.bg(theme.secondary))
                    .when(!active, |d| d.hover(|d| d.bg(theme.secondary.opacity(0.5))))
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
                                    .child(match chains::test_network(coin) {
                                        Some(net) if self.config.testnet => net,
                                        _ => chains::symbol(coin),
                                    }),
                            ),
                    )
                    .child(self.balance_cell(n, &theme))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_network(coin, cx)))
            }))
    }

    /// Шапка страницы: значок, название и одна строка о содержимом, действия справа.
    pub(crate) fn page_head(
        icon: IconName,
        title: String,
        sub: String,
        actions: impl IntoElement,
        theme: &Theme,
    ) -> Div {
        h_flex()
            .flex_shrink_0()
            .px_6()
            .py_5()
            .gap_4()
            .border_b_1()
            .border_color(theme.border)
            .child(ui::icon_tile(icon, 44., theme))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(sub),
                    ),
            )
            .child(actions)
    }

    fn wallet_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        if self.wallets.is_empty() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_4()
                .child(ui::icon_tile(IconName::Wallet, 48., &theme))
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr!("Кошельков пока нет")),
                )
                .child(
                    div()
                        .max_w(px(440.))
                        .text_center()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(tr!("Создайте новый или перенесите существующий по сид-фразе. Фраза сохранится в Keywarden и из него не выходит")),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("empty-new")
                                .primary()
                                .icon(IconName::Plus)
                                .label(tr!("Создать кошелёк"))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.open_create(Mode::New, w, cx)
                                })),
                        )
                        .child(
                            Button::new("empty-import")
                                .outline()
                                .icon(IconName::Import)
                                .label(tr!("Импортировать фразу"))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.open_create(Mode::Import, w, cx)
                                })),
                        ),
                )
                .into_any_element();
        }
        let shown = self.networks.len();
        let sub = keywarden_core::i18n::plural(shown as u64, "сеть", "сети", "сетей");
        v_flex()
            .size_full()
            .child(Self::page_head(
                IconName::Wallet,
                self.wallet_title(),
                format!("{shown} {sub}"),
                Button::new("seed")
                    .outline()
                    .icon(IconName::KeyRound)
                    .label(tr!("Сид-фраза"))
                    .on_click(cx.listener(|this, _, w, cx| this.open_seed(w, cx))),
                &theme,
            ))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(self.network_list(cx))
                    .child(self.detail(cx)),
            )
            .into_any_element()
    }
}

impl Render for WalletWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        window.set_rem_size(theme.font_size);
        let on_wallet = matches!(self.page, Page::Wallet);
        if matches!(self.state, State::Locked) {
            self.ensure_unlock(window, cx);
        }
        // фокус в поле ввода не трогаем; иначе он у окна, чтобы работали клавиши.
        // Стрелки и Ctrl+C принадлежат списку сетей только на странице кошелька.
        if !std::mem::take(&mut self.input_focused) && !self.focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        let content = match &self.state {
            State::Loading => div().size_full().into_any_element(),
            State::Locked => self.unlock_page(cx),
            State::Unavailable(e) => Self::notice(
                IconName::Wallet,
                tr!("Keywarden не отвечает").into(),
                e.clone(),
                cx,
            )
            .into_any_element(),
            State::Ready => {
                let page = match &self.page {
                    Page::Wallet => self.wallet_page(cx),
                    Page::Settings(form) => self.settings_page(form, cx),
                    Page::Create(form) => self.create_page(form, cx),
                    Page::Seed(view) => self.seed_page(view, cx),
                };
                h_flex()
                    .size_full()
                    .items_start()
                    .child(self.sidebar(cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.topbar(cx))
                            .child(div().flex_1().min_h_0().child(page)),
                    )
                    .into_any_element()
            }
        };
        div()
            .key_context(if on_wallet { CONTEXT } else { "WalletForm" })
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NextNetwork, _, cx| this.step_network(1, cx)))
            .on_action(cx.listener(|this, _: &PrevNetwork, _, cx| this.step_network(-1, cx)))
            .on_action(cx.listener(|this, _: &Back, _, cx| this.back(cx)))
            .on_action(cx.listener(|this, _: &NextWallet, _, cx| this.step_wallet(1, cx)))
            .on_action(cx.listener(|this, _: &PrevWallet, _, cx| this.step_wallet(-1, cx)))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| this.fetch_all(true, cx)))
            .on_action(cx.listener(|this, _: &CopyAddress, _, cx| this.copy_receive(cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, w, cx| this.open_settings(w, cx)))
            .on_action(cx.listener(|this, _: &NewWallet, w, cx| this.open_create(Mode::New, w, cx)))
            .on_action(cx.listener(|this, _: &ToggleBalances, _, cx| this.toggle_balances(cx)))
            .on_action(cx.listener(|this, _: &ShowSeed, w, cx| this.open_seed(w, cx)))
            .on_action(cx.listener(|this, _: &Confirm, w, cx| this.confirm(w, cx)))
            .on_action(cx.listener(|this, _: &ToggleTestnet, _, cx| {
                this.set_testnet(!this.config.testnet, cx)
            }))
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.font_family.clone())
            .child(content)
    }
}

pub fn options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1200.), px(760.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Keywarden Wallet".into()),
            ..Default::default()
        }),
        app_id: Some("keywarden-wallet".into()),
        window_min_size: Some(size(px(960.), px(560.))),
        ..Default::default()
    }
}
