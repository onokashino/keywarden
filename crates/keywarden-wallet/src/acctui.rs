//! Вкладка «Отправить» у сетей с простым переводом монеты со счёта (Solana, TRON): адрес и
//! сумма.
//! Кошелёк готовит перевод, Keywarden разбирает его сам, показывает в своём окне и
//! подписывает, кошелёк отправляет подписанное в сеть.

use crate::chains::{self, Net};
use crate::sendui::Stage;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{KeySpec, Request, Response};
use keywarden_core::secret::Secret;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_core::{sol, tron};
use keywarden_kit::client::{self, CallError};
use keywarden_kit::ui;
use serde_json::json;

pub(crate) struct AcctForm {
    to: Entity<InputState>,
    amount: Entity<InputState>,
    auth: Entity<InputState>,
    all: bool,
    /// адрес, с которого идёт перевод, и его номер
    from: String,
    index: u32,
    /// сколько на адресе, в минимальных единицах
    balance: Option<Result<u128, String>>,
    stage: Stage,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

/// Знаков после запятой у монеты сети.
fn decimals(coin: Coin) -> u32 {
    if coin == Coin::Sol { 9 } else { 6 }
}

/// Запас на комиссию TRON, sun: сколько сеть спишет, зависит от ресурсов адреса и заранее
/// точно не известно. С таким запасом перевод проходит и на новый адрес.
const TRON_RESERVE: u64 = 1_100_000;

/// Сколько уйдёт на комиссию сверх суммы (у TRON это верхняя оценка).
fn fee(coin: Coin) -> u64 {
    if coin == Coin::Sol {
        sol::FEE
    } else {
        TRON_RESERVE
    }
}

fn check_address(coin: Coin, text: &str) -> Result<(), String> {
    if coin == Coin::Sol {
        sol::parse_address(text).map(|_| ())
    } else {
        tron::parse_address(text).map(|_| ())
    }
}

/// Перевод TRX: данные транзакции для подписи (hex). Собирает их узел сети, но верить ему
/// на слово нельзя: ответ разбирается и сверяется с тем, что просили.
pub(crate) fn tron_raw(
    net: &dyn Net,
    server: &str,
    from: &str,
    to: &str,
    amount: u64,
) -> Result<String, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let reply = chains::post_json(
        net,
        from,
        &format!("{}/wallet/createtransaction", server.trim_end_matches('/')),
        json!({"owner_address": from, "to_address": to, "amount": amount, "visible": true}),
    )?;
    if let Some(error) = reply["Error"].as_str() {
        tracing::debug!("TRON: {error}");
        return Err(tr!("сеть отклонила запрос: {reason}", reason = error));
    }
    let hex = reply["raw_data_hex"].as_str().ok_or_else(bad)?;
    let raw = data_encoding::HEXLOWER_PERMISSIVE
        .decode(hex.as_bytes())
        .map_err(|_| bad())?;
    let t = tron::Transfer::parse(&raw)?;
    if t.from != tron::parse_address(from)?
        || t.to != tron::parse_address(to)?
        || t.amount != amount
    {
        return Err(tr!("сервер собрал не тот перевод: отправка остановлена").into());
    }
    Ok(hex.to_lowercase())
}

/// Перевод SOL: сообщение для подписи (hex). Спрашивает у сети недавний блок.
fn sol_message(
    net: &dyn Net,
    server: &str,
    from: &str,
    to: &str,
    lamports: u64,
) -> Result<String, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let latest = chains::rpc(
        net,
        from,
        server,
        "getLatestBlockhash",
        json!([{"commitment": "finalized"}]),
    )?;
    let blockhash = sol::parse_address(latest["value"]["blockhash"].as_str().ok_or_else(bad)?)
        .map_err(|_| bad())?;
    let transfer = sol::Transfer {
        from: sol::parse_address(from)?,
        to: sol::parse_address(to)?,
        lamports,
        blockhash,
    };
    Ok(data_encoding::HEXLOWER.encode(&transfer.message()))
}

/// Проверка перевода сетью без отправки: сеть сама скажет, пройдёт ли он (диагностика).
pub(crate) fn sol_simulate(
    net: &dyn Net,
    server: &str,
    from: &str,
    to: &str,
    lamports: u64,
) -> Result<String, String> {
    let message = sol_message(net, server, from, to, lamports)?;
    let message = data_encoding::HEXLOWER
        .decode(message.as_bytes())
        .map_err(|e| e.to_string())?;
    // подпись пустая: сеть её при такой проверке не сверяет
    let mut tx = vec![1];
    tx.extend_from_slice(&[0; 64]);
    tx.extend_from_slice(&message);
    let reply = chains::rpc(
        net,
        from,
        server,
        "simulateTransaction",
        json!([data_encoding::BASE64.encode(&tx), {"encoding": "base64", "sigVerify": false}]),
    )?;
    Ok(match &reply["value"]["err"] {
        serde_json::Value::Null => "ok".into(),
        e => e.to_string(),
    })
}

