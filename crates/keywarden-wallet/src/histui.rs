//! Вкладки «История» и «Связи» у Bitcoin: операции кошелька и то, что о нём видно со стороны.

use crate::chains;
use crate::history::{self, Entry, Place};
use crate::shell::short;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;

fn place(p: &Place) -> String {
    format!("{}/{}", p.0, p.1)
}

fn places(list: &[Place]) -> String {
    list.iter().map(place).collect::<Vec<_>>().join(", ")
}

fn when(height: i32) -> String {
    if height > 0 {
        tr!("блок {n}", n = height)
    } else {
        tr!("ждёт подтверждения").into()
    }
}

impl WalletWindow {
    /// Загрузить историю сети, если её ещё нет (вкладки «История» и «Связи»).
    pub(crate) fn open_history(&mut self, cx: &mut Context<Self>) {
        let coin = self.coin;
        let Some(id) = self.selected.clone() else {
            return;
        };
        let Some(n) = self.network(coin) else { return };
        if n.history.is_some() {
            return;
        }
        let (Balance::Ready(found), Some(Ok(account))) = (&n.balance, &n.account) else {
            return;
        };
        let (found, xpub, generation) = (found.clone(), account.xpub.clone(), n.generation);
        let test = self.config.testnet;
        let kind = chains::script(coin, &self.config.coin(&id, coin.id()).script);
        let server = self
            .config
            .servers
            .get(&chains::server_key(coin, test))
            .cloned()
            .unwrap_or_else(|| chains::default_server(coin, test).into());
        let (tor, epoch) = (self.tor.clone(), self.epoch);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move {
                    history::load(
                        &*tor,
                        &chains::Query {
                            server: &server,
                            coin,
                            kind,
                            test,
                            xpub: xpub.as_deref(),
                            addresses: &[],
                        },
                        &found,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                if let Some(n) = this
                    .networks
                    .iter_mut()
                    .find(|n| n.coin == coin && n.generation == generation)
                {
                    n.history = Some(loaded);
                }
                cx.notify();
            });
        }));
    }

    // карточка с пояснением вместо данных: большая, но живёт один кадр
    #[allow(clippy::result_large_err)]
    fn history_wait(
        &self,
        n: &Network,
        title: &'static str,
        hint: &'static str,
        cx: &mut Context<Self>,
    ) -> Result<Vec<Entry>, Div> {
        let theme = cx.theme().clone();
        let panel = ui::panel(&theme).child(ui::section(title, hint, &theme));
        let note = |text: String, color: Hsla| {
            div()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(theme.table_row_border)
                .text_sm()
                .text_color(color)
                .child(text)
        };
        match &n.history {
            Some(Ok(h)) => Ok(h.clone()),
            Some(Err(e)) => Err(panel.child(note(e.clone(), theme.danger))),
            None if !matches!(n.balance, Balance::Ready(_)) => Err(panel.child(note(
                tr!("Сначала дождитесь баланса: по нему видно, что можно потратить").into(),
                theme.muted_foreground,
            ))),
            None => Err(panel.child(note(
                tr!("Спрашиваю сеть о транзакциях").into(),
                theme.muted_foreground,
            ))),
        }
    }

    pub(crate) fn history_panel(&self, n: &Network, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let (title, hint) = (
            tr!("История"),
            tr!(
                "Что приходило на адреса кошелька и что с них уходило. Нажатие копирует номер транзакции"
            ),
        );
        let history = match self.history_wait(n, title, hint, cx) {
            Ok(h) => h,
            Err(panel) => return panel,
        };
        let panel = ui::panel(&theme).child(ui::section(title, hint, &theme));
        if history.is_empty() {
            return panel.child(
                div()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!("Операций пока не было")),
            );
        }
        let (coin, test) = (n.coin, self.config.testnet);
        panel.children(history.into_iter().enumerate().map(|(ix, e)| {
            let copy = e.txid.clone();
            let came = e.delta >= 0;
            let amount = chains::amount(e.delta.unsigned_abs().into(), coin, test);
            h_flex()
                .id(("tx", ix))
                .h(px(44.))
                .flex_shrink_0()
                .gap_3()
                .px_4()
                .border_t_1()
                .border_color(theme.table_row_border)
                .cursor_pointer()
                .hover(|d| d.bg(theme.secondary.opacity(0.4)))
                .child(
                    div()
                        .w(px(150.))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(when(e.height)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(short(&e.txid)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_sm()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(if came {
                            theme.success
                        } else {
                            theme.foreground
                        })
                        .child(format!("{}{amount}", if came { "+" } else { "−" })),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    this.flash(tr!("Номер перевода скопирован"), cx);
                }))
        }))
    }

    fn fact(label: &'static str, value: String, hint: String, theme: &Theme) -> Div {
        ui::row(
            label,
            v_flex()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(value))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(hint),
                ),
            theme,
        )
    }

    pub(crate) fn links_panel(&self, n: &Network, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let (title, hint) = (
            tr!("Что видно со стороны"),
            tr!(
                "Блокчейн открыт: по нему видно, какие адреса тратились вместе, а значит, принадлежат одному человеку"
            ),
        );
        let history = match self.history_wait(n, title, hint, cx) {
            Ok(h) => h,
            Err(panel) => return panel,
        };
        let links = history::links(&history);
        let largest = links.groups.first().map_or(0, Vec::len);
        let panel = ui::panel(&theme)
            .child(ui::section(title, hint, &theme))
            .child(Self::fact(
                tr!("Сами по себе"),
                tr!("адресов: {n}", n = links.alone.len()),
                tr!("Поступления, которые ещё не тратились вместе с другими: связать их с остальными нельзя").into(),
                &theme,
            ))
            .child(Self::fact(
                tr!("Связаны"),
                if links.groups.is_empty() {
                    tr!("групп нет").to_string()
                } else {
                    tr!(
                        "групп: {groups}, в самой большой адресов: {n}",
                        groups = links.groups.len(),
                        n = largest
                    )
                },
                tr!("Внутри группы наблюдатель считает все адреса вашими").into(),
                &theme,
            ));
        let panel = links.joins.iter().rev().fold(panel, |p, j| {
            p.child(
                h_flex()
                    .gap_3()
                    .px_4()
                    .py_2p5()
                    .items_start()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .child(
                        div()
                            .w(px(150.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(when(j.height)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child(tr!(
                                "Транзакция {txid} связала адреса: {n}",
                                txid = short(&j.txid),
                                n = j.places.len()
                            )))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .font_family(theme.mono_font_family.clone())
                                    .child(places(&j.places)),
                            ),
                    ),
            )
        });
        let panel = links.reused.iter().fold(panel, |p, (at, times)| {
            p.child(
                h_flex()
                    .gap_3()
                    .px_4()
                    .py_2p5()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .child(ui::badge(tr!("повтор"), theme.warning))
                    .child(div().flex_1().text_sm().child(tr!(
                        "Адрес {place} принимал раз: {n}. Все эти поступления связаны между собой",
                        place = place(at),
                        n = times
                    ))),
            )
        });
        panel.child(
            ui::footer(&theme)
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr!("Связь появляется, когда монеты с разных адресов уходят одной транзакцией, и больше не исчезает")),
                )
                .child(
                    Button::new("links-guide")
                        .ghost()
                        .small()
                        .icon(IconName::Info)
                        .label(tr!("Справка"))
                        .on_click(cx.listener(|this, _, _, cx| this.open_guide(cx))),
                ),
        )
    }

    /// У каких сетей есть история: её отдаёт сервер Electrum, а он по умолчанию у Bitcoin.
    pub(crate) fn has_history(&self, coin: Coin) -> bool {
        // у Dogecoin сервер с жёстким лимитом запросов: история потребовала бы их десятки
        matches!(coin, Coin::Btc | Coin::Ltc)
    }
}
