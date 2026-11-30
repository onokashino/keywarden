//! Страница сети: баланс, адрес для получения с QR-кодом, список адресов, счёт и вид адреса.

use crate::chains::{self, Address};
use crate::shell::{coin_tile, hug, short};
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_core::wallet_derive::{Coin, Script};
use keywarden_kit::ui;

/// Сторона пустого места под значок в середине кода, в клетках (нечётная, чтобы стоять ровно
/// по центру): около пятой части стороны. Запаса кода хватает с лихвой.
fn qr_hole(w: usize) -> usize {
    (w / 5) | 1
}

/// Клетка принадлежит одному из трёх угловых «глаз»: они рисуются отдельно, целиком.
fn qr_eye(w: usize, x: usize, y: usize) -> bool {
    (x < 7 && y < 7) || (x >= w - 7 && y < 7) || (x < 7 && y >= w - 7)
}

/// Фирменный QR-код в рамке постоянного размера: модули сливаются в скруглённые фигуры,
/// «глаза» скруглены, в середине значок сети. Тёмное на белом и с полями: так код читает
/// любая камера. Размер рамки не зависит от длины адреса, иначе карточка прыгала бы при
/// смене сети. Без текста остаётся пустая рамка.
fn qr_box(text: Option<&str>, coin: Coin, theme: &Theme) -> Div {
    const BOX: f32 = 220.;
    const INNER: f32 = 190.;
    let frame = div()
        .size(px(BOX))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_lg();
    let Some((w, cells)) = text.and_then(keywarden_core::totp::qr_matrix_strong) else {
        return frame.bg(theme.secondary);
    };
    // клетка целым числом пикселей: дробные дают полосы между клетками
    let c = (INNER / w as f32).floor().max(1.);
    let ink: Hsla = rgb(0x16132B).into();
    let hole = qr_hole(w);
    let from = (w - hole) / 2;
    let in_hole =
        |x: usize, y: usize| (from..from + hole).contains(&x) && (from..from + hole).contains(&y);
    let dark = |x: i32, y: i32| {
        x >= 0
            && y >= 0
            && (x as usize) < w
            && (y as usize) < w
            && cells[y as usize * w + x as usize]
            && !in_hole(x as usize, y as usize)
    };
    let r = px((c * 0.5).floor());
    let grid = div().flex().flex_col().children((0..w).map(|y| {
        div().flex().children((0..w).map(|x| {
            let (xi, yi) = (x as i32, y as i32);
            let cell = div().size(px(c));
            if qr_eye(w, x, y) || !dark(xi, yi) {
                return cell;
            }
            // угол скруглён, если с обеих его сторон светло: соседние модули сливаются
            let (up, down, left, right) = (
                dark(xi, yi - 1),
                dark(xi, yi + 1),
                dark(xi - 1, yi),
                dark(xi + 1, yi),
            );
            cell.bg(ink)
                .when(!up && !left, |d| d.rounded_tl(r))
                .when(!up && !right, |d| d.rounded_tr(r))
                .when(!down && !left, |d| d.rounded_bl(r))
                .when(!down && !right, |d| d.rounded_br(r))
        }))
    }));
    // «глаз»: тёмная рамка 7×7, белая 5×5 и тёмная середина 3×3, все скруглённые
    let eye = |x: usize, y: usize| {
        div()
            .absolute()
            .left(px(x as f32 * c))
            .top(px(y as f32 * c))
            .size(px(7. * c))
            .rounded(px(2. * c))
            .bg(ink)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(5. * c))
                    .rounded(px(1.4 * c))
                    .bg(gpui_kit::white())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(3. * c)).rounded(px(0.9 * c)).bg(ink)),
            )
    };
    frame.bg(gpui_kit::white()).child(
        div()
            .relative()
            .size(px(c * w as f32))
            .child(grid)
            .child(eye(0, 0))
            .child(eye(w - 7, 0))
            .child(eye(0, w - 7))
            .child(
                div()
                    .absolute()
                    .left(px(from as f32 * c))
                    .top(px(from as f32 * c))
                    .size(px(hole as f32 * c))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path(format!("line/{}.svg", coin.id()))
                            .size(px(((hole as f32 - 1.) * c).round()))
                            .text_color(theme.primary),
                    ),
            ),
    )
}