impl WalletWindow {
    fn acct_server(&self) -> String {
        let (coin, test) = (self.coin, self.config.testnet);
        self.config
            .servers
            .get(&chains::server_key(coin, test))
            .cloned()
            .unwrap_or_else(|| chains::default_server(coin, test).into())
    }

    pub(crate) fn open_acct(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.acct.is_some() {
            return;
        }
        // перевод идёт с адреса, выбранного для получения (по умолчанию первый)
        let index = self.receive_at.unwrap_or(0);
        let Some(from) = self
            .network(self.coin)
            .and_then(|n| self.listed(n))
            .and_then(|list| list.get(index as usize).cloned())
        else {
            return;
        };
        let to = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Адрес получателя")));
        let amount = cx.new(|cx| InputState::new(window, cx).placeholder("0.1"));
        let auth = cx.new(|cx| InputState::new(window, cx).masked(true));
        let subs = vec![
            cx.subscribe(&to, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&amount, |this, _, ev: &InputEvent, cx| {
                if let (InputEvent::Change, Some(form)) = (ev, &mut this.acct) {
                    form.all = false;
                }
                cx.notify();
            }),
            cx.subscribe_in(&auth, window, |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.acct_auth(cx);
                }
            }),
        ];
        to.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        // баланс адреса уже известен из обхода сети
        let balance = match self.network(self.coin).map(|n| &n.balance) {
            Some(Balance::Ready(f)) => f
                .addresses
                .iter()
                .find(|a| a.address == from)
                .map(|a| Ok(a.units)),
            _ => None,
        };
        self.acct = Some(AcctForm {
            to,
            amount,
            auth,
            all: false,
            from,
            index,
            balance,
            stage: Stage::Edit,
            error: None,
            _subs: subs,
        });
        cx.notify();
    }

    /// Сколько уйдёт получателю из введённого, в минимальных единицах.
    fn acct_plan(&self, form: &AcctForm, cx: &App) -> Option<Result<(String, u64), String>> {
        let Some(Ok(balance)) = &form.balance else {
            return None;
        };
        let to = form.to.read(cx).value().trim().to_string();
        let amount = form.amount.read(cx).value().trim().to_string();
        if to.is_empty() || (amount.is_empty() && !form.all) {
            return None;
        }
        Some((|| {
            check_address(self.coin, &to)?;
            let short = || tr!("не хватает средств вместе с комиссией").to_string();
            let fee = u128::from(fee(self.coin));
            let value = if form.all {
                balance
                    .checked_sub(fee)
                    .filter(|v| *v > 0)
                    .ok_or_else(short)?
            } else {
                keywarden_core::evm::parse_units(&amount, decimals(self.coin))?
            };
            if value == 0 || value + fee > *balance {
                return Err(short());
            }
            Ok((to, u64::try_from(value).map_err(|_| short())?))
        })())
    }

    fn acct_submit(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.acct else { return };
        if !matches!(form.stage, Stage::Edit) {
            return;
        }
        let (to, value) = match self.acct_plan(form, cx) {
            Some(Ok(p)) => p,
            Some(Err(e)) => return self.acct_fail(e, cx),
            None => return self.acct_fail(tr!("Укажите адрес и сумму").into(), cx),
        };
        let (server, tor, from, epoch, coin) = (
            self.acct_server(),
            self.tor.clone(),
            form.from.clone(),
            self.epoch,
            self.coin,
        );
        self.acct_stage(Stage::Busy(tr!("Собираю перевод").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let message = cx
                .background_spawn(async move {
                    if coin == Coin::Sol {
                        sol_message(&*tor, &server, &from, &to, value)
                    } else {
                        tron_raw(&*tor, &server, &from, &to, value)
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match message {
                    Ok(m) => this.acct_sign(m, cx),
                    Err(e) => this.acct_fail(e, cx),
                }
            });
        }));
    }

    fn acct_sign(&mut self, message: String, cx: &mut Context<Self>) {
        let (Some(id), Some(form)) = (self.selected.clone(), &self.acct) else {
            return;
        };
        let req = if self.coin == Coin::Sol {
            // у Solana каждый адрес это отдельный счёт: его номер и есть номер адреса
            Request::SolSign {
                id,
                test: self.config.testnet,
                account: form.index,
                message: message.clone(),
            }
        } else {
            Request::TronSign {
                account: self.config.coin(&id, self.coin.id()).account,
                id,
                test: self.config.testnet,
                index: form.index,
                raw: message.clone(),
            }
        };
        self.acct_stage(
            Stage::Busy(tr!("Подтвердите перевод в окне Keywarden").into()),
            cx,
        );
        self.tasks
            .push(client::call(cx, req, move |this, res, cx| match res {
                Ok(Response::SolSigned { raw } | Response::TronSigned { raw }) => {
                    this.acct_broadcast(raw, cx)
                }
                Ok(_) => this.acct_fail(tr!("неожиданный ответ Keywarden").into(), cx),
                Err(CallError::NeedsAuth(_)) => {
                    this.acct_stage(Stage::NeedAuth(message.clone()), cx)
                }
                Err(e) => this.acct_fail(e.message(), cx),
            }));
    }

    pub(crate) fn acct_auth(&mut self, cx: &mut Context<Self>) {
        let pin_set = self.prefs.as_ref().is_some_and(|p| p.pin_set);
        let Some(form) = &mut self.acct else { return };
        let Stage::NeedAuth(message) = &form.stage else {
            return;
        };
        let text = form.auth.read(cx).value().to_string();
        if text.is_empty() {
            return;
        }
        let message = message.clone();
        let secret = Secret::new(text);
        let req = if pin_set {
            Request::Elevate {
                pin: Some(secret),
                key: None,
            }
        } else {
            Request::Elevate {
                pin: None,
                key: Some(KeySpec {
                    password: Some(secret),
                    ..Default::default()
                }),
            }
        };
        self.tasks
            .push(client::call(cx, req, move |this, res, cx| match res {
                Ok(_) => this.acct_sign(message.clone(), cx),
                Err(e) => {
                    if let Some(form) = &mut this.acct {
                        form.error = Some(e.message());
                    }
                    cx.notify();
                }
            }));
    }

    fn acct_broadcast(&mut self, raw: String, cx: &mut Context<Self>) {
        let Some(form) = &self.acct else { return };
        let (server, tor, from, coin) = (
            self.acct_server(),
            self.tor.clone(),
            form.from.clone(),
            self.coin,
        );
        self.acct_stage(Stage::Busy(tr!("Отправляю в сеть").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let sent = cx
                .background_spawn(async move {
                    if coin == Coin::Sol {
                        return chains::rpc(
                            &*tor,
                            &from,
                            &server,
                            "sendTransaction",
                            json!([raw, {"encoding": "base64"}]),
                        )
                        .map(|v| v.as_str().unwrap_or_default().to_string());
                    }
                    let reply = chains::post_json(
                        &*tor,
                        &from,
                        &format!("{}/wallet/broadcasthex", server.trim_end_matches('/')),
                        json!({"transaction": raw}),
                    )?;
                    if reply["result"].as_bool() != Some(true) {
                        // причина приходит в hex
                        let reason = reply["message"]
                            .as_str()
                            .and_then(|m| {
                                data_encoding::HEXLOWER_PERMISSIVE.decode(m.as_bytes()).ok()
                            })
                            .and_then(|b| String::from_utf8(b).ok())
                            .or_else(|| reply["code"].as_str().map(String::from))
                            .unwrap_or_default();
                        return Err(tr!("сеть не приняла перевод: {reason}", reason = reason));
                    }
                    Ok(reply["txid"].as_str().unwrap_or_default().to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| match sent {
                Ok(id) => {
                    this.acct_stage(Stage::Done(id), cx);
                    this.flash(tr!("Перевод отправлен"), cx);
                    this.fetch(coin, true, cx);
                }
                Err(e) => this.acct_fail(e, cx),
            });
        }));
    }

    fn acct_stage(&mut self, stage: Stage, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.acct {
            form.stage = stage;
            form.error = None;
        }
        cx.notify();
    }

    fn acct_fail(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.acct {
            form.stage = Stage::Edit;
            form.error = Some(error);
        }
        cx.notify();
    }

    pub(crate) fn acct_panel(&self, n: &Network, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let test = self.config.testnet;
        let panel = ui::panel(&theme).child(ui::section(
            tr!("Отправить"),
            tr!("Перевод показывает и подписывает Keywarden: сверьте в его окне адрес и сумму"),
            &theme,
        ));
        let note = |text: String| {
            div()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(theme.table_row_border)
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let Some(form) = &self.acct else {
            return panel.child(note(tr!("Готовлю форму").into()));
        };
        if let Stage::Done(id) = &form.stage {
            let copy = id.clone();
            return panel
                .child(ui::row(
                    tr!("Отправлено"),
                    div()
                        .text_sm()
                        .font_family(theme.mono_font_family.clone())
                        .child(id.clone()),
                    &theme,
                ))
                .child(
                    ui::footer(&theme)
                        .child(div().flex_1())
                        .child(
                            Button::new("acct-copy-id")
                                .outline()
                                .icon(IconName::Copy)
                                .label(tr!("Скопировать номер"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    this.flash(tr!("Номер перевода скопирован"), cx);
                                })),
                        )
                        .child(
                            Button::new("acct-again")
                                .primary()
                                .label(tr!("Новый перевод"))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.acct = None;
                                    this.open_acct(w, cx);
                                })),
                        ),
                );
        }
        let balance = match &form.balance {
            Some(Ok(b)) => *b,
            _ => {
                return panel.child(note(
                    tr!("Сначала дождитесь баланса: по нему видно, что можно потратить").into(),
                ));
            }
        };
        let planned = self.acct_plan(form, cx);
        let busy = matches!(form.stage, Stage::Busy(_) | Stage::NeedAuth(_));
        let summary = match &planned {
            Some(Ok((_, value))) => Some(format!(
                "{} · {}",
                tr!(
                    "получателю {amount}",
                    amount = chains::amount(u128::from(*value), n.coin, test)
                ),
                if n.coin == Coin::Sol {
                    tr!(
                        "комиссия {fee}",
                        fee = chains::amount(u128::from(sol::FEE), n.coin, test)
                    )
                } else {
                    tr!(
                        "комиссия до {fee}",
                        fee = chains::amount(u128::from(TRON_RESERVE), n.coin, test)
                    )
                },
            )),
            _ => None,
        };
        let trouble = form.error.clone().or(match &planned {
            Some(Err(e)) => Some(e.clone()),
            _ => None,
        });
        let panel = panel
            .child(ui::row(
                tr!("С адреса"),
                v_flex()
                    .child(
                        div()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(form.from.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr!(
                                "на нём {amount}",
                                amount = chains::amount(balance, n.coin, test)
                            )),
                    ),
                &theme,
            ))
            .child(ui::row(tr!("Кому"), Input::new(&form.to), &theme))
            .child(ui::row(
                tr!("Сумма"),
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&form.amount)))
                    .child(
                        Button::new("acct-all")
                            .when(form.all, |b| b.primary())
                            .when(!form.all, |b| b.outline())
                            .label(tr!("Всё"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(form) = &mut this.acct {
                                    form.all = !form.all;
                                }
                                cx.notify();
                            })),
                    ),
                &theme,
            ))
            .when_some(summary, |p, text| {
                p.child(ui::row(
                    tr!("Итого"),
                    div()
                        .text_sm()
                        .font_family(theme.mono_font_family.clone())
                        .child(text),
                    &theme,
                ))
            })
            .when(matches!(form.stage, Stage::NeedAuth(_)), |p| {
                p.child(ui::row(
                    tr!("PIN или мастер-пароль"),
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(Input::new(&form.auth)))
                        .child(
                            Button::new("acct-auth")
                                .primary()
                                .small()
                                .label(tr!("Подтвердить"))
                                .on_click(cx.listener(|this, _, _, cx| this.acct_auth(cx))),
                        ),
                    &theme,
                ))
            });
        let status = match (&form.stage, trouble) {
            (Stage::Busy(what), _) => Some((what.clone(), theme.muted_foreground)),
            (Stage::NeedAuth(_), None) => Some((
                tr!("Keywarden просит подтвердить, что это вы").to_string(),
                theme.muted_foreground,
            )),
            (_, Some(e)) => Some((e, theme.danger)),
            _ => None,
        };
        panel.child(
            ui::footer(&theme)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .when_some(status, |d, (text, color)| {
                            d.child(div().text_xs().text_color(color).child(text))
                        }),
                )
                .child(
                    Button::new("acct-submit")
                        .primary()
                        .icon(IconName::ExternalLink)
                        .label(tr!("Отправить"))
                        .loading(matches!(form.stage, Stage::Busy(_)))
                        .disabled(busy || !matches!(planned, Some(Ok(_))))
                        .on_click(cx.listener(|this, _, _, cx| this.acct_submit(cx))),
                ),
        )
    }
}
