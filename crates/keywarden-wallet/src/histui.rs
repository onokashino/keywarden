//! Вкладки «История» и «Связи» у Bitcoin: операции кошелька и то, что о нём видно со стороны.

use crate::chains;
use crate::history::{self, Entry, NodeKind, Place};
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
        // ошибка не окончательна: при следующем открытии вкладки спрашиваем заново
        if matches!(n.history, Some(Ok(_))) {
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
                    n.links = loaded.as_deref().map(history::links).unwrap_or_default();
                    n.history = Some(loaded);
                }
                cx.notify();
            });
        }));
    }

    // карточка с пояснением вместо данных: большая, но живёт один кадр
    #[allow(clippy::result_large_err)]
    fn history_wait<'a>(
        &self,
        n: &'a Network,
        title: &'static str,
        hint: &'static str,
        cx: &mut Context<Self>,
    ) -> Result<&'a [Entry], Div> {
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
            Some(Ok(h)) => Ok(h),
            Some(Err(e)) => Err(panel.child(note(e.clone(), theme.danger))),
            None if !matches!(n.balance, Balance::Ready(_)) => Err(panel.child(note(
                tr!("Сначала дождитесь баланса: по нему видно, что можно потратить").into(),
                theme.muted_foreground,
            ))),
            None => Err(panel.child(ui::loading(tr!("Спрашиваю сеть о транзакциях"), 4, &theme))),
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
        panel
            .children(
                history
                    .iter()
                    .take(self.rows_shown)
                    .enumerate()
                    .map(|(ix, e)| {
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
                            // свой перевод, который ещё не в блоке, можно заменить: поднять комиссию или
                            // вернуть монеты себе. У Dogecoin узлы замену не передают
                            .when(
                                e.height <= 0
                                    && !e.spent.is_empty()
                                    && matches!(coin, Coin::Btc | Coin::Ltc),
                                |d| {
                                    let (fast, back) = (e.txid.clone(), e.txid.clone());
                                    d.child(
                                        Button::new(("tx-fast", ix))
                                            .outline()
                                            .label(tr!("Ускорить"))
                                            .on_click(cx.listener(move |this, _, w, cx| {
                                                cx.stop_propagation();
                                                this.send_replace(fast.clone(), false, w, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new(("tx-back", ix))
                                            .ghost()
                                            .small()
                                            .label(tr!("Отменить перевод"))
                                            .on_click(cx.listener(move |this, _, w, cx| {
                                                cx.stop_propagation();
                                                this.send_replace(back.clone(), true, w, cx)
                                            })),
                                    )
                                },
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                this.flash(tr!("Номер перевода скопирован"), cx);
                            }))
                    }),
            )
            .when(history.len() > self.rows_shown, |d| {
                d.child(self.more_row(cx))
            })
            .child(self.export_row(n.coin, cx))
    }

    /// Строка «показать ещё» под длинной историей.
    fn more_row(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        h_flex()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(theme.table_row_border)
            .child(
                Button::new("rows-more")
                    .ghost()
                    .small()
                    .label(tr!("Показать ещё"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.rows_shown += ROWS_STEP;
                        cx.notify();
                    })),
            )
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

    /// Граф потока монет узлами и связями: адрес -> трата -> получатель или остаток -> дальше.
    /// Холст двигается перетаскиванием. Жёлтая трата взяла монеты с нескольких адресов и тем
    /// связала их для наблюдателя.
    pub(crate) fn graph_panel(&self, n: &Network, cx: &mut Context<Self>) -> Option<Div> {
        const COL: f32 = 268.;
        const ROW: f32 = 52.;
        const W: f32 = 212.;
        const H: f32 = 36.;
        const PAD: f32 = 20.;
        const VIEW: f32 = 520.;
        let theme = cx.theme().clone();
        let Some(Ok(history)) = &n.history else {
            return None;
        };
        let links = &n.links;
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
        let panel = ui::panel(&theme).child(ui::section(
            tr!("Граф связей"),
            tr!("Деньги текут слева направо: адрес, трата, получатель или остаток. Холст двигается перетаскиванием"),
            &theme,
        ));
        let flow = history::flow(history);
        if flow.nodes.is_empty() {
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
        let spot =
            |node: &history::Node| (PAD + node.col as f32 * COL, PAD + node.row as f32 * ROW);
        let tone = |node: &history::Node| match &node.kind {
            NodeKind::Address { place, .. } => color(place),
            NodeKind::Spend { inputs, .. } if *inputs > 1 => theme.warning,
            _ => theme.muted_foreground,
        };
        // связи: от правого края узла к левому краю следующего, плавной кривой
        let pan = self.flow_pan;
        let wires: Vec<(Point<Pixels>, Point<Pixels>, Hsla)> = flow
            .edges
            .iter()
            .map(|(a, b)| {
                let ((ax, ay), (bx, by)) = (spot(&flow.nodes[*a]), spot(&flow.nodes[*b]));
                // связь красится по трате: жёлтая у той, что связала адреса
                let spend = [a, b]
                    .into_iter()
                    .find(|i| matches!(flow.nodes[**i].kind, NodeKind::Spend { .. }));
                let c = match spend.map(|i| &flow.nodes[*i].kind) {
                    Some(NodeKind::Spend { inputs, .. }) if *inputs > 1 => theme.warning,
                    _ => theme.muted_foreground,
                };
                (
                    point(px(ax + W) + pan.x, px(ay + H / 2.) + pan.y),
                    point(px(bx) + pan.x, px(by + H / 2.) + pan.y),
                    c.opacity(0.7),
                )
            })
            .collect();
        let boxes = flow.nodes.iter().enumerate().map(|(i, node)| {
            let (x, y) = spot(node);
            let c = tone(node);
            let base = h_flex()
                .id(("flow-node", i))
                .absolute()
                .left(px(x) + pan.x)
                .top(px(y) + pan.y)
                .w(px(W))
                .h(px(H))
                .gap_2()
                .px_2p5()
                .rounded_lg()
                .border_1()
                .border_color(c.opacity(0.6))
                .bg(theme.background)
                .text_xs();
            match &node.kind {
                NodeKind::Address { place, funded } => base
                    .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(c))
                    .child(div().flex_1().min_w_0().truncate().child(name(place)))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(theme.muted_foreground)
                            .child(if *funded {
                                tr!("извне")
                            } else if place.0 == 1 {
                                tr!("сдача")
                            } else {
                                tr!("остаток")
                            }),
                    ),
                NodeKind::Spend {
                    txid,
                    height,
                    inputs,
                } => base
                    .bg(c.opacity(if *inputs > 1 { 0.14 } else { 0.06 }))
                    .child(
                        gpui_kit::component::Icon::new(IconName::ArrowRight)
                            .small()
                            .text_color(c),
                    )
                    // у связавшей траты место занято пометкой: номер транзакции не пишем
                    .child(div().flex_1().min_w_0().truncate().child(if *inputs > 1 {
                        when(*height)
                    } else {
                        format!("{} · {}", when(*height), short(txid))
                    }))
                    .when(*inputs > 1, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c)
                                .child(tr!("связала {n}", n = inputs)),
                        )
                    }),
                NodeKind::Out {
                    script,
                    units,
                    more,
                } => {
                    let (who, wallet) = self.recipient_name(n.coin, script);
                    base.border_color(wallet.unwrap_or(theme.border))
                        .when_some(wallet, |d, w| d.bg(w.opacity(0.14)))
                        .child(div().flex_1().min_w_0().truncate().child(if *more > 0 {
                            tr!("{who} и ещё {n}", who = who, n = more)
                        } else {
                            who
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(theme.mono_font_family.clone())
                                .text_color(theme.muted_foreground)
                                .child(self.money(u128::from(*units), n.coin)),
                        )
                }
            }
        });
        let rows = flow.nodes.iter().map(|n| n.row).max().unwrap_or(0) + 1;
        let view = (rows as f32 * ROW + PAD * 2.).min(VIEW);
        let canvas_el = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                for (from, to, color) in &wires {
                    let (a, b) = (bounds.origin + *from, bounds.origin + *to);
                    let bend = (b.x - a.x).abs() / 2.;
                    let mut path = PathBuilder::stroke(px(1.5));
                    path.move_to(a);
                    path.cubic_bezier_to(b, point(a.x + bend, a.y), point(b.x - bend, b.y));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, *color);
                    }
                }
            },
        )
        .absolute()
        .size_full();
        let stage = div()
            .id("flow")
            .relative()
            .h(px(view))
            .overflow_hidden()
            .border_t_1()
            .border_color(theme.table_row_border)
            .bg(theme.title_bar)
            .cursor_grab()
            .child(canvas_el)
            .children(boxes)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, _| {
                    this.flow_drag = Some((ev.position, this.flow_pan));
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                match (this.flow_drag, ev.pressed_button) {
                    (Some((from, pan)), Some(MouseButton::Left)) => {
                        this.flow_pan = pan + (ev.position - from);
                        cx.notify();
                    }
                    (Some(_), _) => this.flow_drag = None,
                    _ => {}
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.flow_drag = None),
            );
        let panel = panel.child(stage).child(
            ui::footer(&theme)
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr!("Жёлтая трата взяла монеты с нескольких адресов: для наблюдателя они теперь один владелец")),
                )
                .child(
                    Button::new("flow-home")
                        .ghost()
                        .small()
                        .label(tr!("В начало"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.flow_pan = Default::default();
                            cx.notify();
                        })),
                ),
        );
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
        if let Err(panel) = self.history_wait(n, title, hint, cx) {
            return panel;
        }
        let links = &n.links;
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

    /// Строка под историей: выгрузить её в файл для учёта.
    fn export_row(&self, coin: Coin, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        h_flex()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(theme.table_row_border)
            .child(
                Button::new("history-export")
                    .ghost()
                    .small()
                    .icon(IconName::FileDown)
                    .label(tr!("Сохранить в CSV"))
                    .on_click(cx.listener(move |this, _, _, cx| this.export_history(coin, cx))),
            )
    }

    /// Записать историю открытой сети в CSV в папку загрузок. Файл открывается таблицами.
    fn export_history(&mut self, coin: Coin, cx: &mut Context<Self>) {
        let test = self.config.testnet;
        let Some(n) = self.network(coin) else { return };
        let mut rows = vec![];
        if let Some(Ok(moves)) = &n.activity {
            for m in moves {
                let date = chrono::DateTime::from_timestamp(m.time, 0)
                    .filter(|_| m.time > 0)
                    .map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_default();
                let amount = crate::activity::amount(m.delta.unsigned_abs(), m.decimals, "");
                rows.push(vec![
                    date,
                    m.txid.clone(),
                    m.asset.clone(),
                    format!("{}{}", if m.delta < 0 { "-" } else { "" }, amount.trim()),
                    m.peer.clone(),
                    if m.failed { "failed" } else { "ok" }.to_string(),
                ]);
            }
        } else if let Some(Ok(history)) = &n.history {
            for e in history {
                let amount = chains::amount(e.delta.unsigned_abs().into(), coin, test);
                let (number, asset) = amount.split_once(' ').unwrap_or((&amount, ""));
                rows.push(vec![
                    if e.height > 0 {
                        e.height.to_string()
                    } else {
                        String::new()
                    },
                    e.txid.clone(),
                    asset.to_string(),
                    format!("{}{number}", if e.delta < 0 { "-" } else { "" }),
                    String::new(),
                    if e.height > 0 { "ok" } else { "pending" }.to_string(),
                ]);
            }
        }
        if rows.is_empty() {
            return self.flash(tr!("Сохранять нечего: история пуста"), cx);
        }
        // у сетей с обходом адресов сервер сообщает блок, а не время
        let first = if chains::many_addresses(coin) {
            "block"
        } else {
            "date_utc"
        };
        let text = csv(
            &[
                first,
                "transaction",
                "asset",
                "amount",
                "counterparty",
                "status",
            ],
            &rows,
        );
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(std::env::temp_dir);
        let name = format!(
            "keywarden-{}{}-{}.csv",
            coin.id(),
            if test { "-testnet" } else { "" },
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        let path = dir.join(name);
        // история это учёт без секретов, но чужим пользователям компьютера её видеть незачем
        match keywarden_core::vault::write_private(&path, text.as_bytes()) {
            Ok(()) => self.flash(
                tr!(
                    "Сохранено: {path}",
                    path = keywarden_kit::ui::tilde(&path.to_string_lossy())
                ),
                cx,
            ),
            Err(e) => self.flash(tr!("Файл не записан: {e}", e = e), cx),
        }
    }

    /// У каких сетей история собирается из транзакций и есть карта связей между адресами.
    pub(crate) fn has_history(&self, coin: Coin) -> bool {
        chains::many_addresses(coin)
    }

    /// Номер вкладки «История» у сетей со счетами: у TRON перед ней ещё «Ресурсы».
    pub(crate) fn activity_tab(coin: Coin) -> Option<usize> {
        match coin {
            // у TRON и Solana перед историей своя вкладка: ресурсы и стейкинг
            Coin::Tron | Coin::Sol => Some(4),
            Coin::Eth | Coin::Bnb => Some(3),
            _ => None,
        }
    }

    /// Загрузить историю сети со счетами, если её ещё нет.
    pub(crate) fn open_activity(&mut self, cx: &mut Context<Self>) {
        let coin = self.coin;
        let Some(n) = self.network(coin) else { return };
        if matches!(n.activity, Some(Ok(_))) {
            return;
        }
        let Some(server) = self.indexer(coin) else {
            return;
        };
        let Balance::Ready(found) = &n.balance else {
            return;
        };
        let addresses: Vec<String> = found.addresses.iter().map(|a| a.address.clone()).collect();
        let (generation, test) = (n.generation, self.config.testnet);
        let (tor, epoch) = (self.tor.clone(), self.epoch);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move {
                    let mut all = vec![];
                    for a in &addresses {
                        all.extend(crate::activity::load(&*tor, coin, test, &server, a)?);
                    }
                    all.sort_by_key(|m| std::cmp::Reverse(m.time));
                    Ok(all)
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
                    n.activity = Some(loaded);
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn activity_panel(&self, n: &Network, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let hint = if n.coin == Coin::Bnb {
            tr!(
                "Последние операции с монетой сети. Переводы токенов сервер истории не отдаёт. Нажатие копирует номер транзакции"
            )
        } else {
            tr!("Последние операции с монетой сети и токенами. Нажатие копирует номер транзакции")
        };
        let panel = ui::panel(&theme).child(ui::section(tr!("История"), hint, &theme));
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
        let moves = match &n.activity {
            Some(Ok(m)) if m.is_empty() => {
                return panel.child(note(
                    tr!("Операций пока не было").into(),
                    theme.muted_foreground,
                ));
            }
            Some(Ok(m)) => m,
            Some(Err(e)) => return panel.child(note(e.clone(), theme.danger)),
            None if self.indexer(n.coin).is_none() => {
                return panel.child(note(
                    if self.config.indexers {
                        tr!("У этой сети нет открытого сервера истории").into()
                    } else {
                        tr!("Запросы к серверам истории выключены в настройках").into()
                    },
                    theme.muted_foreground,
                ));
            }
            None if !matches!(n.balance, Balance::Ready(_)) => {
                return panel.child(note(
                    tr!("Сначала дождитесь баланса: по нему видно, что можно потратить").into(),
                    theme.muted_foreground,
                ));
            }
            None => {
                return panel.child(ui::loading(tr!("Спрашиваю сеть о транзакциях"), 4, &theme));
            }
        };
        let coin = n.coin;
        panel
            .children(
                moves
                    .iter()
                    .take(self.rows_shown)
                    .enumerate()
                    .map(|(ix, m)| {
                        let copy = m.txid.clone();
                        let came = m.delta >= 0;
                        let amount = if self.config.hide_balances {
                            format!("•••• {}", m.asset)
                        } else {
                            crate::activity::amount(m.delta.unsigned_abs(), m.decimals, &m.asset)
                        };
                        let date = chrono::DateTime::from_timestamp(m.time, 0)
                            .filter(|_| m.time > 0)
                            .map(|t| {
                                t.with_timezone(&chrono::Local)
                                    .format("%d.%m.%Y %H:%M")
                                    .to_string()
                            })
                            .unwrap_or_default();
                        // свой кошелёк и сохранённый адресат называются по имени
                        let peer = self
                            .contacts
                            .iter()
                            .find(|c| c.net == coin.id() && c.address.eq_ignore_ascii_case(&m.peer))
                            .map(|c| c.name.clone())
                            .unwrap_or_else(|| short(&m.peer));
                        // у TRON операция без получателя: вызов контракта или заморозка, ушла комиссия
                        let fee_only = m.peer.is_empty() && coin == Coin::Tron;
                        let peer = if fee_only {
                            tr!("комиссия за операцию").to_string()
                        } else {
                            peer
                        };
                        let side = match (m.peer.is_empty(), came) {
                            (true, _) => "",
                            (false, true) => tr!("от"),
                            (false, false) => tr!("кому"),
                        };
                        h_flex()
                            .id(("move", ix))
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
                                    .w(px(130.))
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(date),
                            )
                            .child(
                                div()
                                    .w(px(64.))
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(side),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .when(!fee_only, |d| {
                                        d.font_family(theme.mono_font_family.clone())
                                    })
                                    .text_color(theme.muted_foreground)
                                    .child(peer),
                            )
                            .when(m.failed, |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(theme.danger)
                                        .child(tr!("не прошла")),
                                )
                            })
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
                    }),
            )
            .child(self.export_row(n.coin, cx))
    }
}

