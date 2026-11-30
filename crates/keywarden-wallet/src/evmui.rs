//! Вкладка «Отправить» у Ethereum и BNB Smart Chain: монета сети или известный токен.
//! Кошелёк готовит транзакцию, Keywarden разбирает её сам, показывает в своём окне и
//! подписывает, кошелёк отправляет подписанное в сеть.

use crate::chains::{self, Net};
use crate::sendui::Stage;
use crate::shell::hug;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::evm::{self, Token, Tx};
use keywarden_core::ipc::{KeySpec, Request, Response};
use keywarden_core::secret::Secret;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::client::{self, CallError};
use keywarden_kit::ui;
use serde_json::{Value, json};

/// Газ обычного перевода монеты сети: величина задана самой сетью.
const PLAIN_GAS: u64 = 21_000;
/// Газ перевода токена до точной оценки: с запасом, чтобы итог в форме не занижался.
const TOKEN_GAS: u64 = 80_000;
/// Насколько цена газа выше рыночной на трёх скоростях, в процентах.
const SPEED: [u128; 3] = [100, 115, 140];

/// Что нужно знать о счёте перед переводом.
#[derive(Debug, Clone)]
pub(crate) struct Ready {
    /// номер следующего перевода с учётом тех, что ждут в очереди сети
    pub nonce: u64,
    /// номер первого перевода, который ещё не в блоке; меньше `nonce`: очередь не пуста
    pub mined: u64,
    pub gas_price: u128,
    pub balance: u128,
    /// известные токены сети и сколько их на этом адресе
    pub tokens: Vec<(Token, u128)>,
}

pub(crate) struct EvmForm {
    to: Entity<InputState>,
    amount: Entity<InputState>,
    auth: Entity<InputState>,
    /// 0: монета сети, дальше токены по порядку из `Ready`
    asset: usize,
    /// 0..2 по рынку, 3 своя цена газа из поля `gas_price`
    speed: usize,
    gas_price: Entity<InputState>,
    all: bool,
    /// адрес, с которого идёт перевод, и его номер в счёте
    pub(crate) from: String,
    index: u32,
    ready: Option<Result<Ready, String>>,
    stage: Stage,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

pub(crate) fn hex_u128(v: &Value) -> Result<u128, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let text = v.as_str().ok_or_else(bad)?.trim_start_matches("0x");
    // длинный ответ вызова контракта: число в последних 32 цифрах
    let text = &text[text.len().saturating_sub(32)..];
    if text.is_empty() {
        return Ok(0);
    }
    u128::from_str_radix(text, 16).map_err(|_| bad())
}

pub(crate) fn prepare(
    net: &dyn Net,
    server: &str,
    from: &str,
    listed: &[Token],
) -> Result<Ready, String> {
    let ask = |method: &str, params: Value| chains::rpc(net, from, server, method, params);
    let owner = evm::parse_address(from)?;
    let mut tokens = vec![];
    for token in listed {
        // balanceOf(адрес)
        let data = format!(
            "0x70a08231{}{}",
            "0".repeat(24),
            data_encoding::HEXLOWER.encode(&owner)
        );
        let call = json!([{"to": token.contract, "data": data}, "latest"]);
        // токен, о котором сервер не ответил, просто не предлагается к отправке
        if let Ok(v) = ask("eth_call", call).and_then(|v| hex_u128(&v)) {
            tokens.push((*token, v));
        }
    }
    Ok(Ready {
        nonce: hex_u128(&ask("eth_getTransactionCount", json!([from, "pending"]))?)? as u64,
        mined: hex_u128(&ask("eth_getTransactionCount", json!([from, "latest"]))?)? as u64,
        gas_price: hex_u128(&ask("eth_gasPrice", json!([]))?)?,
        balance: hex_u128(&ask("eth_getBalance", json!([from, "latest"]))?)?,
        tokens,
    })
}

/// Своя цена газа из поля, в gwei. Выше рыночной в 50 раз это почти наверняка опечатка.
fn own_gas_price(text: &str, market: u128) -> Result<u128, String> {
    let price = evm::parse_units(text.trim().replace(',', ".").as_str(), 9)
        .map_err(|_| tr!("укажите цену газа числом, в gwei"))?;
    if price == 0 {
        return Err(tr!("цена газа больше нуля").into());
    }
    if price > market.max(1_000_000_000).saturating_mul(50) {
        return Err(tr!("цена газа в 50 раз выше обычной: проверьте число").into());
    }
    Ok(price)
}