impl WalletWindow {
    fn hero(&self, n: &Network, theme: &Theme) -> Div {
        let id = self.selected.as_deref().unwrap_or_default();
        let prefs = self.config.coin(id, n.coin.id());
        let kind = match (n.coin.has_scripts(), chains::script(n.coin, &prefs.script)) {
            (false, _) => None,
            (_, Script::Segwit) => Some("SegWit"),
            (_, Script::Nested) => Some("Nested SegWit"),
            (_, Script::Legacy) => Some("Legacy"),
        };
        let net = chains::test_network(n.coin).filter(|_| self.config.testnet);
        let sub = match &n.account {
            Some(Ok(a)) if a.key => [net, Some(tr!("отдельный ключ")), kind]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            Some(Ok(a)) if a.watch => [net, Some(tr!("только наблюдение")), kind]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            Some(Ok(a)) => [net, Some(&format!("m/{}", a.path)[..]), kind]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            Some(Err(e)) => e.clone(),
            None => String::new(),
        };
        let (amount, note): (String, Option<(Hsla, String)>) = match &n.balance {
            Balance::Ready(f) => (
                self.money(f.units, n.coin),
                self.fiat(f.units, n.coin)
                    .map(|text| (theme.muted_foreground, text)),
            ),
            Balance::Loading => (
                // сумма по уже проверенным адресам растёт по ходу обхода
                match n.progress.partial() {
                    f if f.addresses.is_empty() => "…".into(),
                    f => self.money(f.units, n.coin),
                },
                Some((
                    theme.muted_foreground,
                    match n.progress.load(std::sync::atomic::Ordering::Relaxed) {
                        0 => tr!("спрашиваю сеть через Tor").into(),
                        done => tr!("проверено адресов: {n}", n = done),
                    },
                )),
            ),
            Balance::Waiting => (
                "…".into(),
                Some((theme.muted_foreground, tr!("ждёт Tor").into())),
            ),
            Balance::Failed(e) => ("—".into(), Some((theme.danger, e.clone()))),
        };
        // высота шапки постоянная: пока баланс грузится, справа две строки, потом одна
        h_flex()
            .h(px(56.))
            .gap_4()
            .child(coin_tile(n.coin, 48., theme))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(n.coin.label()),
                            )
                            // какая это сеть: основная или тестовая (и какая именно)
                            .child(match net {
                                Some(name) => ui::badge(name, theme.warning),
                                None => ui::badge("Mainnet", theme.success),
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .font_family(theme.mono_font_family.clone())
                            .child(sub),
                    ),
            )
            .child(
                v_flex()
                    .items_end()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .font_family(theme.mono_font_family.clone())
                            .child(amount),
                    )
                    .when_some(note, |d, (color, text)| {
                        d.child(
                            h_flex()
                                .gap_1p5()
                                .text_xs()
                                .text_color(color)
                                .when(matches!(n.balance, Balance::Loading), |d| {
                                    d.child(Spinner::new().xsmall().color(color))
                                })
                                .child(text),
                        )
                    }),
            )
    }

    /// Сервер, через который кошелёк видит эту сеть, и его замена на свой.
    fn server_row(&self, coin: Coin, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let test = self.config.testnet;
        let key = chains::server_key(coin, test);
        let own = self.config.servers.get(&key).cloned();
        let row = h_flex()
            .flex_shrink_0()
            .gap_2()
            .text_xs()
            .text_color(theme.muted_foreground);
        if let Some((_, input)) = self.server_edit.as_ref().filter(|(c, _)| *c == coin) {
            return row
                .child(tr!("Сервер"))
                .child(div().flex_1().min_w_0().child(Input::new(input).small()))
                .child(div().child(chains::server_kind(coin)))
                .child(
                    Button::new("server-save")
                        .primary()
                        .small()
                        .label(tr!("Сохранить"))
                        .on_click(cx.listener(move |this, _, _, cx| this.save_server(coin, cx))),
                )
                .child(
                    Button::new("server-cancel")
                        .ghost()
                        .small()
                        .label(tr!("Отмена"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.server_edit = None;
                            cx.notify();
                        })),
                );
        }
        let shown = own
            .clone()
            .unwrap_or_else(|| chains::default_server(coin, test).into());
        row.child(tr!("Сервер"))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .child(shown.clone()),
            )
            .child(if own.is_some() {
                ui::badge(tr!("свой"), theme.accent_foreground)
            } else {
                ui::badge(tr!("по умолчанию"), theme.muted_foreground)
            })
            .child(
                Button::new("server-edit")
                    .ghost()
                    .small()
                    .icon(IconName::SlidersHorizontal)
                    .label(tr!("Сменить"))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let input = cx.new(|cx| {
                            let mut s = InputState::new(w, cx)
                                .placeholder(chains::default_server(coin, test));
                            if let Some(own) = &own {
                                s.set_value(own.clone(), w, cx);
                            }
                            s
                        });
                        input.update(cx, |i, cx| i.focus(w, cx));
                        this.input_focused = true;
                        this.server_edit = Some((coin, input));
                        cx.notify();
                    })),
            )
    }

    /// Пустое поле возвращает сервер по умолчанию.
    fn save_server(&mut self, coin: Coin, cx: &mut Context<Self>) {
        let Some((_, input)) = &self.server_edit else {
            return;
        };
        let url = input.read(cx).value().trim().to_string();
        let key = chains::server_key(coin, self.config.testnet);
        if url.is_empty() {
            self.config.servers.remove(&key);
        } else if chains::server_ok(coin, &url) {
            self.config.servers.insert(key, url);
        } else {
            return self.flash(
                tr!(
                    "{network}: адрес сервера начинается с https:// или http://, у Electrum с ssl:// или tcp://",
                    network = coin.label()
                ),
                cx,
            );
        }
        self.config.save();
        self.server_edit = None;
        self.send = None;
        self.evm = None;
        self.acct = None;
        self.fetch(coin, true, cx);
        cx.notify();
    }

    fn receive_panel(&self, n: &Network, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let many = chains::many_addresses(n.coin);
        let Some(address) = self.receive(n) else {
            // место под код и адрес занято сразу: карточка не прыгает, когда адрес приходит
            return ui::panel(&theme)
                .child(ui::section(
                    tr!("Получение"),
                    tr!("Адрес появится, когда Keywarden ответит"),
                    &theme,
                ))
                .child(
                    h_flex()
                        .gap_5()
                        .p_4()
                        .items_start()
                        .border_t_1()
                        .border_color(theme.table_row_border)
                        .child(qr_box(None, n.coin, &theme))
                        .child(
                            v_flex()
                                .flex_1()
                                .gap_3()
                                .pt(px(26.))
                                .child(div().h(px(38.)).rounded_md().bg(theme.secondary))
                                .child(
                                    div()
                                        .h(px(32.))
                                        .w(px(280.))
                                        .rounded_md()
                                        .bg(theme.secondary),
                                ),
                        ),
                );
        };
        let copied = self.copied.as_deref() == Some(address.as_str());
        let copy = address.clone();
        let request_address = address.clone();
        // запрос платежа: с суммой в QR попадает ссылка, а не голый адрес
        let ask = self.ask.as_ref().filter(|(coin, _)| *coin == n.coin);
        let link = ask
            .and_then(|(_, input)| chains::payment_link(n.coin, &address, &input.read(cx).value()));
        let coin = n.coin;
        ui::panel(&theme)
            .child(ui::section(
                tr!("Получение"),
                if many {
                    tr!("После каждого поступления адрес меняется: так переводы труднее связать")
                } else {
                    tr!("У этой сети адрес постоянный. Для отдельных поступлений заведите ещё один")
                },
                &theme,
            ))
            .child(
                h_flex()
                    .gap_5()
                    .p_4()
                    .items_start()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .child(qr_box(Some(link.as_deref().unwrap_or(&address)), n.coin, &theme))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_3()
                            .child(ui::field_label(tr!("Адрес"), &theme))
                            .child(
                                div()
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(theme.border)
                                    .bg(theme.background)
                                    .text_sm()
                                    .font_family(theme.mono_font_family.clone())
                                    .child(address),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("copy-receive")
                                            .primary()
                                            .icon(if copied {
                                                IconName::Check
                                            } else {
                                                IconName::Copy
                                            })
                                            .label(if copied {
                                                tr!("Скопировано")
                                            } else {
                                                tr!("Скопировать")
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.copy(copy.clone(), cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("next-address")
                                            .outline()
                                            .icon(IconName::Plus)
                                            .label(if many {
                                                tr!("Другой адрес")
                                            } else {
                                                tr!("Ещё адрес")
                                            })
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.next_address(cx)),
                                            ),
                                    )
                                    .when(ask.is_none() && coin != Coin::Tron, |d| {
                                        d.child(
                                            Button::new("ask-amount")
                                                .ghost()
                                                .icon(IconName::QrCode)
                                                .label(tr!("Запросить сумму"))
                                                .on_click(cx.listener(move |this, _, w, cx| {
                                                    let input = cx.new(|cx| {
                                                        InputState::new(w, cx).placeholder("0.01")
                                                    });
                                                    cx.subscribe(&input, |_, _, _: &InputEvent, cx| {
                                                        cx.notify()
                                                    })
                                                    .detach();
                                                    input.update(cx, |i, cx| i.focus(w, cx));
                                                    this.input_focused = true;
                                                    this.ask = Some((coin, input));
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            )
                            .when_some(ask, |d, (_, input)| {
                                d.child(ui::field_label(tr!("Сумма в запросе"), &theme))
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .child(div().w(px(160.)).child(Input::new(input)))
                                            .when(link.is_some() && many, |d| {
                                                let keep = request_address.clone();
                                                d.child(
                                                    Button::new("keep-request")
                                                        .outline()
                                                        .icon(IconName::Save)
                                                        .label(tr!("Сохранить запрос"))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.keep_request(keep.clone(), cx)
                                                            },
                                                        )),
                                                )
                                            })
                                            .when_some(link.clone(), |d, link| {
                                                d.child(
                                                    Button::new("copy-link")
                                                        .outline()
                                                        .icon(IconName::Copy)
                                                        .label(tr!("Скопировать ссылку"))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.write_to_clipboard(
                                                                    ClipboardItem::new_string(
                                                                        link.clone(),
                                                                    ),
                                                                );
                                                                this.flash(
                                                                    tr!("Ссылка на оплату скопирована"),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(if link.is_some() {
                                                tr!("QR теперь содержит адрес и сумму: отправителю останется подтвердить")
                                            } else {
                                                tr!("Введите сумму: она попадёт в QR вместе с адресом")
                                            }),
                                    )
                            }),
                    ),
            )
    }

    fn requests_key(&self, coin: Coin) -> String {
        format!(
            "{}:{}",
            self.selected.as_deref().unwrap_or_default(),
            chains::server_key(coin, self.config.testnet)
        )
    }

    /// Сохранить запрос на оплату с суммой из поля и перейти к следующему свободному адресу:
    /// у каждого запроса свой адрес, иначе не понять, какой из них оплатили.
    fn keep_request(&mut self, address: String, cx: &mut Context<Self>) {
        let coin = self.coin;
        let Some((_, input)) = self.ask.as_ref().filter(|(c, _)| *c == coin) else {
            return;
        };
        let Ok(units) = crate::send::parse_amount(input.read(cx).value().trim()) else {
            return self.flash(tr!("Сумма не распознана"), cx);
        };
        let key = self.requests_key(coin);
        let list = self.config.requests.entry(key).or_default();
        if !list.iter().any(|r| r.address == address) {
            list.insert(
                0,
                crate::config::PayRequest {
                    address,
                    units,
                    created: chrono::Utc::now().timestamp(),
                },
            );
        }
        self.config.save();
        self.ask = None;
        self.next_address(cx);
        self.flash(tr!("Запрос сохранён, адрес получения сменён"), cx);
    }

    /// Сохранённые запросы на оплату и что по ним пришло.
    fn requests_panel(&self, n: &Network, cx: &mut Context<Self>) -> Option<Div> {
        let theme = cx.theme().clone();
        let coin = n.coin;
        let key = self.requests_key(coin);
        let list = self.config.requests.get(&key).filter(|l| !l.is_empty())?;
        let known = match &n.balance {
            Balance::Ready(f) => Some(f),
            _ => None,
        };
        let rows = list.iter().enumerate().map(|(ix, r)| {
            // сколько сейчас лежит на адресе запроса; ушедшее дальше уже не видно
            let got = known.and_then(|f| f.addresses.iter().find(|a| a.address == r.address));
            let (status, color) = match got {
                Some(a) if a.units >= u128::from(r.units) => (tr!("оплачен"), theme.success),
                Some(a) if a.units > 0 => (tr!("пришло меньше"), theme.warning),
                Some(a) if a.used => (tr!("были поступления"), theme.muted_foreground),
                Some(_) => (tr!("ждёт"), theme.muted_foreground),
                None => (tr!("неизвестно"), theme.muted_foreground),
            };
            let date = chrono::DateTime::from_timestamp(r.created, 0)
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%d.%m.%Y %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let (copy, drop) = (r.address.clone(), r.address.clone());
            let key = key.clone();
            h_flex()
                .id(("request", ix))
                .h(px(44.))
                .flex_shrink_0()
                .gap_3()
                .px_4()
                .border_t_1()
                .border_color(theme.table_row_border)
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
                        .id(("request-address", ix))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .text_sm()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(crate::shell::short(&r.address))
                        .on_click(cx.listener(move |this, _, _, cx| this.copy(copy.clone(), cx))),
                )
                .child(ui::badge(status, color))
                .child(
                    div()
                        .w(px(150.))
                        .flex_shrink_0()
                        .text_right()
                        .text_sm()
                        .font_family(theme.mono_font_family.clone())
                        .child(self.money(u128::from(r.units), coin)),
                )
                .child(
                    Button::new(("request-drop", ix))
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(list) = this.config.requests.get_mut(&key) {
                                list.retain(|r| r.address != drop);
                            }
                            this.config.save();
                            cx.notify();
                        })),
                )
        });
        Some(
            ui::panel(&theme)
                .child(ui::section(
                    tr!("Запросы на оплату"),
                    tr!("У каждого запроса свой адрес. Статус считается по тому, что лежит на адресе сейчас"),
                    &theme,
                ))
                .children(rows),
        )
    }

    /// Строка таблицы адресов: метка, адрес, состояние, баланс; действия под курсором.
    fn address_row(
        &self,
        coin: Coin,
        a: &Address,
        receive: Option<&str>,
        group: Option<Hsla>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let copied = self.copied.as_deref() == Some(a.address.as_str());
        // состояние адреса не подменяется отметкой о копировании: она стоит у самого адреса
        let badge = if receive == Some(a.address.as_str()) {
            ui::badge(tr!("для получения"), theme.primary)
        } else if a.chain == 1 {
            ui::badge(tr!("сдача"), theme.muted_foreground)
        } else if a.used {
            ui::badge(tr!("использован"), theme.muted_foreground)
        } else {
            ui::badge(tr!("свободен"), theme.success)
        };
        let (copy, index) = (a.address.clone(), a.index);
        let pick = a.chain == 0;
        let row = SharedString::from(format!("addr-{}-{}", a.chain, a.index));
        let editing = self
            .label_edit
            .as_ref()
            .filter(|(address, _)| *address == a.address);
        let label: AnyElement = match (editing, self.label(coin, &a.address)) {
            (Some((_, input)), _) => h_flex()
                .gap_1()
                .child(div().flex_1().min_w_0().child(Input::new(input).small()))
                .child(
                    Button::new(SharedString::from(format!("{row}-ok")))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Check)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.save_label(coin, cx)
                        })),
                )
                .into_any_element(),
            (None, Some(text)) => div()
                .truncate()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(text.to_string())
                .into_any_element(),
            (None, None) => div()
                .truncate()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(tr!("без метки"))
                .into_any_element(),
        };
        let (edit_address, edit_text) = (
            a.address.clone(),
            self.label(coin, &a.address).unwrap_or_default().to_string(),
        );
        h_flex()
            .id(row.clone())
            .group(row.clone())
            .h(px(44.))
            .flex_shrink_0()
            .gap_3()
            .px_4()
            .border_t_1()
            .border_color(theme.table_row_border)
            .cursor_pointer()
            .hover(|d| d.bg(theme.secondary.opacity(0.4)))
            // точка группы связей: адреса одного цвета наблюдатель считает одним владельцем
            .child(
                div()
                    .size(px(8.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(group.unwrap_or(theme.border)),
            )
            .child(div().w(px(190.)).flex_shrink_0().child(label))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(if copied {
                                theme.primary
                            } else {
                                theme.muted_foreground
                            })
                            .font_family(theme.mono_font_family.clone())
                            .child(short(&a.address)),
                    )
                    // только что скопирован: галочка рядом с адресом, гаснет вместе с сообщением
                    .when(copied, |d| {
                        d.child(
                            gpui_kit::component::Icon::new(IconName::Check)
                                .small()
                                .text_color(theme.primary)
                                .with_animation(
                                    row.clone(),
                                    Animation::new(std::time::Duration::from_millis(160))
                                        .with_easing(ease_out_quint()),
                                    |el, t| el.opacity(t),
                                ),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .invisible()
                    .group_hover(row.clone(), |d| d.visible())
                    .child(
                        Button::new(SharedString::from(format!("{row}-label")))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Pencil)
                            .tooltip(tr!("Метка"))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                let input = cx.new(|cx| {
                                    let mut s = InputState::new(w, cx)
                                        .placeholder(tr!("От кого или за что"));
                                    s.set_value(edit_text.clone(), w, cx);
                                    s
                                });
                                cx.subscribe_in(
                                    &input,
                                    w,
                                    move |this, _, ev: &InputEvent, _, cx| {
                                        if let InputEvent::PressEnter { .. } = ev {
                                            this.save_label(coin, cx);
                                        }
                                    },
                                )
                                .detach();
                                input.update(cx, |i, cx| i.focus(w, cx));
                                this.input_focused = true;
                                this.label_edit = Some((edit_address.clone(), input));
                                cx.notify();
                            })),
                    ),
            )
            .child(badge)
            .child(
                div()
                    .w(px(150.))
                    .flex_shrink_0()
                    .text_right()
                    .text_sm()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(if a.units > 0 {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .child(self.money(a.units, coin)),
            )
            // нажатие копирует адрес, а адрес приёма ещё и показывает в QR-коде
            .on_click(cx.listener(move |this, _, _, cx| {
                if pick {
                    this.receive_at = Some(index);
                }
                this.copy(copy.clone(), cx)
            }))
    }

    fn addresses_panel(&self, n: &Network, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let many = chains::many_addresses(n.coin);
        let head = ui::section(
            tr!("Адреса"),
            tr!("Нажатие копирует адрес. Метка видна только вам и хранится в базе"),
            &theme,
        );
        let panel = ui::panel(&theme).child(head);
        // пока идёт обход, показываем уже проверенные адреса: список растёт на глазах
        let partial = n.progress.partial();
        let found = match &n.balance {
            Balance::Ready(f) => f,
            Balance::Loading if !partial.addresses.is_empty() => &partial,
            Balance::Failed(e) => {
                let coin = n.coin;
                return panel.child(
                    h_flex()
                        .gap_3()
                        .px_4()
                        .py_3()
                        .border_t_1()
                        .border_color(theme.table_row_border)
                        .child(
                            div()
                                .flex_1()
                                .text_sm()
                                .text_color(theme.danger)
                                .child(e.clone()),
                        )
                        .child(
                            Button::new("retry")
                                .outline()
                                .small()
                                .icon(IconName::RefreshCw)
                                .label(tr!("Повторить"))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.fetch(coin, true, cx)),
                                ),
                        ),
                );
            }
            _ => {
                return panel.child(
                    div()
                        .px_4()
                        .py_3()
                        .border_t_1()
                        .border_color(theme.table_row_border)
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(tr!("Список появится, когда ответит сеть")),
                );
            }
        };
        let receive = self.receive(n);
        // фильтры одним нажатием; у сетей с одним адресом на счёт сдачи не бывает
        let mut filters = vec![tr!("Все"), tr!("С монетами"), tr!("Свободные")];
        if many {
            filters.push(tr!("Сдача"));
        }
        let filter = (self.tab as usize).min(filters.len() - 1);
        let query = self
            .addr_query
            .as_ref()
            .map(|q| q.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let tools = h_flex()
            .flex_wrap()
            .gap_2()
            .px_4()
            .pb_3()
            .when_some(self.addr_query.as_ref(), |d, q| {
                d.child(div().w(px(240.)).child(Input::new(q).small()))
            })
            .children(filters.into_iter().enumerate().map(|(i, name)| {
                let on = i == filter;
                div()
                    .id(("addr-filter", i))
                    .px_2p5()
                    .py_1()
                    .rounded_full()
                    .border_1()
                    .text_xs()
                    .cursor_pointer()
                    .when(on, |d| {
                        d.border_color(theme.primary.opacity(0.5))
                            .bg(theme.primary.opacity(0.14))
                    })
                    .when(!on, |d| {
                        d.border_color(theme.border)
                            .text_color(theme.muted_foreground)
                            .hover(|d| d.text_color(theme.foreground))
                    })
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tab = i as u32;
                        cx.notify();
                    }))
            }));
        // «Все»: использованные и три ближайших свободных адреса приёма
        let mut free = 0;
        let rows: Vec<&Address> = found
            .addresses
            .iter()
            .filter(|a| match filter {
                1 => a.units > 0,
                2 => a.chain == 0 && !a.used,
                3 => a.chain == 1 && a.used,
                _ => {
                    if !many || a.used {
                        return true;
                    }
                    free += 1;
                    a.chain == 0 && free <= 3
                }
            })
            .filter(|a| {
                query.is_empty()
                    || a.address.to_lowercase().contains(&query)
                    || self
                        .label(n.coin, &a.address)
                        .is_some_and(|l| l.to_lowercase().contains(&query))
            })
            .take(200)
            .collect();
        // цвет группы связей: известен, когда загружена история
        let palette = [
            theme.chart_1,
            theme.chart_2,
            theme.chart_3,
            theme.chart_4,
            theme.chart_5,
        ];
        let groups = match &n.history {
            Some(Ok(h)) => crate::history::links(h).groups,
            _ => vec![],
        };
        let group = |a: &Address| {
            groups
                .iter()
                .position(|g| g.contains(&(a.chain, a.index)))
                .map(|i| palette[i % palette.len()])
        };
        let panel = panel.child(tools);
        if rows.is_empty() {
            return panel.child(
                div()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!("Под фильтр ничего не подходит")),
            );
        }
        panel.children(
            rows.into_iter()
                .map(|a| self.address_row(n.coin, a, receive.as_deref(), group(a), cx))
                .collect::<Vec<_>>(),
        )
    }

    /// Кран тестовой сети. Раздать монеты из самого кошелька нельзя: все краны просят
    /// капчу или вход, поэтому кнопка копирует адрес и открывает сайт крана.
    fn faucet_panel(&self, n: &Network, url: &'static str, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let host = url
            .trim_start_matches("https://")
            .split('/')
            .next()
            .unwrap_or(url)
            .to_string();
        let address = self.receive(n);
        ui::panel(&theme)
            .child(ui::section(
                tr!("Тестовые монеты"),
                tr!("Кран раздаёт их бесплатно. Сайт откроется в обычном браузере, не через Tor"),
                &theme,
            ))
            .child(ui::row(
                tr!("Кран"),
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(host),
                    )
                    .child(
                        Button::new("faucet")
                            .outline()
                            .icon(IconName::ExternalLink)
                            .label(tr!("Скопировать адрес и открыть"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(a) = address.clone() {
                                    this.copy(a, cx);
                                }
                                cx.open_url(url);
                            })),
                    ),
                &theme,
            ))
    }

    fn params_panel(&self, n: &Network, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let id = self.selected.as_deref().unwrap_or_default();
        let prefs = self.config.coin(id, n.coin.id());
        let kinds = [Script::Segwit, Script::Nested, Script::Legacy];
        let current = chains::script(n.coin, &prefs.script);
        ui::panel(&theme)
            .child(ui::section(
                tr!("Вид адреса и счёт"),
                tr!("Нужны, когда кошелёк перенесён из другой программы и его деньги лежат на адресах другого вида или счёта"),
                &theme,
            ))
            .when(n.coin.has_scripts(), |p| {
                p.child(ui::row(
                    tr!("Вид адреса"),
                    hug(ui::segmented(
                        "script",
                        vec![
                            (None, "SegWit".to_string()),
                            (None, "Nested".to_string()),
                            (None, "Legacy".to_string()),
                        ],
                        kinds.iter().position(|k| *k == current).unwrap_or(0),
                        cx,
                        move |this, ix, _, cx| this.set_script(chains::script_id(kinds[ix]), cx),
                    )),
                    &theme,
                ))
            })
            .child(ui::row(
                tr!("Номер счёта"),
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("account-less")
                            .outline()
                            .small()
                            .icon(IconName::Minus)
                            .on_click(cx.listener(|this, _, _, cx| this.set_account(-1, cx))),
                    )
                    .child(
                        div()
                            .w(px(36.))
                            .text_center()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(prefs.account.to_string()),
                    )
                    .child(
                        Button::new("account-more")
                            .outline()
                            .small()
                            .icon(IconName::Plus)
                            .on_click(cx.listener(|this, _, _, cx| this.set_account(1, cx))),
                    ),
                &theme,
            ))
    }

    /// Страница сети: баланс и вкладки «Получить», «Адреса», «Счёт».
    pub(crate) fn detail(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let base = v_flex()
            .id("detail")
            .size_full()
            .p_6()
            .gap_5()
            .overflow_y_scroll();
        let Some(n) = self.network(self.coin) else {
            return base;
        };
        let coin = n.coin;
        let server_row = self.server_row(coin, cx);
        let ok = matches!(n.account, Some(Ok(_)));
        let failed = matches!(n.balance, Balance::Failed(_));
        let base = base
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_start()
                    .gap_3()
                    .child(self.hero(n, &theme).flex_1().min_w_0())
                    .when(failed, |d| {
                        d.child(
                            Button::new("retry-hero")
                                .outline()
                                .icon(IconName::RefreshCw)
                                .label(tr!("Повторить"))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.fetch(coin, true, cx)),
                                ),
                        )
                    }),
            )
            .child(server_row);
        if !ok {
            return base;
        }
        let used = match &n.balance {
            Balance::Ready(f) => f.addresses.iter().filter(|a| a.used).count(),
            _ => 0,
        };
        let tabs = vec![
            (Some(IconName::QrCode), tr!("Получить").to_string()),
            (
                Some(IconName::List),
                if used > 0 {
                    tr!("Адреса · {n}", n = used)
                } else {
                    tr!("Адреса").to_string()
                },
            ),
        ];
        let mut tabs = tabs;
        tabs.push((Some(IconName::ExternalLink), tr!("Отправить").to_string()));
        if coin == Coin::Tron {
            tabs.push((
                Some(IconName::SlidersHorizontal),
                tr!("Ресурсы").to_string(),
            ));
        }
        if coin == Coin::Sol {
            tabs.push((Some(IconName::Coins), tr!("Стейкинг").to_string()));
        }
        if self.has_history(coin) {
            tabs.push((Some(IconName::RotateCcwClock), tr!("История").to_string()));
            tabs.push((Some(IconName::Globe), tr!("Связи").to_string()));
        }
        if Self::activity_tab(coin).is_some() {
            tabs.push((Some(IconName::RotateCcwClock), tr!("История").to_string()));
            tabs.push((Some(IconName::Coins), tr!("Токены").to_string()));
        }
        tabs.push((Some(IconName::KeySquare), tr!("Подпись").to_string()));
        if Self::swap_tab(coin).is_some() {
            tabs.push((Some(IconName::ArrowLeftRight), tr!("Обмен").to_string()));
        }
        let section = self.section.min(tabs.len() - 1);
        let faucet = chains::faucet(coin).filter(|_| self.config.testnet);
        // колонка прокручивается: карточки не должны сжиматься под высоту окна
        base.child(h_flex().flex_shrink_0().child(ui::segmented(
            "sections",
            tabs,
            section,
            cx,
            |this, ix, w, cx| this.set_section(ix, w, cx),
        )))
        // проявляется только содержимое вкладки: шапка и сами вкладки стоят на месте, иначе
        // при каждом переключении мигала бы вся страница
        .child(
            v_flex()
                .flex_shrink_0()
                .gap_5()
                .map(|d| match section {
                    0 => d
                        .child(self.receive_panel(n, cx).flex_shrink_0())
                        .children(self.requests_panel(n, cx).map(|p| p.flex_shrink_0()))
                        .when_some(faucet, |d, url| {
                            d.child(self.faucet_panel(n, url, cx).flex_shrink_0())
                        }),
                    s if Some(s) == Self::swap_tab(coin) && self.watching(coin) => {
                        d.child(self.watch_panel(tr!("Обмен"), cx).flex_shrink_0())
                    }
                    s if Some(s) == Self::swap_tab(coin)
                        && Self::dex_router(coin).is_some()
                        && !self.swap_cross =>
                    {
                        d.child(self.dex_panel(cx).flex_shrink_0())
                    }
                    s if Some(s) == Self::swap_tab(coin) => {
                        d.child(self.swap_panel(cx).flex_shrink_0())
                    }
                    2 if self.watching(coin) => {
                        d.child(self.watch_panel(tr!("Отправить"), cx).flex_shrink_0())
                    }
                    s if s == Self::sign_tab(coin) && self.watching(coin) => d.child(
                        self.watch_panel(tr!("Подпись сообщения"), cx)
                            .flex_shrink_0(),
                    ),
                    s if s == Self::sign_tab(coin) => d.child(self.sign_panels(cx).flex_shrink_0()),
                    s if Some(s) == Self::tokens_tab(coin) => {
                        d.child(self.tokens_panel(n, cx).flex_shrink_0())
                    }
                    s if Some(s) == Self::activity_tab(coin) => {
                        d.child(self.activity_panel(n, cx).flex_shrink_0())
                    }
                    3 if coin == Coin::Tron => d
                        .child(self.resources_panel(cx).flex_shrink_0())
                        .child(self.voting_panel(cx).flex_shrink_0()),
                    3 if coin == Coin::Sol => d.child(self.sol_stake_panel(cx).flex_shrink_0()),
                    3 => d.child(self.history_panel(n, cx).flex_shrink_0()),
                    4 => d
                        .children(self.graph_panel(n, cx).map(|p| p.flex_shrink_0()))
                        .child(self.links_panel(n, cx).flex_shrink_0()),
                    2 if matches!(coin, Coin::Eth | Coin::Bnb) => {
                        d.child(self.evm_panel(n, cx).flex_shrink_0())
                    }
                    2 if matches!(coin, Coin::Sol | Coin::Tron) => {
                        d.child(self.acct_panel(n, cx).flex_shrink_0())
                    }
                    2 => d.child(self.send_panel(n, cx).flex_shrink_0()),
                    // вид адреса и счёт нужны редко: они под списком адресов и раскрываются по нажатию.
                    // У Solana счёт и есть адрес: номера перебираются кнопкой «Ещё адрес»
                    _ => d
                        .child(self.addresses_panel(n, cx).flex_shrink_0())
                        .when(coin != Coin::Sol && !self.advanced, |d| {
                            d.child(
                                h_flex().flex_shrink_0().child(
                                    Button::new("advanced")
                                        .ghost()
                                        .small()
                                        .icon(IconName::SlidersHorizontal)
                                        .label(tr!(
                                            "Кошелёк из другой программы: вид адреса и счёт"
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.advanced = true;
                                            cx.notify();
                                        })),
                                ),
                            )
                        })
                        .when(coin != Coin::Sol && self.advanced, |d| {
                            d.child(self.params_panel(n, cx).flex_shrink_0())
                        }),
                })
                .relative()
                .with_animation(
                    ("tab", coin as usize * 8 + section),
                    Animation::new(std::time::Duration::from_millis(200))
                        .with_easing(ease_out_quint()),
                    |el, t| el.opacity(0.4 + 0.6 * t).top(px(6. * (1. - t))),
                ),
        )
        .children(self.advice_panel(cx).map(|p| p.flex_shrink_0()))
        .child(div().flex_shrink_0().h(px(8.)))
    }
}
