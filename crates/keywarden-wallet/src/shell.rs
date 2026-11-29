//! Оболочка окна в стиле основного Keywarden: боковая панель с кошельками, строка с крошками
//! и действиями, список сетей слева от страницы сети.

use crate::chains;
use crate::create::Mode;
use crate::tor::Status;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme, h_flex, v_flex};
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

/// Элемент по своей ширине: в строке настроек переключатель или кнопка иначе растягиваются
/// на всю строку.
pub(crate) fn hug(el: impl IntoElement) -> Div {
    h_flex().child(el)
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

    /// Верхняя строка: кошельки вкладками слева, состояние и действия справа.
    fn topbar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let (dot, tor) = self.tor_text(&theme);
        let on_wallet = matches!(self.page, Page::Wallet);
        h_flex()
            .h(px(56.))
            .flex_shrink_0()
            .px_4()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(ui::icon_tile(IconName::Wallet, 32., &theme))
            .child(
                h_flex()
                    .id("wallet-tabs")
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .overflow_x_scroll()
                    .children(self.wallets.iter().map(|w| {
                        let active = on_wallet && self.selected.as_deref() == Some(w.id.as_str());
                        let id = w.id.clone();
                        h_flex()
                            .id(SharedString::from(format!("wallet-{}", w.id)))
                            .h(px(32.))
                            .flex_shrink_0()
                            .px_3()
                            .rounded_md()
                            .text_sm()
                            .cursor_pointer()
                            .border_1()
                            .border_color(transparent_black())
                            .when(active, |d| {
                                d.bg(theme.tab_active)
                                    .border_color(theme.border)
                                    .font_weight(FontWeight::MEDIUM)
                            })
                            .when(!active, |d| {
                                d.text_color(theme.muted_foreground)
                                    .hover(|d| d.text_color(theme.foreground))
                            })
                            .child(w.title.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.selected.as_deref() != Some(id.as_str())
                                    || !matches!(this.page, Page::Wallet)
                                {
                                    this.select(id.clone(), cx);
                                }
                            }))
                    }))
                    .child(
                        Button::new("new-wallet")
                            .ghost()
                            .small()
                            .icon(IconName::Plus)
                            .tooltip(tr!("Новый кошелёк"))
                            .on_click(
                                cx.listener(|this, _, w, cx| this.open_create(Mode::New, w, cx)),
                            ),
                    ),
            )
            // проверочные сети должны быть видны с любого экрана: монеты там не настоящие
            .when(self.config.testnet, |d| {
                d.child(ui::badge(tr!("проверочные сети"), theme.warning))
            })
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1p5()
                    .px_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(dot))
                    .child(tor),
            )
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
                    .ghost()
                    .icon(IconName::RefreshCw)
                    .tooltip(tr!("Обновить"))
                    .on_click(cx.listener(|this, _, _, cx| this.fetch_all(true, cx))),
            )
            .child(
                Button::new("guide")
                    .ghost()
                    .icon(IconName::Info)
                    .tooltip(tr!("Справка"))
                    .on_click(cx.listener(|this, _, _, cx| this.open_guide(cx))),
            )
            .child(
                Button::new("settings")
                    .ghost()
                    .icon(IconName::Settings)
                    .tooltip(tr!("Настройки кошелька"))
                    .on_click(cx.listener(|this, _, w, cx| this.open_settings(w, cx))),
            )
            .child(
                Button::new("lock")
                    .ghost()
                    .icon(IconName::Lock)
                    .tooltip(tr!("Заблокировать Keywarden"))
                    .on_click(cx.listener(|this, _, _, cx| this.lock(cx))),
            )
    }

    /// Карточка сети на главной: баланс и адрес для получения.
    fn asset_card(&self, n: &Network, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let coin = n.coin;
        let cursor = self.coin == coin;
        let receive = self.receive(n);
        let sub = match chains::test_network(coin) {
            Some(net) if self.config.testnet => net,
            _ => chains::symbol(coin),
        };
        let balance: AnyElement = match (&n.account, &n.balance) {
            (Some(Err(e)), _) => div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(e.clone())
                .into_any_element(),
            (_, Balance::Ready(f)) => div()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .font_family(theme.mono_font_family.clone())
                // пустые сети приглушены: взгляд сразу находит те, где есть деньги
                .when(f.units == 0, |d| d.text_color(theme.muted_foreground))
                .child(self.money(f.units, coin))
                .into_any_element(),
            (_, Balance::Failed(e)) => div()
                .text_sm()
                .text_color(theme.danger)
                .child(e.clone())
                .into_any_element(),
            (_, Balance::Loading) => h_flex()
                .gap_2()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(Spinner::new().small().color(theme.muted_foreground))
                .child(
                    match n.progress.load(std::sync::atomic::Ordering::Relaxed) {
                        0 => tr!("спрашиваю сеть через Tor").to_string(),
                        done => tr!("проверено адресов: {n}", n = done),
                    },
                )
                .into_any_element(),
            (_, Balance::Waiting) => div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(tr!("ждёт Tor"))
                .into_any_element(),
        };
        v_flex()
            .id(SharedString::from(format!("net-{}", coin.id())))
            .w(px(296.))
            .h(px(148.))
            .p_4()
            .justify_between()
            .rounded_lg()
            .border_1()
            .border_color(if cursor {
                theme.primary.opacity(0.55)
            } else {
                theme.border
            })
            .bg(theme.list_even)
            .cursor_pointer()
            .hover(|d| d.bg(theme.secondary.opacity(0.6)))
            .child(
                h_flex().gap_3().child(coin_tile(coin, 36.)).child(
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
                                .child(sub),
                        ),
                ),
            )
            .child(div().h(px(28.)).flex().items_center().child(balance))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .font_family(theme.mono_font_family.clone())
                            .child(receive.as_deref().map(short).unwrap_or_default()),
                    )
                    .when_some(receive, |d, address| {
                        let copied = self.copied.as_deref() == Some(address.as_str());
                        d.child(
                            Button::new(SharedString::from(format!("copy-{}", coin.id())))
                                .ghost()
                                .xsmall()
                                .icon(if copied {
                                    IconName::Check
                                } else {
                                    IconName::Copy
                                })
                                .tooltip(tr!("Скопировать адрес"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.copy(address.clone(), cx)
                                })),
                        )
                    }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_network(coin, cx)))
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

    /// Главная кошелька: сети карточками. Нажатие открывает сеть.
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
        if self.asset {
            return self.detail(cx).into_any_element();
        }
        let shown = self.networks.len();
        let sub = keywarden_core::i18n::plural(shown as u64, "сеть", "сети", "сетей");
        // сети с деньгами первыми, порядок внутри групп прежний
        let mut order: Vec<&Network> = self.networks.iter().collect();
        order.sort_by_key(|n| !matches!(&n.balance, Balance::Ready(f) if f.units > 0));
        let cards: Vec<_> = order.into_iter().map(|n| self.asset_card(n, cx)).collect();
        v_flex()
            .id("home")
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .gap_5()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_4()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_2xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.wallet_title()),
                            )
                            .child(div().text_sm().text_color(theme.muted_foreground).child(
                                match &self.updated {
                                    Some(at) => format!(
                                        "{shown} {sub} · {}",
                                        tr!("обновлено в {time}", time = at)
                                    ),
                                    None => format!("{shown} {sub}"),
                                },
                            )),
                    )
                    .child(
                        Button::new("seed")
                            .outline()
                            .icon(IconName::KeyRound)
                            .label(tr!("Сид-фраза"))
                            .on_click(cx.listener(|this, _, w, cx| this.open_seed(w, cx))),
                    ),
            )
            .when(shown == 0, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(tr!("Все сети скрыты. Включите нужные в настройках")),
                )
            })
            .child(
                h_flex()
                    .flex_shrink_0()
                    .flex_wrap()
                    .items_start()
                    .gap_3()
                    .children(cards),
            )
            .children(self.advice_panel(cx))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .flex_wrap()
                    .gap_x_5()
                    .gap_y_2()
                    .pb_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(ui::kbd_hint("enter", tr!("открыть сеть")))
                    .child(ui::kbd_hint("ctrl-c", tr!("адрес в буфер")))
                    .child(ui::kbd_hint("ctrl-r", tr!("обновить")))
                    .child(ui::kbd_hint("ctrl-h", tr!("скрыть суммы")))
                    .child(ui::kbd_hint("f1", tr!("справка"))),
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
                    Page::Guide => self.guide_page(cx),
                };
                v_flex()
                    .size_full()
                    .child(self.topbar(cx))
                    // содержимое по центру и не шире удобного: на большом экране не растягивается
                    .child(
                        h_flex()
                            .flex_1()
                            .min_h_0()
                            .justify_center()
                            .child(div().w_full().max_w(px(960.)).h_full().child(page)),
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
            .on_action(cx.listener(|this, _: &OpenAsset, _, cx| this.open_network(this.coin, cx)))
            .on_action(cx.listener(|this, _: &NextSection, _, cx| {
                if this.asset {
                    this.step_section(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &OpenGuide, _, cx| this.open_guide(cx)))
            .on_action(cx.listener(|this, _: &ToggleTestnet, _, cx| {
                this.set_testnet(!this.config.testnet, cx)
            }))
            .size_full()
            .relative()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.font_family.clone())
            .child(content)
            .when_some(self.toast.clone(), |d, (text, id)| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(28.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            h_flex()
                                .gap_2()
                                .px_3()
                                .py_1p5()
                                .rounded_lg()
                                .border_1()
                                .border_color(theme.primary.opacity(0.5))
                                .bg(theme.popover)
                                .shadow_lg()
                                .text_sm()
                                .child(
                                    gpui_kit::component::Icon::new(IconName::Check)
                                        .small()
                                        .text_color(theme.primary),
                                )
                                .child(text)
                                .with_animation(
                                    ("toast", id as usize),
                                    Animation::new(std::time::Duration::from_millis(140))
                                        .with_easing(ease_out_quint()),
                                    |el, t| el.opacity(t).mt(px(4. * (1. - t))),
                                ),
                        ),
                )
            })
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