/// Цена газа для замены перевода. Сеть принимает замену, только если она дороже прежней
/// не меньше чем на десятую часть; берём с запасом и не ниже быстрой рыночной.
fn replace_price(old: Option<u128>, market: u128) -> u128 {
    let fast = market * SPEED[2] / 100;
    old.map_or(fast * 2, |old| fast.max(old + old / 8 + 1))
}

/// Перевод с этим номером из тех, что кошелёк отправлял сам и что ещё не в блоке.
fn queued(
    net: &dyn Net,
    server: &str,
    from: &str,
    hashes: &[String],
    nonce: u64,
) -> Option<(Tx, u128)> {
    hashes.iter().find_map(|hash| {
        let t = chains::rpc(net, from, server, "eth_getTransactionByHash", json!([hash])).ok()?;
        if !t["blockNumber"].is_null() || hex_u128(&t["nonce"]).ok()? as u64 != nonce {
            return None;
        }
        let price = hex_u128(&t["gasPrice"]).ok()?;
        let data = t["input"].as_str()?.trim_start_matches("0x");
        Some((
            Tx {
                nonce,
                gas_price: price,
                gas: hex_u128(&t["gas"]).ok()? as u64,
                to: evm::parse_address(t["to"].as_str()?).ok()?,
                value: hex_u128(&t["value"]).ok()?,
                data: data_encoding::HEXLOWER_PERMISSIVE
                    .decode(data.as_bytes())
                    .ok()?,
                chain_id: 0,
            },
            price,
        ))
    })
}

/// Перевод, собранный из формы: сама транзакция и что показать в итоге.
struct Planned {
    tx: Tx,
    /// сколько и чего получит адресат, словами
    amount: String,
    fee: u128,
}

impl EvmForm {
    pub(crate) fn stage(&self) -> &Stage {
        &self.stage
    }
}

impl WalletWindow {
    pub(crate) fn evm_server(&self) -> String {
        let (coin, test) = (self.coin, self.config.testnet);
        self.config
            .servers
            .get(&chains::server_key(coin, test))
            .cloned()
            .unwrap_or_else(|| chains::default_server(coin, test).into())
    }

    pub(crate) fn evm_chain(&self) -> u64 {
        evm::chain_id(self.coin == Coin::Bnb, self.config.testnet)
    }

