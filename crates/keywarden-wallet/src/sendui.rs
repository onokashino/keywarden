//! Вкладка «Отправить»: адрес, сумма, скорость. Кошелёк собирает перевод, Keywarden показывает
//! его в своём окне подтверждения и подписывает, кошелёк отправляет подписанное в сеть.

use crate::btc::{self, Prepared};
use crate::chains;
use crate::send::{self, Keys, Plan};
use crate::shell::hug;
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
use keywarden_kit::client::{self, CallError};
use keywarden_kit::ui;

pub(crate) enum Stage {
    Edit,
    /// идёт шаг перевода: что именно
    Busy(String),
    /// Keywarden просит PIN или мастер-пароль; собранный перевод ждёт
    NeedAuth(String),
    /// отправлено: номер транзакции
    Done(String),
}

pub(crate) struct SendForm {
    to: Entity<InputState>,
    amount: Entity<InputState>,
    auth: Entity<InputState>,
    /// 0 за сутки, 1 за час, 2 в следующий блок, 3 своя ставка из поля `rate`
    speed: usize,
    rate: Entity<InputState>,
    /// остальные получатели того же перевода: адрес как введён, сумма и скрипт
    more: Vec<(String, u64, bitcoin::ScriptBuf)>,
    /// монеты, выбранные вручную; пусто: кошелёк выбирает сам
    picked: std::collections::BTreeSet<String>,
    /// список монет раскрыт
    coins_open: bool,
    /// когда комиссии спрашивались последний раз, «14:03»
    rates_at: Option<String>,
    /// отправить всё, что есть
    all: bool,
    prepared: Option<Result<Prepared, String>>,
    stage: Stage,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

impl WalletWindow {
    /// Счёт открытой сети (Bitcoin или Litecoin): ключи для сборки перевода.
    fn send_keys(&self) -> Result<Keys, String> {
        let n = self.network(self.coin).ok_or(tr!("сеть скрыта"))?;
        let Some(Ok(a)) = &n.account else {
            return Err(tr!("неожиданный ответ Keywarden").into());
        };
        let id = self.selected.as_deref().unwrap_or_default();
        let kind = chains::script(self.coin, &self.config.coin(id, self.coin.id()).script);
        Keys::new(
            a.xpub.as_deref().unwrap_or_default(),
            &a.fingerprint,
            &a.path,
            kind,
            self.config.testnet,
        )
    }

    fn server(&self, coin: Coin) -> String {
        let test = self.config.testnet;
        self.config
            .servers
            .get(&chains::server_key(coin, test))
            .cloned()
            .unwrap_or_else(|| chains::default_server(coin, test).into())
    }

    /// Перенести введённого получателя в список и освободить поля для следующего.
    fn send_add_recipient(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.send else { return };
        let to = form.to.read(cx).value().trim().to_string();
        let amount = form.amount.read(cx).value().trim().to_string();
        let parsed = send::recipient(&to, self.coin, self.config.testnet).and_then(|script| {
            let value = send::parse_amount(&amount)?;
            if value < send::dust(self.coin) {
                return Err(tr!("сумма слишком мала: сеть не передаст такой перевод").into());
            }
            Ok((value, script))
        });
        let Some(form) = &mut self.send else { return };
        match parsed {
            Ok((value, script)) => {
                form.more.push((to, value, script));
                form.all = false;
                form.error = None;
                let (to, amount) = (form.to.clone(), form.amount.clone());
                to.update(cx, |i, cx| i.set_value("", window, cx));
                amount.update(cx, |i, cx| i.set_value("", window, cx));
            }
            Err(e) => form.error = Some(e),
        }
        cx.notify();
    }

    fn frozen_key(&self) -> String {
        format!(
            "{}:{}",
            self.selected.as_deref().unwrap_or_default(),
            chains::server_key(self.coin, self.config.testnet)
        )
    }

    /// Замороженные монеты открытой сети этого кошелька.
    fn frozen_coins(&self) -> Vec<String> {
        self.config
            .frozen
            .get(&self.frozen_key())
            .cloned()
            .unwrap_or_default()
    }

