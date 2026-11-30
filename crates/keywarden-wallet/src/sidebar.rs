//! Меню окна: узкая рейка со значками кошельков и рядом список сетей выбранного кошелька.
//! У каждого кошелька свой цвет и значок: они лежат в его записи и переезжают вместе с базой.

use crate::create::Mode;
use crate::shell::coin_tile;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{Request, Response};
use keywarden_core::model::{EntryPatch, FieldSet};
use keywarden_core::tr;
use keywarden_kit::client;
use keywarden_kit::glyphs;

/// Цвета кошельков на выбор.
pub(crate) const COLORS: [u32; 9] = [
    0x8B6CFF, 0x62B6FF, 0x3ECFB4, 0x7BCF5A, 0xF0B34A, 0xF2854E, 0xF2646A, 0xE97BD0, 0xA3A3B2,
];
/// Поля записи кошелька, в которых лежит его вид.
const COLOR_FIELD: &str = "look:color";
const ICON_FIELD: &str = "look:icon";

/// Вид кошелька в меню: номер цвета и название значка.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Look {
    pub color: usize,
    pub icon: String,
}

/// Вид из полей записи; чего в записи нет или что испорчено, берётся по умолчанию.
pub(crate) fn look_from(color: Option<&str>, icon: Option<&str>, fallback: usize) -> Look {
    Look {
        color: color
            .and_then(|c| c.parse::<usize>().ok())
            .filter(|c| *c < COLORS.len())
            .unwrap_or(fallback % COLORS.len()),
        icon: icon
            .filter(|i| glyphs::WALLET.contains(i))
            .unwrap_or(glyphs::WALLET[0])
            .to_string(),
    }
}

fn line_icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(format!("line/{name}.svg"))
        .size(px(size))
        .text_color(color)
}

/// Плитка со значком кошелька в его цвете.
pub(crate) fn wallet_tile(look: &Look, size: f32, active: bool) -> Div {
    let color: Hsla = rgb(COLORS[look.color]).into();
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size * 0.28))
        .border_1()
        .border_color(color.opacity(if active { 1.0 } else { 0.34 }))
        .bg(color.opacity(if active { 0.24 } else { 0.14 }))
        .child(line_icon(&look.icon, (size * 0.5).round(), color))
}

impl WalletWindow {
    pub(crate) fn look(&self, id: &str) -> Look {
        let at = self.wallets.iter().position(|w| w.id == id).unwrap_or(0);
        self.looks
            .get(id)
            .cloned()
            .unwrap_or_else(|| look_from(None, None, at))
    }

    /// Вид каждого кошелька лежит в его записи: спрашиваем записи по одной.
    pub(crate) fn load_looks(&mut self, cx: &mut Context<Self>) {
        for (at, w) in self.wallets.iter().enumerate() {
            let id = w.id.clone();
            let req = Request::Get {
                id: id.clone(),
                reveal: false,
            };
            self.tasks.push(client::call(cx, req, move |this, res, cx| {
                if let Ok(Response::Entry { entry }) = res {
                    let field = |name: &str| {
                        entry
                            .fields
                            .iter()
                            .find(|f| f.name == name)
                            .and_then(|f| f.value.as_ref())
                            .map(|v| v.expose().to_string())
                    };
                    let look = look_from(
                        field(COLOR_FIELD).as_deref(),
                        field(ICON_FIELD).as_deref(),
                        at,
                    );
                    this.looks.insert(id.clone(), look);
                    cx.notify();
                }
            }));
        }
    }

    fn set_look(&mut self, look: Look, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let field = |name: &str, value: String| FieldSet {
            name: name.into(),
            value: value.into(),
            protected: Some(false),
        };
        let patch = EntryPatch {
            set: vec![
                field(COLOR_FIELD, look.color.to_string()),
                field(ICON_FIELD, look.icon.clone()),
            ],
            ..Default::default()
        };
        self.looks.insert(id.clone(), look);
        cx.notify();
        self.tasks.push(client::call(
            cx,
            Request::Update { id, patch },
            |this, res, cx| {
                if let Err(e) = res {
                    this.flash(e.message(), cx);
                }
            },
        ));
    }