    pub(crate) fn open_evm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.evm.is_some() {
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
        let amount = cx.new(|cx| InputState::new(window, cx).placeholder("0.01"));
        let auth = cx.new(|cx| InputState::new(window, cx).masked(true));
        let gas_price = cx.new(|cx| InputState::new(window, cx).placeholder("gwei"));
        let subs = vec![
            cx.subscribe(&to, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&gas_price, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&amount, |this, _, ev: &InputEvent, cx| {
                if let (InputEvent::Change, Some(form)) = (ev, &mut this.evm) {
                    form.all = false;
                }
                cx.notify();
            }),
            cx.subscribe_in(&auth, window, |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.evm_auth(cx);
                }
            }),
        ];
        to.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.evm = Some(EvmForm {
            to,
            amount,
            auth,
            asset: 0,
            speed: self.config.evm_speed.min(2),
            gas_price,
            all: false,
            from,
            index,
            ready: None,
            stage: Stage::Edit,
            error: None,
            _subs: subs,
        });
        self.evm_prepare(cx);
    }

    fn evm_prepare(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.evm else { return };
        let (from, server, tor, epoch) = (
            form.from.clone(),
            self.evm_server(),
            self.tor.clone(),
            self.epoch,
        );
        let listed = crate::tokens::evm_list(self.evm_chain(), &self.saved_tokens());
        self.tasks.push(cx.spawn(async move |this, cx| {
            let ready = cx
                .background_spawn(async move { prepare(&*tor, &server, &from, &listed) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let (true, Some(form)) = (this.epoch == epoch, &mut this.evm) {
                    form.ready = Some(ready);
                    cx.notify();
                }
            });
        }));
    }

    /// Что получится из введённого. `gas`: точная оценка газа, если она уже есть.
    fn evm_plan(
        &self,
        form: &EvmForm,
        gas: Option<u64>,
        cx: &App,
    ) -> Option<Result<Planned, String>> {
        let Some(Ok(ready)) = &form.ready else {
            return None;
        };
        let to = form.to.read(cx).value().trim().to_string();
        let amount = form.amount.read(cx).value().trim().to_string();
        if to.is_empty() || (amount.is_empty() && !form.all) {
            return None;
        }
        let unit = chains::amount(0, self.coin, self.config.testnet)
            .trim_start_matches("0 ")
            .to_string();
        Some((|| {
            let to = evm::parse_address(&to)?;
            let gas_price = match SPEED.get(form.speed) {
                Some(percent) => ready.gas_price * percent / 100,
                None => own_gas_price(form.gas_price.read(cx).value().as_ref(), ready.gas_price)?,
            };
            let short = || tr!("не хватает средств вместе с комиссией").to_string();
            let base = Tx {
                nonce: ready.nonce,
                gas_price,
                gas: PLAIN_GAS,
                to,
                value: 0,
                data: vec![],
                chain_id: self.evm_chain(),
            };
            if form.asset == 0 {
                let fee = gas_price * u128::from(PLAIN_GAS);
                let value = if form.all {
                    ready
                        .balance
                        .checked_sub(fee)
                        .filter(|v| *v > 0)
                        .ok_or_else(short)?
                } else {
                    evm::parse_units(&amount, 18)?
                };
                if value
                    .checked_add(fee)
                    .is_none_or(|total| total > ready.balance)
                {
                    return Err(short());
                }
                return Ok(Planned {
                    tx: Tx { value, ..base },
                    amount: format!("{} {unit}", evm::units_text(value, 18)),
                    fee,
                });
            }
            let (token, have) = ready.tokens.get(form.asset - 1).ok_or_else(short)?;
            let value = if form.all {
                *have
            } else {
                evm::parse_units(&amount, token.decimals)?
            };
            let gas = gas.unwrap_or(TOKEN_GAS);
            let fee = gas_price * u128::from(gas);
            if value == 0 || value > *have {
                return Err(tr!("столько этого токена на адресе нет").into());
            }
            // комиссия за перевод токена платится монетой сети
            if fee > ready.balance {
                return Err(tr!("не хватает {unit} на комиссию сети", unit = unit));
            }
            Ok(Planned {
                tx: Tx {
                    gas,
                    to: evm::parse_address(token.contract)?,
                    data: Tx::token_data(&to, value),
                    ..base
                },
                amount: format!(
                    "{} {}",
                    evm::units_text(value, token.decimals),
                    token.symbol
                ),
                fee,
            })
        })())
    }

    fn evm_submit(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.evm else { return };
        if !matches!(form.stage, Stage::Edit) {
            return;
        }
        let planned = match self.evm_plan(form, None, cx) {
            Some(Ok(p)) => p,
            Some(Err(e)) => return self.evm_fail(e, cx),
            None => return self.evm_fail(tr!("Укажите адрес и сумму").into(), cx),
        };
        if planned.tx.data.is_empty() {
            return self.evm_sign(planned.tx, cx);
        }
        // у перевода токена газ свой у каждого контракта: спрашиваем сеть и берём с запасом
        let (server, tor, from, epoch) = (
            self.evm_server(),
            self.tor.clone(),
            form.from.clone(),
            self.epoch,
        );
        self.evm_stage(Stage::Busy(tr!("Собираю перевод").into()), cx);
        let tx = planned.tx.clone();
        self.tasks.push(cx.spawn(async move |this, cx| {
            let call = json!([{
                "from": from,
                "to": evm::address_text(&tx.to),
                "data": format!("0x{}", data_encoding::HEXLOWER.encode(&tx.data)),
            }]);
            let gas = cx
                .background_spawn(async move {
                    chains::rpc(&*tor, &from, &server, "eth_estimateGas", call)
                        .and_then(|v| hex_u128(&v))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                let Some(form) = &this.evm else { return };
                let exact = match gas {
                    Ok(g) => (g * 125 / 100) as u64,
                    // сеть отказалась оценивать: такой перевод она и не выполнит
                    Err(e) => return this.evm_fail(e, cx),
                };
                match this.evm_plan(form, Some(exact), cx) {
                    Some(Ok(p)) => this.evm_sign(p.tx, cx),
                    Some(Err(e)) => this.evm_fail(e, cx),
                    None => this.evm_fail(tr!("Укажите адрес и сумму").into(), cx),
                }
            });
        }));
    }

    /// Попросить Keywarden подписать: он покажет своё окно с получателем, суммой и комиссией.
    pub(crate) fn evm_sign(&mut self, tx: Tx, cx: &mut Context<Self>) {
        let (Some(id), Some(form)) = (self.selected.clone(), &self.evm) else {
            return;
        };
        let payload = data_encoding::HEXLOWER.encode(&tx.payload());
        let req = Request::EvmSign {
            id: id.clone(),
            coin: self.coin.id().into(),
            test: self.config.testnet,
            account: self.config.coin(&id, self.coin.id()).account,
            index: form.index,
            tx: payload.clone(),
        };
        self.evm_stage(
            Stage::Busy(tr!("Подтвердите перевод в окне Keywarden").into()),
            cx,
        );
        self.tasks
            .push(client::call(cx, req, move |this, res, cx| match res {
                Ok(Response::EvmSigned { raw }) => this.evm_broadcast(raw, cx),
                Ok(_) => this.evm_fail(tr!("неожиданный ответ Keywarden").into(), cx),
                // сначала PIN или мастер-пароль: собранный перевод ждёт
                Err(CallError::NeedsAuth(_)) => {
                    this.evm_stage(Stage::NeedAuth(payload.clone()), cx)
                }
                Err(e) => this.evm_fail(e.message(), cx),
            }));
    }

    pub(crate) fn evm_auth(&mut self, cx: &mut Context<Self>) {
        let pin_set = self.prefs.as_ref().is_some_and(|p| p.pin_set);
        let Some(form) = &mut self.evm else { return };
        let Stage::NeedAuth(payload) = &form.stage else {
            return;
        };
        let text = form.auth.read(cx).value().to_string();
        let Ok(bytes) = data_encoding::HEXLOWER.decode(payload.as_bytes()) else {
            return;
        };
        let Ok(tx) = Tx::parse(&bytes) else { return };
        if text.is_empty() {
            return;
        }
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
                Ok(_) => this.evm_sign(tx.clone(), cx),
                Err(e) => {
                    if let Some(form) = &mut this.evm {
                        form.error = Some(e.message());
                    }
                    cx.notify();
                }
            }));
    }

    fn evm_broadcast(&mut self, raw: String, cx: &mut Context<Self>) {
        let Some(form) = &self.evm else { return };
        let (server, tor, from, coin) = (
            self.evm_server(),
            self.tor.clone(),
            form.from.clone(),
            self.coin,
        );
        self.evm_stage(Stage::Busy(tr!("Отправляю в сеть").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let sent = cx
                .background_spawn(async move {
                    chains::rpc(
                        &*tor,
                        &from,
                        &server,
                        "eth_sendRawTransaction",
                        json!([raw]),
                    )
                    .map(|v| v.as_str().unwrap_or_default().to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| match sent {
                Ok(id) => {
                    this.evm_remember(&id);
                    this.evm_stage(Stage::Done(id), cx);
                    this.flash(tr!("Перевод отправлен"), cx);
                    this.fetch(coin, true, cx);
                }
                Err(e) => this.evm_fail(e, cx),
            });
        }));
    }

    fn evm_sent_key(&self) -> Option<String> {
        let form = self.evm.as_ref()?;
        Some(format!(
            "{}:{}",
            chains::server_key(self.coin, self.config.testnet),
            form.from
        ))
    }

    /// Запомнить номер отправленного перевода: по нему его можно будет ускорить.
    fn evm_remember(&mut self, hash: &str) {
        let Some(key) = self.evm_sent_key() else {
            return;
        };
        let list = self.config.sent.entry(key).or_default();
        list.insert(0, hash.to_string());
        list.truncate(10);
        self.config.save();
    }

    /// Заменить первый перевод из очереди сети: тем же с ценой газа выше или, при отмене,
    /// пустым переводом самому себе. Перевод, отправленный не из этого кошелька, можно
    /// только отменить: что в нём было, кошелёк не знает.
    fn evm_replace(&mut self, cancel: bool, cx: &mut Context<Self>) {
        let (Some(form), Some(key)) = (&self.evm, self.evm_sent_key()) else {
            return;
        };
        let Some(Ok(ready)) = &form.ready else { return };
        if !matches!(form.stage, Stage::Edit) || ready.mined >= ready.nonce {
            return;
        }
        let hashes = self.config.sent.get(&key).cloned().unwrap_or_default();
        let (nonce, market, chain_id) = (ready.mined, ready.gas_price, self.evm_chain());
        let (server, tor, from, epoch) = (
            self.evm_server(),
            self.tor.clone(),
            form.from.clone(),
            self.epoch,
        );
        self.evm_stage(Stage::Busy(tr!("Собираю замену перевода").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let built = cx
                .background_spawn(async move {
                    let old = queued(&*tor, &server, &from, &hashes, nonce);
                    let gas_price = replace_price(old.as_ref().map(|(_, price)| *price), market);
                    match (cancel, old) {
                        (false, Some((tx, _))) => Ok(Tx {
                            gas_price,
                            chain_id,
                            ..tx
                        }),
                        (false, None) => Err(tr!(
                            "этот перевод отправлен не отсюда: ускорить нельзя, можно отменить"
                        )
                        .to_string()),
                        (true, _) => Ok(Tx {
                            nonce,
                            gas_price,
                            gas: PLAIN_GAS,
                            to: evm::parse_address(&from)?,
                            value: 0,
                            data: vec![],
                            chain_id,
                        }),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match built {
                    Ok(tx) => this.evm_sign(tx, cx),
                    Err(e) => this.evm_fail(e, cx),
                }
            });
        }));
    }

    pub(crate) fn evm_stage(&mut self, stage: Stage, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.evm {
            form.stage = stage;
            form.error = None;
        }
        cx.notify();
    }

    pub(crate) fn evm_fail(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.evm {
            form.stage = Stage::Edit;
            form.error = Some(error);
        }
        cx.notify();
    }

    pub(crate) fn evm_panel(&self, n: &Network, cx: &mut Context<Self>) -> Div {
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
        let Some(form) = &self.evm else {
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
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(tr!(
                                    "Сеть подтвердит перевод за время, которое зависит от комиссии"
                                )),
                        )
                        .child(
                            Button::new("evm-copy-id")
                                .outline()
                                .icon(IconName::Copy)
                                .label(tr!("Скопировать номер"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    this.flash(tr!("Номер перевода скопирован"), cx);
                                })),
                        )
                        .child(
                            Button::new("evm-again")
                                .primary()
                                .label(tr!("Новый перевод"))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.evm = None;
                                    this.open_evm(w, cx);
                                })),
                        ),
                );
        }
        let ready = match &form.ready {
            None => {
                return panel.child(ui::loading(
                    tr!("Спрашиваю сеть о счёте и комиссии"),
                    3,
                    &theme,
                ));
            }
            Some(Err(e)) => {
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
                            Button::new("evm-retry")
                                .outline()
                                .icon(IconName::RefreshCw)
                                .label(tr!("Повторить"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(form) = &mut this.evm {
                                        form.ready = None;
                                    }
                                    this.evm_prepare(cx);
                                    cx.notify();
                                })),
                        ),
                );
            }
            Some(Ok(r)) => r,
        };
        let planned = self.evm_plan(form, None, cx);
        let busy = matches!(form.stage, Stage::Busy(_) | Stage::NeedAuth(_));
        let native = chains::amount(ready.balance, n.coin, test);
        // что отправлять: монета сети и токены, которые на адресе есть
        let mut assets = vec![(None, native)];
        assets.extend(ready.tokens.iter().map(|(t, have)| {
            (
                None,
                format!("{} {}", evm::units_text(*have, t.decimals), t.symbol),
            )
        }));
        // на кнопках настоящая цена газа сейчас, в gwei
        let gwei = |percent: u128| {
            let price = ready.gas_price * percent / 100;
            // два знака, а у копеечного газа (тестовые сети, BNB) столько, чтобы не вышел ноль
            let step = if price >= 1_000_000_000 {
                10_000_000
            } else {
                10_000
            };
            let text = evm::units_text(price / step * step, 9);
            format!("{text} gwei")
        };
        let mut speeds: Vec<String> = [tr!("Не спеша"), tr!("Обычно"), tr!("Быстро")]
            .iter()
            .zip(SPEED)
            .map(|(name, percent)| format!("{name} · {}", gwei(percent)))
            .collect();
        speeds.push(tr!("Своя").to_string());
        let queue = ready.nonce.saturating_sub(ready.mined);
        let summary = match &planned {
            Some(Ok(p)) => Some(format!(
                "{} · {}",
                tr!("получателю {amount}", amount = p.amount),
                tr!("комиссия {fee}", fee = chains::amount(p.fee, n.coin, test)),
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
                div()
                    .text_sm()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(form.from.clone()),
                &theme,
            ))
            .when(assets.len() > 1, |p| {
                p.child(ui::row(
                    tr!("Что"),
                    hug(ui::segmented(
                        "evm-asset",
                        assets,
                        form.asset,
                        cx,
                        |this, ix, _, cx| {
                            if let Some(form) = &mut this.evm {
                                form.asset = ix;
                                form.all = false;
                            }
                            cx.notify();
                        },
                    )),
                    &theme,
                ))
            })
            .child(ui::row(tr!("Кому"), Input::new(&form.to), &theme))
            .children(self.contacts_row(n.coin, &form.to, cx))
            .child(ui::row(
                tr!("Сумма"),
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&form.amount)))
                    .child(
                        Button::new("evm-all")
                            .when(form.all, |b| b.primary())
                            .when(!form.all, |b| b.outline())
                            .label(tr!("Всё"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(form) = &mut this.evm {
                                    form.all = !form.all;
                                }
                                cx.notify();
                            })),
                    ),
                &theme,
            ))
            .child(ui::row(
                tr!("Скорость"),
                h_flex()
                    .gap_3()
                    .child(hug(ui::segmented(
                        "evm-speed",
                        speeds.iter().map(|s| (None, s.to_string())).collect(),
                        form.speed,
                        cx,
                        |this, ix, _, cx| {
                            if let Some(form) = &mut this.evm {
                                form.speed = ix;
                            }
                            cx.notify();
                        },
                    )))
                    .when(form.speed == 3, |d| {
                        d.child(div().w(px(90.)).child(Input::new(&form.gas_price)))
                    }),
                &theme,
            ))
            // пока первый перевод из очереди не пройдёт, следующие за ним тоже стоят
            .when(queue > 0, |p| {
                p.child(ui::row(
                    tr!("Очередь сети"),
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(theme.warning)
                                .child(tr!(
                                    "ждут подтверждения: {n}. Новый перевод встанет за ними",
                                    n = queue
                                )),
                        )
                        .child(
                            Button::new("evm-fast")
                                .outline()
                                .label(tr!("Ускорить первый"))
                                .disabled(busy)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.evm_replace(false, cx)),
                                ),
                        )
                        .child(
                            Button::new("evm-back")
                                .ghost()
                                .small()
                                .label(tr!("Отменить первый"))
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| this.evm_replace(true, cx))),
                        ),
                    &theme,
                ))
            })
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
                            Button::new("evm-auth")
                                .primary()
                                .label(tr!("Подтвердить"))
                                .on_click(cx.listener(|this, _, _, cx| this.evm_auth(cx))),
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
                    Button::new("evm-submit")
                        .primary()
                        .icon(IconName::ExternalLink)
                        .label(tr!("Отправить"))
                        .loading(matches!(form.stage, Stage::Busy(_)))
                        .disabled(busy || !matches!(planned, Some(Ok(_))))
                        .on_click(cx.listener(|this, _, _, cx| this.evm_submit(cx))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn own_gas_price_is_in_gwei_and_refuses_typos() {
        use super::own_gas_price;
        let market = 3_000_000_000;
        assert_eq!(own_gas_price(" 2,5 ", market).unwrap(), 2_500_000_000);
        assert!(own_gas_price("0", market).is_err());
        assert!(own_gas_price("abc", market).is_err());
        assert!(own_gas_price("151", market).is_err());
        // у сети с копеечным газом потолок считается от 1 gwei
        assert!(own_gas_price("40", 1_000).is_ok());
    }

    #[test]
    fn replacement_outbids_the_stuck_transfer() {
        use super::replace_price;
        let market = 1_000_000_000;
        // старая цена выше рынка: замена дороже её больше чем на десятую часть
        let old = 10_000_000_000u128;
        assert!(replace_price(Some(old), market) >= old * 110 / 100);
        // старая цена низкая: берём быструю рыночную
        assert_eq!(replace_price(Some(1), market), market * 140 / 100);
        // старая цена неизвестна: с большим запасом
        assert_eq!(replace_price(None, market), market * 280 / 100);
    }

    use super::hex_u128;
    use serde_json::json;

    #[test]
    fn numbers_from_the_node() {
        assert_eq!(hex_u128(&json!("0x0")), Ok(0));
        assert_eq!(hex_u128(&json!("0x")), Ok(0));
        assert_eq!(hex_u128(&json!("0x5208")), Ok(21_000));
        // ответ вызова контракта: 32 байта, число в конце
        let word = format!("0x{}{}", "0".repeat(56), "00bebc20");
        assert_eq!(hex_u128(&json!(word)), Ok(12_500_000));
        assert!(hex_u128(&json!(12)).is_err());
        assert!(hex_u128(&json!("0xzz")).is_err());
    }
}