    fn toggle_frozen(&mut self, id: String, cx: &mut Context<Self>) {
        let key = self.frozen_key();
        let list = self.config.frozen.entry(key.clone()).or_default();
        match list.iter().position(|c| *c == id) {
            Some(at) => {
                list.remove(at);
            }
            None => list.push(id.clone()),
        }
        if list.is_empty() {
            self.config.frozen.remove(&key);
        }
        self.config.save();
        // замороженная монета в ручном выборе остаться не может
        if let Some(form) = &mut self.send {
            form.picked.remove(&id);
        }
        cx.notify();
    }

    /// Строки выбора монет: с какого адреса монета, сколько в ней, взять и заморозить.
    fn coins_rows(
        &self,
        n: &Network,
        form: &SendForm,
        prepared: &Prepared,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let theme = cx.theme().clone();
        let coin = n.coin;
        let frozen = self.frozen_coins();
        let mut coins = prepared.utxos.clone();
        coins.sort_by_key(|c| std::cmp::Reverse(c.value));
        coins
            .into_iter()
            .enumerate()
            .map(|(ix, u)| {
                let id = send::coin_id(&u);
                let (is_frozen, is_picked) = (frozen.contains(&id), form.picked.contains(&id));
                let address = match &n.balance {
                    Balance::Ready(f) => f
                        .addresses
                        .iter()
                        .find(|a| a.chain == u.chain && a.index == u.index)
                        .map(|a| a.address.clone()),
                    _ => None,
                }
                .unwrap_or_default();
                let name = self
                    .label(coin, &address)
                    .map(str::to_string)
                    .unwrap_or_else(|| crate::shell::short(&address));
                let (pick_id, freeze_id) = (id.clone(), id);
                h_flex()
                    .id(("coin", ix))
                    .h(px(40.))
                    .flex_shrink_0()
                    .gap_3()
                    .px_4()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .when(is_frozen, |d| d.opacity(0.55))
                    .child(
                        div()
                            .w(px(64.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(if u.chain == 1 {
                                tr!("сдача")
                            } else {
                                tr!("приём")
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(self.money(u128::from(u.value), coin)),
                    )
                    .child(
                        Button::new(("coin-pick", ix))
                            .small()
                            .when(is_picked, |b| b.primary().icon(IconName::Check))
                            .when(!is_picked, |b| b.outline())
                            .label(if is_picked {
                                tr!("Взята")
                            } else {
                                tr!("Взять")
                            })
                            .disabled(is_frozen)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(form) = &mut this.send
                                    && !form.picked.remove(&pick_id)
                                {
                                    form.picked.insert(pick_id.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(("coin-freeze", ix))
                            .small()
                            .ghost()
                            .icon(if is_frozen {
                                IconName::Lock
                            } else {
                                IconName::LockOpen
                            })
                            .label(if is_frozen {
                                tr!("Разморозить")
                            } else {
                                tr!("Заморозить")
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_frozen(freeze_id.clone(), cx)
                            })),
                    )
            })
            .collect()
    }

    pub(crate) fn open_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.send.is_some() {
            return;
        }
        let to = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Адрес получателя")));
        let amount = cx.new(|cx| InputState::new(window, cx).placeholder("0.001"));
        let auth = cx.new(|cx| InputState::new(window, cx).masked(true));
        let rate = cx.new(|cx| InputState::new(window, cx).placeholder("2.5"));
        // итог под формой пересчитывается по мере ввода
        let subs = vec![
            cx.subscribe(&to, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&rate, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&amount, |this, _, ev: &InputEvent, cx| {
                if let (InputEvent::Change, Some(form)) = (ev, &mut this.send) {
                    form.all = false;
                }
                cx.notify();
            }),
            cx.subscribe_in(&auth, window, |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.send_auth(cx);
                }
            }),
        ];
        to.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.send = Some(SendForm {
            to,
            amount,
            auth,
            speed: self.config.send_speed.min(2),
            rate,
            more: vec![],
            picked: Default::default(),
            coins_open: false,
            rates_at: None,
            all: false,
            prepared: None,
            stage: Stage::Edit,
            error: None,
            _subs: subs,
        });
        self.send_prepare(cx);
        self.send_watch_rates(cx);
    }

    /// Пока форма открыта, комиссии спрашиваются заново раз в полминуты: очередь сети
    /// меняется, и вчерашняя цена байта сегодня может не пройти.
    fn send_watch_rates(&mut self, cx: &mut Context<Self>) {
        let (coin, epoch, tor) = (self.coin, self.epoch, self.tor.clone());
        self.tasks.push(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(30))
                    .await;
                let Ok(Some(server)) = this.update(cx, |this, _| {
                    (this.epoch == epoch && this.coin == coin && this.send.is_some())
                        .then(|| this.server(coin))
                }) else {
                    return;
                };
                let tor = tor.clone();
                let rates = cx
                    .background_spawn(async move { btc::rates(&*tor, &server) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if let (true, Some(form)) =
                        (this.epoch == epoch && this.coin == coin, &mut this.send)
                        && let Some(Ok(p)) = &mut form.prepared
                    {
                        p.rates = rates;
                        form.rates_at = Some(chrono::Local::now().format("%H:%M").to_string());
                        cx.notify();
                    }
                });
            }
        }));
    }

    /// Спросить у сети монеты кошелька и комиссии.
    fn send_prepare(&mut self, cx: &mut Context<Self>) {
        let Some(Network {
            balance: Balance::Ready(found),
            ..
        }) = self.network(self.coin)
        else {
            return;
        };
        let (found, server, tor, epoch) = (
            found.clone(),
            self.server(self.coin),
            self.tor.clone(),
            self.epoch,
        );
        let keys = self.send_keys();
        self.tasks.push(cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_spawn(async move { btc::prepare(&*tor, &server, &keys?, &found) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let (true, Some(form)) = (this.epoch == epoch, &mut this.send) {
                    form.prepared = Some(prepared);
                    form.rates_at = Some(chrono::Local::now().format("%H:%M").to_string());
                    cx.notify();
                }
            });
        }));
    }

    /// Что получится из введённого: план перевода или причина, по которой его нет.
    fn send_plan(
        &self,
        form: &SendForm,
        cx: &App,
    ) -> Option<Result<(Plan, bitcoin::ScriptBuf), String>> {
        let Some(Ok(prepared)) = &form.prepared else {
            return None;
        };
        let to = form.to.read(cx).value().trim().to_string();
        let amount = form.amount.read(cx).value().trim().to_string();
        // поля пусты, а получатели уже добавлены: перевод только им
        let listed_only = to.is_empty() && amount.is_empty() && !form.all && !form.more.is_empty();
        if !listed_only && (to.is_empty() || (amount.is_empty() && !form.all)) {
            return None;
        }
        Some((|| {
            let keys = self.send_keys()?;
            let mut extra: Vec<(bitcoin::ScriptBuf, u64)> = form
                .more
                .iter()
                .map(|(_, value, script)| (script.clone(), *value))
                .collect();
            let (to, amount) = match extra.pop().filter(|_| listed_only) {
                Some((script, value)) => (script, Some(value)),
                None => {
                    extra = form
                        .more
                        .iter()
                        .map(|(_, value, script)| (script.clone(), *value))
                        .collect();
                    let to = send::recipient(&to, self.coin, self.config.testnet)?;
                    let amount = if form.all {
                        None
                    } else {
                        Some(send::parse_amount(&amount)?)
                    };
                    (to, amount)
                }
            };
            let change = keys.script(1, prepared.change_index)?;
            let rate = match prepared.rates.get(form.speed) {
                Some(rate) => *rate,
                None => send::own_rate(form.rate.read(cx).value().as_ref(), prepared.rates[2])?,
            };
            let plan = send::plan_many(
                &send::spendable(&prepared.utxos, &self.frozen_coins(), &form.picked),
                keys.kind,
                &to,
                &extra,
                &change,
                amount,
                rate,
                send::dust(self.coin),
            )?;
            Ok((plan, to))
        })())
    }

    fn send_submit(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.send else { return };
        if !matches!(form.stage, Stage::Edit) {
            return;
        }
        let planned = self.send_plan(form, cx);
        let (plan, to) = match planned {
            Some(Ok(p)) => p,
            Some(Err(e)) => return self.send_fail(e, cx),
            None => return self.send_fail(tr!("Укажите адрес и сумму").into(), cx),
        };
        let (Ok(keys), Some(Ok(prepared))) = (
            self.send_keys(),
            self.send.as_ref().and_then(|f| f.prepared.clone()),
        ) else {
            return;
        };
        let (server, tor, epoch) = (self.server(self.coin), self.tor.clone(), self.epoch);
        self.send_stage(Stage::Busy(tr!("Собираю перевод").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let built = cx
                .background_spawn(async move {
                    let previous = btc::previous(&*tor, &server, &plan)?;
                    send::build(&plan, &keys, to, prepared.change_index, &previous)
                        .map(|p| p.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match built {
                    Ok(psbt) => this.send_sign(psbt, cx),
                    Err(e) => this.send_fail(e, cx),
                }
            });
        }));
    }

    /// Обмен: перевод суммы на адрес хранилища с пометкой, что и куда вернуть. Идёт тем же
    /// путём, что и обычный перевод: Keywarden разбирает пометку и показывает обмен.
    pub(crate) fn send_swap(
        &mut self,
        inbound: String,
        amount: u64,
        memo: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let coin = self.coin;
        self.open_send(window, cx);
        let Some(form) = &self.send else { return };
        if !matches!(form.stage, Stage::Edit) {
            return;
        }
        let Some(Ok(prepared)) = form.prepared.clone() else {
            self.section = 2;
            return self.send_fail(
                tr!("Монеты кошелька ещё не посчитаны: повторите обмен через несколько секунд")
                    .into(),
                cx,
            );
        };
        let planned = (|| {
            let keys = self.send_keys()?;
            // адрес хранилища пришёл от сервера: он должен быть хотя бы адресом этой сети
            let to = send::recipient(&inbound, coin, false)?;
            let change = keys.script(1, prepared.change_index)?;
            let plan = send::plan_many(
                &send::spendable(&prepared.utxos, &self.frozen_coins(), &Default::default()),
                keys.kind,
                &to,
                &[send::memo_output(&memo)?],
                &change,
                Some(amount),
                // обмен ограничен по времени: комиссия следующего блока
                prepared.rates[2],
                send::dust(coin),
            )?;
            Ok::<_, String>((keys, plan, to))
        })();
        self.section = 2;
        let (keys, plan, to) = match planned {
            Ok(p) => p,
            Err(e) => return self.send_fail(e, cx),
        };
        let (server, tor, epoch) = (self.server(coin), self.tor.clone(), self.epoch);
        self.send_stage(Stage::Busy(tr!("Собираю обмен").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let built = cx
                .background_spawn(async move {
                    let previous = btc::previous(&*tor, &server, &plan)?;
                    send::build(&plan, &keys, to, prepared.change_index, &previous)
                        .map(|p| p.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match built {
                    Ok(psbt) => this.send_sign(psbt, cx),
                    Err(e) => this.send_fail(e, cx),
                }
            });
        }));
    }

    /// Заменить застрявший перевод: с комиссией следующего блока (`cancel`: вернуть монеты
    /// себе). Замену показывает и подписывает Keywarden, как обычный перевод.
    pub(crate) fn send_replace(
        &mut self,
        txid: String,
        cancel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let coin = self.coin;
        let addresses: Vec<(u32, u32)> = match self.network(coin).map(|n| &n.balance) {
            Some(Balance::Ready(f)) => f.addresses.iter().map(|a| (a.chain, a.index)).collect(),
            _ => return,
        };
        self.section = 2;
        self.open_send(window, cx);
        let Ok(keys) = self.send_keys() else { return };
        if !matches!(self.send.as_ref().map(|f| &f.stage), Some(Stage::Edit)) {
            return;
        }
        let (server, tor, epoch) = (self.server(coin), self.tor.clone(), self.epoch);
        self.send_stage(Stage::Busy(tr!("Собираю замену перевода").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let built = cx
                .background_spawn(async move {
                    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
                    let id: bitcoin::Txid = txid.parse().map_err(|_| bad())?;
                    let stuck = btc::transactions(&*tor, &server, vec![id])?
                        .remove(&id)
                        .filter(|t| t.compute_txid() == id)
                        .ok_or_else(bad)?;
                    let previous = btc::transactions(
                        &*tor,
                        &server,
                        stuck.input.iter().map(|i| i.previous_output.txid).collect(),
                    )?;
                    let mut places = std::collections::HashMap::new();
                    for (chain, index) in addresses {
                        places.insert(keys.script(chain, index)?.to_bytes(), (chain, index));
                    }
                    // отмена возвращает монеты туда, откуда они взяты: новых связей не появляется
                    let home = match (cancel, stuck.input.first()) {
                        (true, Some(i)) => previous
                            .get(&i.previous_output.txid)
                            .and_then(|p| p.output.get(i.previous_output.vout as usize))
                            .map(|o| o.script_pubkey.clone()),
                        _ => None,
                    };
                    if cancel && home.is_none() {
                        return Err(bad());
                    }
                    let rate = btc::rates(&*tor, &server)[2];
                    let (plan, to, change_index) = send::replacement(
                        &stuck,
                        &previous,
                        &places,
                        rate,
                        home,
                        send::dust(coin),
                    )?;
                    send::build(&plan, &keys, to, change_index, &previous).map(|p| p.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match built {
                    Ok(psbt) => this.send_sign(psbt, cx),
                    Err(e) => this.send_fail(e, cx),
                }
            });
        }));
    }

    /// Попросить Keywarden подписать: он покажет своё окно с получателем, суммой и комиссией.
    fn send_sign(&mut self, psbt: String, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        self.send_stage(
            Stage::Busy(tr!("Подтвердите перевод в окне Keywarden").into()),
            cx,
        );
        let req = Request::WalletSign {
            id,
            coin: self.coin.id().into(),
            network: if self.config.testnet {
                "testnet"
            } else {
                "bitcoin"
            }
            .into(),
            psbt: psbt.clone(),
        };
        self.tasks
            .push(client::call(cx, req, move |this, res, cx| match res {
                Ok(Response::WalletSigned { psbt }) => this.send_broadcast(psbt, cx),
                Ok(_) => this.send_fail(tr!("неожиданный ответ Keywarden").into(), cx),
                // сначала PIN или мастер-пароль: собранный перевод ждёт
                Err(CallError::NeedsAuth(_)) => this.send_stage(Stage::NeedAuth(psbt.clone()), cx),
                Err(e) => this.send_fail(e.message(), cx),
            }));
    }

    pub(crate) fn send_auth(&mut self, cx: &mut Context<Self>) {
        let pin_set = self.prefs.as_ref().is_some_and(|p| p.pin_set);
        let Some(form) = &mut self.send else { return };
        let Stage::NeedAuth(psbt) = &form.stage else {
            return;
        };
        let text = form.auth.read(cx).value().to_string();
        if text.is_empty() {
            return;
        }
        let psbt = psbt.clone();
        let secret = Secret::new(text);
        // PIN, если он задан; иначе мастер-пароль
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
                Ok(_) => this.send_sign(psbt.clone(), cx),
                Err(e) => {
                    if let Some(form) = &mut this.send {
                        form.error = Some(e.message());
                    }
                    cx.notify();
                }
            }));
    }

    fn send_broadcast(&mut self, psbt: String, cx: &mut Context<Self>) {
        let Ok(keys) = self.send_keys() else { return };
        let (server, tor) = (self.server(self.coin), self.tor.clone());
        self.send_stage(Stage::Busy(tr!("Отправляю в сеть").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let sent = cx
                .background_spawn(async move {
                    let psbt = psbt
                        .parse()
                        .map_err(|_| tr!("неожиданный ответ Keywarden").to_string())?;
                    let tx = send::finalize(psbt, keys.kind)?;
                    btc::broadcast(&*tor, &server, &tx).map(|id| id.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| match sent {
                Ok(id) => {
                    this.send_stage(Stage::Done(id), cx);
                    this.flash(tr!("Перевод отправлен"), cx);
                    this.fetch(this.coin, true, cx);
                }
                Err(e) => this.send_fail(e, cx),
            });
        }));
    }

    fn send_stage(&mut self, stage: Stage, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.send {
            form.stage = stage;
            form.error = None;
        }
        cx.notify();
    }

    fn send_fail(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.send {
            form.stage = Stage::Edit;
            form.error = Some(error);
        }
        cx.notify();
    }

    pub(crate) fn send_panel(&self, n: &Network, cx: &mut Context<Self>) -> Div {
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
        let Some(form) = &self.send else {
            return panel.child(note(tr!("Готовлю форму").into()));
        };
        if !matches!(n.balance, Balance::Ready(_)) {
            return panel.child(note(
                tr!("Сначала дождитесь баланса: по нему видно, что можно потратить").into(),
            ));
        }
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
                            Button::new("send-copy-id")
                                .outline()
                                .icon(IconName::Copy)
                                .label(tr!("Скопировать номер"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    this.flash(tr!("Номер перевода скопирован"), cx);
                                })),
                        )
                        .child(
                            Button::new("send-again")
                                .primary()
                                .label(tr!("Новый перевод"))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.send = None;
                                    this.open_send(w, cx);
                                })),
                        ),
                );
        }
        let prepared = match &form.prepared {
            None => {
                return panel.child(ui::loading(
                    tr!("Спрашиваю сеть о монетах и комиссиях"),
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
                            Button::new("send-retry")
                                .outline()
                                .icon(IconName::RefreshCw)
                                .label(tr!("Повторить"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(form) = &mut this.send {
                                        form.prepared = None;
                                    }
                                    this.send_prepare(cx);
                                    cx.notify();
                                })),
                        ),
                );
            }
            Some(Ok(p)) => p,
        };
        let planned = self.send_plan(form, cx);
        let busy = matches!(form.stage, Stage::Busy(_) | Stage::NeedAuth(_));
        // на кнопках настоящая цена байта сейчас: она обновляется, пока форма открыта
        let speeds = [tr!("За сутки"), tr!("За час"), tr!("Следующий блок")];
        let mut speed_items: Vec<_> = speeds
            .iter()
            .zip(prepared.rates)
            .map(|(name, rate)| (None, format!("{name} · {rate:.1}")))
            .collect();
        speed_items.push((None, tr!("Своя").to_string()));
        let others = |plan: &Plan| plan.extra.iter().map(|(_, value)| value).sum::<u64>();
        let summary = match &planned {
            Some(Ok((plan, _))) => Some(format!(
                "{} · {} · {}",
                tr!(
                    "получателю {amount}",
                    amount = chains::amount(u128::from(plan.amount + others(plan)), n.coin, test)
                ),
                tr!(
                    "комиссия {fee}",
                    fee = chains::amount(u128::from(plan.fee), n.coin, test)
                ),
                tr!(
                    "всего {total}",
                    total = chains::amount(
                        u128::from(plan.amount + others(plan) + plan.fee),
                        n.coin,
                        test
                    )
                ),
            )),
            _ => None,
        };
        let frozen = self.frozen_coins().len();
        let coins_label = match (form.picked.len(), frozen) {
            (0, 0) => tr!("Выбирает кошелёк · всего {n}", n = prepared.utxos.len()),
            (0, f) => tr!(
                "Выбирает кошелёк · всего {n}, заморожено {f}",
                n = prepared.utxos.len(),
                f = f
            ),
            (p, _) => tr!("Выбрано вручную: {n}", n = p),
        };
        // трата с нескольких адресов связывает их в блокчейне навсегда
        let link_note = match &planned {
            Some(Ok((plan, _))) if send::linked(&plan.inputs) > 1 => Some(tr!(
                "перевод свяжет адресов: {n}",
                n = send::linked(&plan.inputs)
            )),
            _ => None,
        };
        let trouble = form.error.clone().or(match &planned {
            Some(Err(e)) => Some(e.clone()),
            _ => None,
        });
        let panel = panel
            .child(ui::row(tr!("Кому"), Input::new(&form.to), &theme))
            .children(self.contacts_row(n.coin, &form.to, cx))
            .child(ui::row(
                tr!("Сумма"),
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&form.amount)))
                    .child(
                        Button::new("send-all")
                            .when(form.all, |b| b.primary())
                            .when(!form.all, |b| b.outline())
                            .label(tr!("Всё"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(form) = &mut this.send {
                                    form.all = !form.all;
                                }
                                cx.notify();
                            })),
                    ),
                &theme,
            ))
            .children(form.more.iter().enumerate().map(|(ix, (to, value, _))| {
                h_flex()
                    .id(("send-more", ix))
                    .h(px(40.))
                    .flex_shrink_0()
                    .gap_3()
                    .px_4()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .child(
                        div()
                            .w(px(180.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr!("получатель {n}", n = ix + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(crate::shell::short(to)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(chains::amount(u128::from(*value), n.coin, test)),
                    )
                    .child(
                        Button::new(("send-more-drop", ix))
                            .ghost()
                            .small()
                            .icon(IconName::Close)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(form) = &mut this.send
                                    && ix < form.more.len()
                                {
                                    form.more.remove(ix);
                                }
                                cx.notify();
                            })),
                    )
            }))
            .child(
                h_flex()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .child(
                        Button::new("send-more-add")
                            .ghost()
                            .small()
                            .icon(IconName::Plus)
                            .label(tr!("Ещё получатель этим же переводом"))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, w, cx| this.send_add_recipient(w, cx))),
                    ),
            )
            .child(ui::row(
                tr!("Скорость"),
                h_flex()
                    .gap_3()
                    .child(hug(ui::segmented(
                        "send-speed",
                        speed_items,
                        form.speed,
                        cx,
                        |this, ix, _, cx| {
                            if let Some(form) = &mut this.send {
                                form.speed = ix;
                            }
                            cx.notify();
                        },
                    )))
                    .when(form.speed == 3, |d| {
                        d.child(div().w(px(90.)).child(Input::new(&form.rate)))
                    })
                    .child(div().text_xs().text_color(theme.muted_foreground).child(
                        match &form.rates_at {
                            Some(at) => {
                                tr!("сат за байт, обновлено в {time}", time = at)
                            }
                            None => tr!("сат за байт").to_string(),
                        },
                    )),
                &theme,
            ))
            .child(ui::row(
                tr!("Монеты"),
                h_flex()
                    .gap_3()
                    .child(
                        Button::new("send-coins")
                            .outline()
                            .icon(if form.coins_open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .label(coins_label)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(form) = &mut this.send {
                                    form.coins_open = !form.coins_open;
                                }
                                cx.notify();
                            })),
                    )
                    .when(!form.picked.is_empty(), |d| {
                        d.child(
                            Button::new("send-coins-auto")
                                .ghost()
                                .small()
                                .label(tr!("Вернуть выбор кошельку"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(form) = &mut this.send {
                                        form.picked.clear();
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .when_some(link_note, |d, text| {
                        d.child(div().text_xs().text_color(theme.warning).child(text))
                    }),
                &theme,
            ))
            .when(form.coins_open, |p| {
                p.children(self.coins_rows(n, form, prepared, cx))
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
                            Button::new("send-auth")
                                .primary()
                                .label(tr!("Подтвердить"))
                                .on_click(cx.listener(|this, _, _, cx| this.send_auth(cx))),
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
                    Button::new("send-submit")
                        .primary()
                        .icon(IconName::ExternalLink)
                        .label(tr!("Отправить"))
                        .loading(matches!(form.stage, Stage::Busy(_)))
                        .disabled(busy || !matches!(planned, Some(Ok(_))))
                        .on_click(cx.listener(|this, _, _, cx| this.send_submit(cx))),
                ),
        )
    }
}