    /// Рейка: новый кошелёк закреплён сверху, под ним кошельки, внизу справка и настройки.
    fn rail(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let on_wallet = matches!(self.page, Page::Wallet);
        v_flex()
            .w(px(56.))
            .h_full()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .py_3()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .child(
                Button::new("new-wallet")
                    .outline()
                    .icon(IconName::Plus)
                    .tooltip(tr!("Новый кошелёк"))
                    .on_click(cx.listener(|this, _, w, cx| this.open_create(Mode::New, w, cx))),
            )
            .child(
                Button::new("overview")
                    .ghost()
                    .icon(IconName::List)
                    .tooltip(tr!("Все кошельки"))
                    .on_click(cx.listener(|this, _, _, cx| this.open_overview(cx))),
            )
            .child(
                Button::new("search")
                    .ghost()
                    .icon(IconName::Search)
                    .tooltip(tr!("Поиск: Ctrl+K"))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_search(w, cx))),
            )
            .child(div().w(px(24.)).h(px(1.)).flex_shrink_0().bg(theme.border))
            .child(
                v_flex()
                    .id("rail-wallets")
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .gap_2()
                    .overflow_y_scroll()
                    .children(self.wallets.iter().map(|w| {
                        let active = on_wallet && self.selected.as_deref() == Some(w.id.as_str());
                        let id = w.id.clone();
                        let title = w.title.clone();
                        div()
                            .id(SharedString::from(format!("wallet-{}", w.id)))
                            .flex_shrink_0()
                            .cursor_pointer()
                            .child(wallet_tile(&self.look(&w.id), 36., active))
                            // название видно только у выбранного кошелька: у остальных по наведению
                            .tooltip(move |window, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(title.clone())
                                    .build(window, cx)
                            })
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
                Button::new("journal")
                    .ghost()
                    .icon(IconName::FileText)
                    .tooltip(tr!("Журнал: Ctrl+L"))
                    .on_click(cx.listener(|this, _, _, cx| this.open_journal(cx))),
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

    /// Выбор цвета и значка кошелька.
    pub(crate) fn look_editor(&self, look: &Look, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let color: Hsla = rgb(COLORS[look.color]).into();
        let label = |text: &'static str| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        v_flex()
            .flex_shrink_0()
            .mx_2()
            .mb_2()
            .p_2p5()
            .gap_2()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(label(tr!("Цвет")))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(COLORS.iter().enumerate().map(|(i, c)| {
                        let (c, mut next): (Hsla, Look) = (rgb(*c).into(), look.clone());
                        next.color = i;
                        div()
                            .id(("look-color", i))
                            .size(px(22.))
                            .rounded_full()
                            .border_2()
                            .border_color(if i == look.color {
                                theme.foreground
                            } else {
                                theme.background
                            })
                            .bg(c)
                            .cursor_pointer()
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.set_look(next.clone(), cx)),
                            )
                    })),
            )
            .child(label(tr!("Значок")))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(glyphs::WALLET.iter().enumerate().map(|(i, name)| {
                        let on = *name == look.icon;
                        let mut next = look.clone();
                        next.icon = name.to_string();
                        div()
                            .id(("look-icon", i))
                            .size(px(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .border_1()
                            .border_color(if on { color } else { theme.border })
                            .when(on, |d| d.bg(color.opacity(0.14)))
                            .cursor_pointer()
                            .hover(|d| d.bg(theme.secondary))
                            .child(line_icon(
                                name,
                                16.,
                                if on { color } else { theme.muted_foreground },
                            ))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.set_look(next.clone(), cx)),
                            )
                    })),
            )
    }

    /// Строка сети в меню: значок, название, что о ней известно, баланс.
    fn net_row(&self, n: &Network, color: Hsla, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let coin = n.coin;
        let active = self.coin == coin && matches!(self.page, Page::Wallet);
        let (sub, sub_color, amount) = match (&n.account, &n.balance) {
            // кошелёк для наблюдения: об этой сети в записи ничего нет, это не поломка
            (Some(Err(_)), _) if self.watch_wallet() => (
                tr!("нет в записи").to_string(),
                theme.muted_foreground,
                None,
            ),
            (Some(Err(_)), _) | (_, Balance::Failed(_)) => {
                (tr!("не отвечает").to_string(), theme.danger, None)
            }
            (_, Balance::Ready(f)) => (
                match f.addresses.iter().filter(|a| a.used).count() {
                    0 => tr!("пусто").to_string(),
                    used => tr!("адресов: {n}", n = used),
                },
                theme.muted_foreground,
                Some(f.units),
            ),
            (_, Balance::Loading) => (
                match n.progress.load(std::sync::atomic::Ordering::Relaxed) {
                    0 => tr!("спрашиваю сеть").to_string(),
                    done => tr!("проверено адресов: {n}", n = done),
                },
                theme.muted_foreground,
                Some(n.progress.partial().units).filter(|u| *u > 0),
            ),
            (_, Balance::Waiting) => (tr!("ждёт Tor").to_string(), theme.muted_foreground, None),
        };
        h_flex()
            .id(SharedString::from(format!("net-{}", coin.id())))
            .flex_shrink_0()
            .gap_2p5()
            .px_2()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .when(active, |d| d.bg(color.opacity(0.15)))
            .when(!active, |d| d.hover(|d| d.bg(theme.secondary.opacity(0.6))))
            .child(coin_tile(coin, 26., &theme))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .when(active, |d| d.font_weight(FontWeight::MEDIUM))
                            .when(!active, |d| d.text_color(theme.muted_foreground))
                            .child(coin.label()),
                    )
                    .child(div().truncate().text_xs().text_color(sub_color).child(sub)),
            )
            .when_some(amount, |d, units| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(if units > 0 {
                            theme.foreground
                        } else {
                            theme.muted_foreground
                        })
                        .child(self.money(units, coin)),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.open_network(coin, cx)))
    }

    /// Список сетей выбранного кошелька; внизу режим сетей и состояние Tor.
    fn net_list(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let (dot, tor) = self.tor_text(&theme);
        let id = self.selected.clone().unwrap_or_default();
        let look = self.look(&id);
        let color: Hsla = rgb(COLORS[look.color]).into();
        // с монетами впереди; пустые свёрнуты, кроме открытой сейчас и тех, что ещё грузятся
        let empty = |n: &Network| matches!(&n.balance, Balance::Ready(f) if f.units == 0);
        let mut order: Vec<&Network> = self.networks.iter().collect();
        order.sort_by_key(|n| !matches!(&n.balance, Balance::Ready(f) if f.units > 0));
        let hidden = order
            .iter()
            .filter(|n| empty(n) && n.coin != self.coin)
            .count();
        let fold = !(self.show_empty || self.config.show_empty) && hidden > 1;
        let rows: Vec<_> = order
            .into_iter()
            .filter(|n| !fold || !empty(n) || n.coin == self.coin)
            .map(|n| self.net_row(n, color, cx))
            .collect();
        v_flex()
            .w(px(252.))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .when(!self.wallets.is_empty(), |d| {
                d.child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_2p5()
                        .px_3()
                        .pt_3()
                        .pb_2p5()
                        .child(wallet_tile(&look, 34., false))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(self.wallet_title()),
                                )
                                // сколько стоят монеты кошелька по всем сетям
                                .when_some(self.fiat_total(), |d, total| {
                                    d.child(
                                        div()
                                            .text_xs()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_color(theme.muted_foreground)
                                            .child(total),
                                    )
                                }),
                        )
                        .child(
                            Button::new("seed")
                                .ghost()
                                .xsmall()
                                .icon(IconName::KeyRound)
                                .tooltip(tr!("Сид-фраза"))
                                .on_click(cx.listener(|this, _, w, cx| this.open_seed(w, cx))),
                        )
                        .child(
                            Button::new("look")
                                .ghost()
                                .xsmall()
                                .icon(if self.look_edit {
                                    IconName::Check
                                } else {
                                    IconName::Pencil
                                })
                                .tooltip(tr!("Цвет и значок"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.look_edit = !this.look_edit;
                                    cx.notify();
                                })),
                        ),
                )
                .when(self.look_edit, |d| {
                    d.child(self.look_editor(&look, &theme, cx))
                })
            })
            .child(
                v_flex()
                    .id("net-list")
                    .flex_1()
                    .min_h_0()
                    .px_2()
                    .gap_0p5()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(fold, |d| {
                        d.child(
                            div()
                                .id("more-nets")
                                .flex_shrink_0()
                                .px_2()
                                .py_1p5()
                                .rounded_md()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .cursor_pointer()
                                .hover(|d| d.text_color(theme.foreground))
                                .child(tr!("ещё пустых: {n}", n = hidden))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_empty = true;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                v_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .p_3()
                    .border_t_1()
                    .border_color(theme.border)
                    // в каких сетях кошелёк сейчас, видно с любого экрана: в тестовых монеты
                    // не настоящие
                    .child(
                        h_flex()
                            .w_full()
                            .p(px(3.))
                            .gap_1()
                            .rounded_lg()
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.background)
                            .children([(false, "Mainnet"), (true, "Testnet")].map(
                                |(test, label)| {
                                    let on = self.config.testnet == test;
                                    // выбранный тестовый режим жёлтый, как полоса по верху окна
                                    let tint = if test {
                                        theme.warning
                                    } else {
                                        theme.foreground
                                    };
                                    div()
                                        .id(if test { "mode-test" } else { "mode-main" })
                                        .flex_1()
                                        .py_1()
                                        .rounded_md()
                                        .text_center()
                                        .text_sm()
                                        .cursor_pointer()
                                        .when(on, |d| {
                                            d.bg(if test {
                                                theme.warning.opacity(0.16)
                                            } else {
                                                theme.secondary
                                            })
                                            .text_color(tint)
                                            .font_weight(FontWeight::MEDIUM)
                                        })
                                        .when(!on, |d| {
                                            d.text_color(theme.muted_foreground)
                                                .hover(|d| d.text_color(theme.foreground))
                                        })
                                        .child(label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_testnet(test, cx)
                                        }))
                                },
                            )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .pl_2p5()
                            .pr_1()
                            .py_1()
                            .rounded_lg()
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.background)
                            .text_xs()
                            .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(dot))
                            .child(div().flex_1().min_w_0().truncate().child(tor))
                            .child(
                                Button::new("eye")
                                    .ghost()
                                    .small()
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
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.toggle_balances(cx)),
                                    ),
                            )
                            .child(
                                Button::new("refresh")
                                    .ghost()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .tooltip(tr!("Обновить"))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.fetch_all(true, cx)),
                                    ),
                            ),
                    ),
            )
    }

    /// Всё меню: рейка и список сетей. В тестовых сетях по верху идёт жёлтая полоса.
    pub(crate) fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        h_flex()
            .h_full()
            .flex_shrink_0()
            .child(self.rail(cx))
            .child(self.net_list(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{COLORS, look_from};

    #[test]
    fn look_falls_back_when_the_entry_says_nothing_or_nonsense() {
        let l = look_from(Some("3"), Some("safe"), 0);
        assert_eq!((l.color, l.icon.as_str()), (3, "safe"));
        // каждому новому кошельку свой цвет по порядку
        assert_eq!(look_from(None, None, COLORS.len() + 2).color, 2);
        let bad = look_from(Some("99"), Some("../etc"), 1);
        assert_eq!((bad.color, bad.icon.as_str()), (1, "wallet"));
    }
}
