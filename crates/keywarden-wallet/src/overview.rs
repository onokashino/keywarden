//! Сводка «Все кошельки» и поиск по всему кошельку (Ctrl+K).
//!
//! Сводка показывает то, что кошелёк уже узнал, пока его открывали: сам она сети не
//! опрашивает, иначе каждый взгляд на неё стоил бы десятков запросов через Tor. Балансы
//! живут только в памяти и на диск не пишутся.

use crate::chains;
use crate::shell::{coin_tile, short};
use crate::sidebar::wallet_tile;
use crate::window::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;

/// Что нашёл поиск и куда оно ведёт.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Hit {
    Wallet {
        id: String,
        title: String,
    },
    Network(Coin),
    Address {
        coin: Coin,
        address: String,
        label: String,
    },
    Contact {
        name: String,
        address: String,
    },
}

/// Подходит ли строка запросу: без учёта регистра, все слова запроса должны встретиться.
pub(crate) fn matches(query: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

/// Самое большее столько строк в ответе поиска.
const HITS: usize = 12;

impl WalletWindow {
    /// Запомнить баланс сети открытого кошелька для сводки.
    pub(crate) fn note_balance(&mut self, coin: Coin, units: u128) {
        if let Some(id) = self.selected.clone() {
            self.seen
                .entry((id, self.config.testnet))
                .or_default()
                .insert(coin, units);
        }
    }

    pub(crate) fn open_overview(&mut self, cx: &mut Context<Self>) {
        self.page = Page::Overview;
        cx.notify();
    }

    pub(crate) fn overview_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let test = self.config.testnet;
        let coins: Vec<Coin> = Coin::ALL.into_iter().filter(|c| self.visible(*c)).collect();
        let rates = self
            .rates
            .as_ref()
            .filter(|(f, ..)| *f == self.config.fiat && !test && !self.config.hide_balances);
        let cell = |d: Div| d.w(px(104.)).flex_shrink_0().text_right();
        let head = h_flex()
            .px_4()
            .py_2()
            .gap_3()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(div().flex_1().min_w(px(130.)).child(tr!("Кошелёк")))
            .children(coins.iter().map(|c| cell(div()).child(chains::symbol(*c))))
            .when(rates.is_some(), |d| {
                d.child(cell(div()).child(self.config.fiat.to_uppercase()))
            });
        let mut grand = 0.0;
        let rows: Vec<_> = self
            .wallets
            .iter()
            .enumerate()
            .map(|(ix, w)| {
                let known = self.seen.get(&(w.id.clone(), test));
                let mut total = 0.0;
                let cells: Vec<Div> = coins
                    .iter()
                    .map(|c| {
                        let units = known.and_then(|k| k.get(c)).copied();
                        if let (Some(u), Some((_, r, _))) = (units, rates)
                            && let Some(price) = r.get(c)
                        {
                            total += u as f64 / 10f64.powi(chains::decimals(*c) as i32) * price;
                        }
                        let text = match units {
                            // без названия монеты: оно в шапке столбца
                            Some(u) if self.config.hide_balances && u > 0 => "••••".to_string(),
                            Some(0) => "0".to_string(),
                            Some(u) => chains::amount(u, *c, false)
                                .split(' ')
                                .next()
                                .unwrap_or_default()
                                .to_string(),
                            None => "·".to_string(),
                        };
                        cell(div())
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(match units {
                                Some(u) if u > 0 => theme.foreground,
                                _ => theme.muted_foreground,
                            })
                            .child(text)
                    })
                    .collect();
                grand += total;
                let id = w.id.clone();
                let active = self.selected.as_deref() == Some(w.id.as_str());
                h_flex()
                    .id(("overview", ix))
                    .px_4()
                    .h(px(52.))
                    .gap_3()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.secondary.opacity(0.4)))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(130.))
                            .gap_2p5()
                            .child(wallet_tile(&self.look(&w.id), 28., active))
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(w.title.clone()),
                            ),
                    )
                    .children(cells)
                    .when(rates.is_some(), |d| {
                        d.child(
                            cell(div())
                                .text_sm()
                                .font_family(theme.mono_font_family.clone())
                                .child(if known.is_some() {
                                    crate::rates::text(
                                        (total * 100.0).round() as u128,
                                        2,
                                        1.0,
                                        &self.config.fiat,
                                    )
                                } else {
                                    "·".to_string()
                                }),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.select(id.clone(), cx)))
            })
            .collect();
        let panel = ui::panel(&theme)
            .child(ui::section(
                tr!("Все кошельки"),
                tr!("Что кошелёк узнал, пока вы их открывали. Точка: сеть ещё не спрашивалась. Нажатие открывает кошелёк"),
                &theme,
            ))
            .child(
                div()
                    .id("overview-scroll")
                    .overflow_x_scroll()
                    .child(v_flex().min_w(px(840.)).child(head).children(rows)),
            )
            .when(rates.is_some() && grand > 0.0, |p| {
                p.child(
                    ui::footer(&theme).child(
                        div()
                            .flex_1()
                            .text_right()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(tr!(
                                "всего {total}",
                                total = crate::rates::text(
                                    (grand * 100.0).round() as u128,
                                    2,
                                    1.0,
                                    &self.config.fiat
                                )
                            )),
                    ),
                )
            });
        v_flex()
            .size_full()
            .child(Self::page_head(
                IconName::List,
                tr!("Все кошельки").into(),
                if test {
                    tr!("Балансы в Testnet").into()
                } else {
                    tr!("Балансы по сетям, без токенов").into()
                },
                div(),
                &theme,
            ))
            .child(
                div()
                    .id("overview-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(v_flex().p_6().child(panel)),
            )
            .into_any_element()
    }

    /// Открыть или закрыть поиск.
    pub(crate) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            return cx.notify();
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("Кошелёк, сеть, адрес, метка или адресат"))
        });
        cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, w, cx| match ev {
            InputEvent::PressEnter { .. } => this.search_go(this.search_at, w, cx),
            InputEvent::Change => {
                this.search_at = 0;
                cx.notify();
            }
            _ => {}
        })
        .detach();
        input.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.search_at = 0;
        self.search = Some(input);
        cx.notify();
    }

    /// Стрелки в открытом поиске двигают выбор. Ответ: поиск открыт и нажатие ушло ему.
    pub(crate) fn search_step(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        if self.search.is_none() {
            return false;
        }
        let n = self.search_hits(cx).len() as isize;
        if n > 0 {
            self.search_at = (self.search_at as isize + by).rem_euclid(n) as usize;
        }
        cx.notify();
        true
    }

    pub(crate) fn search_hits(&self, cx: &App) -> Vec<Hit> {
        let Some(input) = &self.search else {
            return vec![];
        };
        let query = input.read(cx).value().trim().to_string();
        let mut hits = vec![];
        for w in &self.wallets {
            if matches(&query, &w.title) {
                hits.push(Hit::Wallet {
                    id: w.id.clone(),
                    title: w.title.clone(),
                });
            }
        }
        for n in &self.networks {
            if matches(
                &query,
                &format!("{} {}", n.coin.label(), chains::symbol(n.coin)),
            ) {
                hits.push(Hit::Network(n.coin));
            }
        }
        // адреса и адресаты ищутся только по непустому запросу: иначе их слишком много
        if !query.is_empty() {
            for n in &self.networks {
                let Balance::Ready(f) = &n.balance else {
                    continue;
                };
                for a in &f.addresses {
                    let label = self.label(n.coin, &a.address).unwrap_or_default();
                    if matches(&query, &format!("{} {label}", a.address)) {
                        hits.push(Hit::Address {
                            coin: n.coin,
                            address: a.address.clone(),
                            label: label.to_string(),
                        });
                    }
                }
            }
            for c in &self.contacts {
                if matches(&query, &format!("{} {}", c.name, c.address)) {
                    hits.push(Hit::Contact {
                        name: c.name.clone(),
                        address: c.address.clone(),
                    });
                }
            }
        }
        hits.truncate(HITS);
        hits
    }

    pub(crate) fn search_go(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.search_hits(cx).into_iter().nth(at) else {
            return;
        };
        self.search = None;
        match hit {
            Hit::Wallet { id, .. } => self.select(id, cx),
            Hit::Network(coin) => self.open_network(coin, cx),
            Hit::Address { coin, address, .. } => {
                self.open_network(coin, cx);
                self.set_section(1, window, cx);
                // таблица адресов сразу отфильтрована до найденного
                if let Some(q) = &self.addr_query {
                    q.update(cx, |i, cx| i.set_value(address.clone(), window, cx));
                }
            }
            Hit::Contact { address, .. } => {
                cx.write_to_clipboard(ClipboardItem::new_string(address));
                self.flash(tr!("Адрес скопирован"), cx);
            }
        }
        cx.notify();
    }

    /// Окно поиска поверх страницы.
    pub(crate) fn search_overlay(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let input = self.search.as_ref()?;
        let theme = cx.theme().clone();
        let hits = self.search_hits(cx);
        let at = self.search_at.min(hits.len().saturating_sub(1));
        // строки идут группами: заголовок группы ставится там, где меняется вид находки
        let mut list: Vec<AnyElement> = vec![];
        let mut group = "";
        for (ix, hit) in hits.into_iter().enumerate() {
            let (kind, tile, title, sub) = match hit {
                Hit::Wallet { id, title } => (
                    tr!("Кошельки"),
                    wallet_tile(&self.look(&id), 24., false),
                    title,
                    String::new(),
                ),
                Hit::Network(coin) => (
                    tr!("Сети"),
                    coin_tile(coin, 24., &theme),
                    coin.label().to_string(),
                    chains::symbol(coin).to_string(),
                ),
                Hit::Address {
                    coin,
                    address,
                    label,
                } => (
                    tr!("Адреса"),
                    coin_tile(coin, 24., &theme),
                    if label.is_empty() {
                        short(&address)
                    } else {
                        label
                    },
                    coin.label().to_string(),
                ),
                Hit::Contact { name, address } => (
                    tr!("Адресаты"),
                    ui::icon_tile(IconName::ExternalLink, 24., &theme),
                    name,
                    short(&address),
                ),
            };
            if kind != group {
                group = kind;
                list.push(
                    div()
                        .px_2()
                        .pt_3()
                        .pb_1p5()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(kind)
                        .into_any_element(),
                );
            }
            list.push(
                h_flex()
                    .id(("hit", ix))
                    .h(px(40.))
                    .flex_shrink_0()
                    .px_2()
                    .gap_3()
                    .rounded_md()
                    .cursor_pointer()
                    .when(ix == at, |d| d.bg(theme.primary.opacity(0.16)))
                    .when(ix != at, |d| d.hover(|d| d.bg(theme.secondary)))
                    .child(tile)
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(title))
                    .child(
                        div()
                            .flex_shrink_0()
                            .pr_1()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(sub),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| this.search_go(ix, w, cx)))
                    .into_any_element(),
            );
        }
        let empty = list.is_empty();
        Some(
            div()
                .id("search-shade")
                .absolute()
                .inset_0()
                .flex()
                .items_start()
                .justify_center()
                .bg(theme.background.opacity(0.6))
                // нажатие мимо окна закрывает поиск
                .on_click(cx.listener(|this, _, _, cx| {
                    this.search = None;
                    cx.notify();
                }))
                .child(
                    v_flex()
                        .id("search-box")
                        .mt(px(96.))
                        .w(px(600.))
                        .max_h(px(520.))
                        .overflow_hidden()
                        .rounded_xl()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        // строка запроса: без своей рамки, отделена линией
                        .child(
                            h_flex()
                                .h(px(52.))
                                .flex_shrink_0()
                                .px_4()
                                .gap_2()
                                .border_b_1()
                                .border_color(theme.border)
                                .child(
                                    Icon::new(IconName::Search)
                                        .size_4()
                                        .text_color(theme.muted_foreground),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(input).appearance(false)),
                                ),
                        )
                        .child(
                            v_flex()
                                .id("search-list")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .px_2()
                                .pb_2()
                                .children(list)
                                .when(empty, |d| {
                                    d.child(
                                        div()
                                            .px_2()
                                            .py_6()
                                            .text_sm()
                                            .text_color(theme.muted_foreground)
                                            .child(tr!("Ничего не нашлось")),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .px_4()
                                .py_2p5()
                                .gap_4()
                                .border_t_1()
                                .border_color(theme.border)
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(ui::kbd_hint("up", tr!("выше")))
                                .child(ui::kbd_hint("down", tr!("ниже")))
                                .child(ui::kbd_hint("enter", tr!("открыть")))
                                .child(ui::kbd_hint("escape", tr!("закрыть"))),
                        )
                        .with_animation(
                            "search-in",
                            Animation::new(std::time::Duration::from_millis(160))
                                .with_easing(ease_out_quint()),
                            |el, t| el.opacity(t).mt(px(96. - 10. * (1. - t))),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    // не `use super::*`: вместе с ним приходит #[test] из gpui и подменяет обычный
    use super::matches;

    #[test]
    fn every_word_of_the_query_must_be_found() {
        assert!(matches("", "anything"));
        assert!(matches("bit", "Bitcoin BTC"));
        assert!(matches("btc BIT", "Bitcoin BTC"));
        assert!(!matches("bit eth", "Bitcoin BTC"));
        assert!(matches("осн", "Основной"));
    }
}