/// Таблица в CSV: поля с запятой, кавычкой или переводом строки берутся в кавычки. Поле,
/// которое таблицы приняли бы за формулу, получает апостроф впереди: в историю попадают
/// чужие данные (названия токенов), и формуле в них не место.
fn csv(head: &[&str], rows: &[Vec<String>]) -> String {
    let cell = |text: &str| {
        // минус впереди у числа это сумма расхода, у всего остального возможная формула
        let formula = text.starts_with(['=', '+', '@'])
            || text.starts_with('-') && text.parse::<f64>().is_err();
        let text = if formula {
            format!("'{text}")
        } else {
            text.to_string()
        };
        if text.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", text.replace('"', "\"\""))
        } else {
            text
        }
    };
    let mut out = head.join(",");
    out.push('\n');
    for row in rows {
        let cells: Vec<String> = row.iter().map(|c| cell(c)).collect();
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    // не `use super::*`: вместе с ним приходит #[test] из gpui и подменяет обычный
    use super::csv;

    #[test]
    fn csv_quotes_what_needs_it_and_defuses_formulas() {
        let rows = vec![vec![
            "2026-11-30 10:00:00".to_string(),
            "a,b".to_string(),
            "=HYPERLINK(\"x\")".to_string(),
            "-1.5".to_string(),
        ]];
        let text = csv(&["date", "tx", "asset", "amount"], &rows);
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("date,tx,asset,amount"));
        assert_eq!(csv(&["a"], &[vec!["-2+3".to_string()]]), "a\n'-2+3\n");
        // отрицательная сумма остаётся числом, формула обезврежена
        assert_eq!(
            lines.next(),
            Some("2026-11-30 10:00:00,\"a,b\",\"'=HYPERLINK(\"\"x\"\")\",-1.5")
        );
    }
}
