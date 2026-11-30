//! Вкладки «История» и «Связи» у Bitcoin: операции кошелька и то, что о нём видно со стороны.

use crate::chains;
use crate::history::{self, Entry, Place};
use crate::shell::short;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;

fn place(p: &Place) -> String {
    format!("{}/{}", p.0, p.1)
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
        self.load_elsewhere(cx);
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

    /// Адреса других своих кошельков в этой сети: по ним граф узнаёт перевод самому себе.
    /// Берутся первые адреса счёта каждого кошелька, без запросов в сеть.
    fn load_elsewhere(&mut self, cx: &mut Context<Self>) {
        let (coin, test, epoch) = (self.coin, self.config.testnet, self.epoch);
        if self.elsewhere_for == Some((coin, test, epoch)) {
            return;
        }
        self.elsewhere_for = Some((coin, test, epoch));
        self.elsewhere.clear();
        let others: Vec<String> = self
            .wallets
            .iter()
            .map(|w| w.id.clone())
            .filter(|id| Some(id.as_str()) != self.selected.as_deref())
            .collect();
        for id in others {
            let prefs = self.config.coin(&id, coin.id());
            let kind = chains::script(coin, &prefs.script);
            let req = keywarden_core::ipc::Request::WalletAccount {
                id: id.clone(),
                coin: coin.id().into(),
                network: if test { "testnet" } else { "bitcoin" }.into(),
                script: chains::script_id(kind).into(),
                account: prefs.account,
            };
            self.tasks.push(keywarden_kit::client::call(
                cx,
                req,
                move |this, res, cx| {
                    let Ok(keywarden_core::ipc::Response::WalletAccount {
                        xpub: Some(xpub), ..
                    }) = res
                    else {
                        return;
                    };
                    let id = id.clone();
                    this.tasks.push(cx.spawn(async move |this, cx| {
                        // ponytail: первые 40 адресов приёма и 20 сдачи; перевод на более дальний
                        // адрес своего кошелька граф покажет как чужой. Если станет мешать: брать
                        // адреса из обхода сети того кошелька.
                        let list = cx
                            .background_spawn(async move {
                                let Ok(key) = keywarden_core::wallet_derive::parse_xpub(&xpub)
                                else {
                                    return vec![];
                                };
                                [(0u32, 40u32), (1, 20)]
                                    .into_iter()
                                    .flat_map(|(chain, count)| (0..count).map(move |i| (chain, i)))
                                    .filter_map(|(chain, i)| {
                                        key.address_on(coin, kind, chain, i, test).ok()
                                    })
                                    .collect::<Vec<String>>()
                            })
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            if this.elsewhere_for == Some((coin, test, epoch)) {
                                this.elsewhere
                                    .extend(list.into_iter().map(|a| (a, id.clone())));
                                cx.notify();
                            }
                        });
                    }));
                },
            ));
        }
    }

    /// Кому ушли монеты, человеческими словами: свой кошелёк, адресат или сокращённый адрес.
    /// Второе значение: цвет своего кошелька, если это он.
    fn recipient_name(&self, coin: Coin, script: &[u8]) -> (String, Option<Hsla>) {
        let test = self.config.testnet;
        let Some(address) = keywarden_core::wallet_derive::script_address(coin, test, script)
        else {
            return (tr!("нестандартный выход").to_string(), None);
        };
        if let Some(id) = self.elsewhere.get(&address) {
            let title = self
                .wallets
                .iter()
                .find(|w| &w.id == id)
                .map(|w| w.title.clone())
                .unwrap_or_default();
            let color: Hsla = rgb(crate::sidebar::COLORS[self.look(id).color]).into();
            return (tr!("кошелёк «{title}»", title = title), Some(color));
        }
        let net = format!("{}{}", if test { "t" } else { "" }, coin.id());
        match self
            .contacts
            .iter()
            .find(|c| c.net == net && c.address == address)
        {
            Some(c) => (c.name.clone(), None),
            None => (short(&address), None),
        }
    }

    /// Цепочка трат: каждая трата кошелька карточкой «с каких адресов → куда». По ней видно,
    /// какая трата связала адреса, куда ушли монеты и где цепочка продолжается сдачей.
    pub(crate) fn graph_panel(&self, n: &Network, cx: &mut Context<Self>) -> Option<Div> {
        const SHOWN: usize = 30;
        let theme = cx.theme().clone();
        let Some(Ok(history)) = &n.history else {
            return None;
        };
        let links = history::links(history);
        let palette = [
            theme.chart_1,
            theme.chart_2,
            theme.chart_3,
            theme.chart_4,
            theme.chart_5,
        ];
        let color = |p: &Place| {
            links
                .groups
                .iter()
                .position(|g| g.contains(p))
                .map_or(theme.muted_foreground, |i| palette[i % palette.len()])
        };
        // у адреса с меткой на плашке метка, иначе его место в счёте (0 приём, 1 сдача / номер)
        let name = |p: &Place| {
            let address = match &n.balance {
                Balance::Ready(f) => f
                    .addresses
                    .iter()
                    .find(|a| (a.chain, a.index) == *p)
                    .map(|a| a.address.as_str()),
                _ => None,
            };
            address
                .and_then(|a| self.label(n.coin, a))
                .map(String::from)
                .unwrap_or_else(|| place(p))
        };
        let chip = |text: String, color: Hsla, tinted: bool| {
            h_flex()
                .flex_shrink_0()
                .gap_1p5()
                .h(px(24.))
                .px_2()
                .rounded_md()
                .border_1()
                .border_color(color.opacity(0.5))
                .when(tinted, |d| d.bg(color.opacity(0.12)))
                .text_xs()
                .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(color))
                .child(div().max_w(px(170.)).truncate().child(text))
        };
        let side = |title: &'static str| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(title)
        };
        // траты от старых к новым: цепочка читается сверху вниз
        let mut spends: Vec<&Entry> = history.iter().filter(|e| !e.spent.is_empty()).collect();
        spends.sort_by_key(|e| if e.height <= 0 { i32::MAX } else { e.height });
        let hidden = spends.len().saturating_sub(SHOWN);
        let panel = ui::panel(&theme).child(ui::section(
            tr!("Цепочка трат"),
            tr!("Каждая трата: с каких ваших адресов ушли монеты и куда. Адреса одного цвета наблюдатель считает одним владельцем"),
            &theme,
        ));
        if spends.is_empty() {
            return Some(
                panel.child(
                    div()
                        .px_4()
                        .py_3()
                        .border_t_1()
                        .border_color(theme.table_row_border)
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(tr!("Трат ещё не было: адреса кошелька ни с чем не связаны")),
                ),
            );
        }
        let cards = spends.into_iter().skip(hidden).map(|e| {
            let change: Vec<&Place> = e.received.iter().filter(|p| p.0 == 1).collect();
            let to_self: Vec<&Place> = e.received.iter().filter(|p| p.0 == 0).collect();
            let joined = e.spent.len() > 1;
            // что эта трата значит для наблюдателя, одной строкой
            let verdict = if joined {
                tr!(
                    "Связала адреса: {n}. С этой траты наблюдатель считает их одним владельцем",
                    n = e.spent.len()
                )
            } else if !change.is_empty() || !to_self.is_empty() {
                tr!("Новых связей нет. Остаток вернулся на ваш адрес: цепочка продолжается")
                    .to_string()
            } else {
                tr!("Новых связей нет. Сдачи нет: на этом адресе цепочка обрывается").to_string()
            };
            let outs = e.outs.iter().map(|(script, units)| {
                let (who, wallet) = self.recipient_name(n.coin, script);
                h_flex()
                    .gap_2()
                    .child(chip(
                        who,
                        wallet.unwrap_or(theme.muted_foreground),
                        wallet.is_some(),
                    ))
                    .child(
                        div()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(self.money(u128::from(*units), n.coin)),
                    )
            });
            v_flex()
                .gap_2p5()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(theme.table_row_border)
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("{} · {}", when(e.height), short(&e.txid))),
                        )
                        .when(joined, |d| {
                            d.child(ui::badge(
                                tr!("связала адреса: {n}", n = e.spent.len()),
                                theme.warning,
                            ))
                        }),
                )
                .child(
                    h_flex()
                        .items_start()
                        .gap_3()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1p5()
                                .child(side(tr!("С ваших адресов")))
                                .child(h_flex().flex_wrap().gap_1p5().children(
                                    e.spent.iter().map(|p| chip(name(p), color(p), true)),
                                )),
                        )
                        .child(
                            div().pt(px(24.)).child(
                                gpui_kit::component::Icon::new(IconName::ArrowRight)
                                    .small()
                                    .text_color(if joined {
                                        theme.warning
                                    } else {
                                        theme.muted_foreground
                                    }),
                            ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1p5()
                                .child(side(tr!("Куда")))
                                .children(outs)
                                .children(to_self.iter().map(|p| {
                                    h_flex().gap_2().child(chip(name(p), color(p), true)).child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(tr!("вернулось на свой адрес")),
                                    )
                                }))
                                .children(change.iter().map(|p| {
                                    h_flex().gap_2().child(chip(name(p), color(p), true)).child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(tr!("сдача: цепочка продолжается")),
                                    )
                                })),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if joined {
                            theme.warning
                        } else {
                            theme.muted_foreground
                        })
                        .child(verdict),
                )
        });
        // адреса, с которых ещё не тратили: пока молчат, связать их не с чем
        let quiet: Vec<&Place> = links.alone.iter().collect();
        let rule = |title: &'static str, text: &'static str| {
            ui::row(
                title,
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(text),
                &theme,
            )
        };
        let guide = ui::panel(&theme)
            .child(ui::section(
                tr!("Как это читать"),
                tr!("Так кошелёк видит посторонний, у которого есть только блокчейн"),
                &theme,
            ))
            .child(rule(
                tr!("Связь появляется"),
                tr!("когда одна трата берёт монеты сразу с нескольких адресов: подписать её мог только их общий владелец"),
            ))
            .child(rule(
                tr!("Связь продолжается"),
                tr!("через сдачу: остаток возвращается на ваш новый адрес, и он наследует всё, что известно о прежних"),
            ))
            .child(rule(
                tr!("Связь обрывается"),
                tr!("когда монеты ушли получателю целиком, без сдачи: дальше это уже его история, не ваша"),
            ))
            .child(rule(
                tr!("Свой кошелёк"),
                tr!("перевод в другой свой кошелёк для наблюдателя обычный платёж: он связывает оба кошелька одной транзакцией"),
            ))
            .child(rule(
                tr!("Как не связывать"),
                tr!("тратить с одного адреса за раз и не принимать на один адрес дважды"),
            ));
        Some(v_flex().gap_5().child(
            panel
                .when(hidden > 0, |p| {
                    p.child(
                        div()
                            .px_4()
                            .py_2()
                            .border_t_1()
                            .border_color(theme.table_row_border)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr!("Более ранних трат: {n}. Показаны последние", n = hidden)),
                    )
                })
                .children(cards)
                .when(!quiet.is_empty(), |p| {
                    p.child(
                        v_flex()
                            .gap_2()
                            .px_4()
                            .py_3()
                            .border_t_1()
                            .border_color(theme.table_row_border)
                            .child(side(tr!("Ни с чем не связаны")))
                            .child(
                                h_flex().flex_wrap().gap_1p5().children(
                                    quiet
                                        .iter()
                                        .take(40)
                                        .map(|p| chip(name(p), theme.muted_foreground, false)),
                                ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr!("Поступления на эти адреса ещё не тратились вместе с другими. Связь появится, если потратить их одной тратой с другими адресами")),
                            ),
                    )
                }),
        ).child(guide))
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
