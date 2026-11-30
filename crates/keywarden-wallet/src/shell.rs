//! Оболочка окна в стиле основного Keywarden: боковая панель с кошельками, строка с крошками
//! и действиями, список сетей слева от страницы сети.

use crate::chains;
use crate::create::Mode;
use crate::tor::Status;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;

/// Плитка сети: свой значок одной линией, без фирменных цветов.
pub(crate) fn coin_tile(coin: Coin, size: f32, theme: &Theme) -> Div {
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size * 0.25))
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary)
        .child(
            svg()
                .path(format!("line/{}.svg", coin.id()))
                .size(px((size * 0.58).round()))
                .text_color(theme.muted_foreground),
        )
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

    pub(crate) fn tor_text(&self, theme: &Theme) -> (Hsla, String) {
        match &self.tor_status {
            Status::Starting => (theme.warning, tr!("tor подключается").to_string()),
            Status::Ready => (theme.success, tr!("через tor").to_string()),
            Status::Failed(e) => (theme.danger, tr!("tor не работает: {e}", e = e)),
        }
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
        v_flex()
            .size_full()
            .when(self.networks.is_empty(), |d| {
                d.p_6().child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(tr!("Все сети скрыты. Включите нужные в настройках")),
                )
            })
            .when(!self.networks.is_empty(), |d| d.child(self.detail(cx)))
            .into_any_element()
    }
}

impl Render for WalletWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        window.set_rem_size(theme.font_size);
        #[cfg(debug_assertions)]
        let started = std::time::Instant::now();
        let on_wallet = matches!(self.page, Page::Wallet);
        // сводке, как и странице сети, нужна вся ширина
        let wide = on_wallet || matches!(self.page, Page::Overview | Page::Journal);
        if matches!(self.state, State::Locked) {
            self.ensure_unlock(window, cx);
        }
        if self.addr_query.is_none() {
            let input = cx.new(|cx| {
                gpui_kit::component::input::InputState::new(window, cx)
                    .placeholder(tr!("Метка или часть адреса"))
            });
            cx.subscribe(
                &input,
                |_, _, _: &gpui_kit::component::input::InputEvent, cx| cx.notify(),
            )
            .detach();
            self.addr_query = Some(input);
        }
        if std::mem::take(&mut self.section_stale) && on_wallet {
            // форма перевода у каждой сети своя и забирает клавиши себе: с неё уходим на первую
            // вкладку, иначе стрелки перестали бы листать сети
            let section = match self.section.min(self.sections() - 1) {
                2 => 0,
                other => other,
            };
            self.set_section(section, window, cx);
        }
        // поле контракта очищается здесь: в обработчике ответа сети окна под рукой нет
        if std::mem::take(&mut self.token_clear)
            && let Some(input) = &self.token_input
        {
            input.update(cx, |i, cx| i.set_value("", window, cx));
        }
        // фокус в поле ввода не трогаем; иначе он у окна, чтобы работали клавиши.
        // Стрелки и Ctrl+C принадлежат списку сетей только на странице кошелька.
        // окно поиска или выбора сервера убрано вместе с фокусом на его поле: без этого
        // клавиши ушли бы в никуда
        let open = self.search.is_some() || self.server_pick.is_some();
        let search_closed = std::mem::replace(&mut self.had_search, open) && !open;
        if search_closed
            || (!std::mem::take(&mut self.input_focused)
                && !self.focus.contains_focused(window, cx))
        {
            window.focus(&self.focus, cx);
        }
        let content = match &self.state {
            State::Loading => div().size_full().into_any_element(),
            State::Locked => self.unlock_page(cx),
            State::Unavailable(e) => self.unavailable_page(e, cx),
            State::Ready => {
                let page_id: usize = match &self.page {
                    Page::Wallet => 0,
                    Page::Settings(_) => 1,
                    Page::Create(_) => 2,
                    Page::Seed(_) => 3,
                    Page::Guide => 4,
                    Page::Overview => 5,
                    Page::Transfer(_) => 6,
                    Page::Journal => 7,
                };
                let page = match &self.page {
                    Page::Wallet => self.wallet_page(cx),
                    Page::Settings(form) => self.settings_page(form, cx),
                    Page::Create(form) => self.create_page(form, cx),
                    Page::Seed(view) => self.seed_page(view, cx),
                    Page::Guide => self.guide_page(cx),
                    Page::Overview => self.overview_page(cx),
                    Page::Journal => match &self.journal {
                        Some(journal) => journal.clone().into_any_element(),
                        None => div().into_any_element(),
                    },
                    Page::Transfer(form) => self.transfer_page(form, cx),
                };
                h_flex()
                    .size_full()
                    .items_start()
                    .child(self.sidebar(cx))
                    // содержимое по центру и не шире удобного: на большом экране не растягивается
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .justify_center()
                            .child(
                                div()
                                    .w_full()
                                    // странице сети нужна вся ширина: таблица адресов и граф
                                    .when(!wide, |d| d.max_w(px(960.)))
                                    .h_full()
                                    .child(page),
                            )
                            // страница проявляется при смене: кошелёк, настройки, журнал, сводка
                            .with_animation(
                                ("page", page_id),
                                Animation::new(std::time::Duration::from_millis(180))
                                    .with_easing(ease_out_quint()),
                                |el, t| el.opacity(0.4 + 0.6 * t),
                            ),
                    )
                    .into_any_element()
            }
        };
        #[cfg(debug_assertions)]
        if started.elapsed() > std::time::Duration::from_millis(30) {
            tracing::warn!("сборка кадра заняла {:?}", started.elapsed());
        }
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
            .on_action(cx.listener(|this, _: &OpenAsset, w, cx| {
                // Enter в поле ввода принадлежит полю: иначе страница прыгала бы на первую вкладку
                if this.focus.is_focused(w) {
                    this.open_network(this.coin, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &NextSection, w, cx| this.step_section(w, cx)))
            .on_action(cx.listener(|this, _: &OpenGuide, _, cx| this.open_guide(cx)))
            .on_action(cx.listener(|this, _: &Search, w, cx| this.toggle_search(w, cx)))
            .on_action(cx.listener(|this, _: &Overview, _, cx| this.open_overview(cx)))
            .on_action(cx.listener(|this, _: &OpenJournal, _, cx| this.open_journal(cx)))
            .on_action(cx.listener(|this, _: &ToggleTestnet, _, cx| {
                this.set_testnet(!this.config.testnet, cx)
            }))
            .size_full()
            .relative()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.font_family.clone())
            .child(content)
            // плавная прокрутка колесом, как в основном окне
            .child(keywarden_kit::smooth_scroll::listener())
            // тестовые сети нельзя не заметить: монеты там не настоящие
            .when(
                self.config.testnet && matches!(self.state, State::Ready),
                |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(px(3.))
                            .bg(theme.warning),
                    )
                },
            )
            .children(
                matches!(self.state, State::Ready)
                    .then(|| self.search_overlay(cx))
                    .flatten(),
            )
            .children(
                matches!(self.state, State::Ready)
                    .then(|| self.servers_overlay(cx))
                    .flatten(),
            )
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
