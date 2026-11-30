//! Вкладка «Обмен»: поменять монету сети на монету другой сети через THORChain. Получатель
//! обмена это свой же адрес в другой сети; перевод показывает и подписывает Keywarden.

use crate::chains;
use crate::sendui::Stage;
use crate::shell::{hug, short};
use crate::swap::{self, Quote};
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex};
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;

/// Оценка обмена и то, для чего её спрашивали: сумма (в единицах 10^-8), куда и адрес.
type Asked = (u64, Coin, String, Quote);

pub(crate) struct SwapForm {
    /// что получить
    to: Coin,
    amount: Entity<InputState>,
    quote: Option<Result<Asked, String>>,
    busy: bool,
    _subs: Vec<Subscription>,
}

impl WalletWindow {
    /// Номер вкладки «Обмен»: пока только у сетей, где перевод с пометкой уже умеет
    /// показать Keywarden (Bitcoin, Litecoin, Dogecoin).
    pub(crate) fn swap_tab(coin: Coin) -> Option<usize> {
        (chains::many_addresses(coin) || Self::dex_router(coin).is_some())
            .then(|| Self::sign_tab(coin) + 1)
    }

    /// Сети, на которые можно поменять: все показанные, кроме открытой.
    fn swap_targets(&self) -> Vec<Coin> {
        Coin::ALL
            .into_iter()
            .filter(|c| *c != self.coin && self.visible(*c))
            .collect()
    }

    pub(crate) fn open_swap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if Self::dex_router(self.coin).is_some() {
            // у этих сетей на вкладке два обмена: внутри сети и в другую сеть
            self.open_dex(window, cx);
        } else {
            // монеты для перевода нужны заранее: форма отправки готовит их в фоне
            self.open_send(window, cx);
        }
        if self.swap.is_some() {
            return;
        }
        let Some(to) = self.swap_targets().first().copied() else {
            return;
        };
        let amount = cx.new(|cx| InputState::new(window, cx).placeholder("0.01"));
        let subs = vec![cx.subscribe(&amount, |this, _, ev: &InputEvent, cx| {
            match ev {
                // оценка была для другой суммы
                InputEvent::Change => {
                    if let Some(form) = &mut this.swap {
                        form.quote = None;
                    }
                }
                InputEvent::PressEnter { .. } => this.swap_quote(cx),
                _ => {}
            }
            cx.notify();
        })];
        amount.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.swap = Some(SwapForm {
            to,
            amount,
            quote: None,
            busy: false,
            _subs: subs,
        });
        cx.notify();
    }

    /// Свой адрес в сети, монету которой получаем.
    fn swap_dest(&self, to: Coin) -> Option<String> {
        self.network(to).and_then(|n| self.receive(n))
    }

    fn swap_quote(&mut self, cx: &mut Context<Self>) {
        let from = self.coin;
        let Some(form) = &self.swap else { return };
        let to = form.to;
        let amount = match crate::send::parse_amount(form.amount.read(cx).value().trim()) {
            Ok(a) => a,
            Err(e) => return self.swap_error(e, cx),
        };
        let Some(dest) = self.swap_dest(to) else {
            return self.swap_error(
                tr!(
                    "Адрес в сети {network} ещё не известен: откройте её и дождитесь баланса",
                    network = to.label()
                ),
                cx,
            );
        };
        if let Some(form) = &mut self.swap {
            form.busy = true;
            form.quote = None;
        }
        let (tor, epoch) = (self.tor.clone(), self.epoch);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let asked = dest.clone();
            let quote = cx
                .background_spawn(async move { swap::quote(&*tor, from, to, amount, &asked) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let (true, Some(form)) =
                    (this.epoch == epoch && this.coin == from, &mut this.swap)
                {
                    form.busy = false;
                    form.quote = Some(quote.and_then(|q| {
                        if amount < q.min_in {
                            return Err(tr!(
                                "Слишком мало: комиссии съедят всё. Нужно не меньше {amount}",
                                amount = format!(
                                    "{} {}",
                                    keywarden_core::evm::units_text(u128::from(q.min_in), 8),
                                    chains::symbol(from)
                                )
                            ));
                        }
                        Ok((amount, to, dest, q))
                    }));
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn swap_error(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.swap {
            form.busy = false;
            form.quote = Some(Err(error));
        }
        cx.notify();
    }

    fn swap_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Some(Ok((amount, to, dest, q)))) = self.swap.as_ref().map(|f| f.quote.clone())
        else {
            return;
        };
        // адрес хранилища меняется: по старой оценке отправлять нельзя
        if chrono::Utc::now().timestamp() >= q.expiry {
            return self.swap_error(tr!("Оценка устарела: спросите курс заново").into(), cx);
        }
        let memo = swap::memo(to, &dest, &q);
        if matches!(self.coin, Coin::Eth | Coin::Bnb) {
            return self.evm_swap(q, amount, memo, cx);
        }
        self.send_swap(q.inbound, amount, memo.text(), window, cx);
    }

    /// Обмен из Ethereum и BNB: монета сети уходит вызовом роутера THORChain. Дальше всё
    /// идёт на вкладке «Отправить», как у обычного перевода.
    fn evm_swap(
        &mut self,
        q: Quote,
        amount: u64,
        memo: keywarden_core::swap::Memo,
        cx: &mut Context<Self>,
    ) {
        use keywarden_core::evm;
        let coin = self.coin;
        let Some(form) = &self.evm else { return };
        if !matches!(form.stage(), Stage::Edit) {
            return;
        }
        let (from, chain_id) = (form.from.clone(), self.evm_chain());
        self.section = 2;
        let built = (|| {
            let router = keywarden_core::swap::evm_router(chain_id)
                .ok_or_else(|| tr!("такую пару здесь не поменять").to_string())?;
            // сервер называет роутер сам: по устаревшему обмен бы не состоялся
            let named = q.router.as_deref().and_then(|r| evm::parse_address(r).ok());
            if named != Some(router) {
                return Err(tr!("Контракт обмена в сети сменился: обновите Keywarden").into());
            }
            // THORChain считает в единицах 10^-8, сеть в 10^-18
            let value = u128::from(amount) * 10u128.pow(10);
            let deposit = keywarden_core::swap::Deposit {
                vault: evm::parse_address(&q.inbound)?,
                amount: value,
                memo,
                expiry: chrono::Utc::now().timestamp().max(0) as u64 + 900,
            };
            Ok::<_, String>(evm::Tx {
                nonce: 0,
                gas_price: 0,
                gas: 0,
                to: router,
                value,
                data: deposit.data(),
                chain_id,
            })
        })();
        let tx = match built {
            Ok(tx) => tx,
            Err(e) => return self.evm_fail(e, cx),
        };
        let (server, tor, epoch) = (self.evm_server(), self.tor.clone(), self.epoch);
        self.evm_stage(Stage::Busy(tr!("Собираю обмен").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let built = cx
                .background_spawn(
                    async move { crate::dex::finish(&*tor, &server, &from, tx) },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch || this.coin != coin {
                    return;
                }
                match built {
                    Ok(tx) => this.evm_sign(tx, cx),
                    Err(e) => this.evm_fail(e, cx),
                }
            });
        }));
    }

    /// Переключатель вкладки у сетей с DEX: менять внутри сети или в другую сеть.
    pub(crate) fn swap_mode_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = cx.theme().clone();
        Self::dex_router(self.coin)?;
        Some(ui::row(
            tr!("Как менять"),
            hug(ui::segmented(
                "swap-mode",
                vec![
                    (None, tr!("Внутри сети").to_string()),
                    (None, tr!("В другую сеть").to_string()),
                ],
                usize::from(self.swap_cross),
                cx,
                |this, ix, _, cx| {
                    this.swap_cross = ix == 1;
                    cx.notify();
                },
            )),
            &theme,
        ))
    }

    pub(crate) fn swap_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let from = self.coin;
        let panel = ui::panel(&theme).child(ui::section(
            tr!("Обмен"),
            tr!("Через THORChain: без регистрации, монеты приходят на ваш же адрес в другой сети. Перевод показывает и подписывает Keywarden"),
            &theme,
        ));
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
        let panel = panel.children(self.swap_mode_row(cx));
        if self.config.testnet {
            return panel.child(note(
                tr!("Обмен работает только в Mainnet: в Testnet менять нечего").into(),
                theme.muted_foreground,
            ));
        }
        let Some(form) = &self.swap else {
            return panel;
        };
        let targets = self.swap_targets();
        let at = targets.iter().position(|c| *c == form.to).unwrap_or(0);
        let picks = targets.clone();
        let mono = |text: String| {
            div()
                .text_sm()
                .font_family(theme.mono_font_family.clone())
                .child(text)
        };
        let panel = panel
            .child(ui::row(
                tr!("Получить"),
                hug(ui::segmented(
                    "swap-to",
                    targets
                        .iter()
                        .map(|c| (None, chains::symbol(*c).to_string()))
                        .collect(),
                    at,
                    cx,
                    move |this, ix, _, cx| {
                        if let Some(form) = &mut this.swap {
                            form.to = picks[ix];
                            form.quote = None;
                        }
                        cx.notify();
                    },
                )),
                &theme,
            ))
            .child(ui::row(
                tr!("Отдать"),
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&form.amount)))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(chains::symbol(from)),
                    ),
                &theme,
            ));
        let ready = matches!(form.quote, Some(Ok(_)));
        let panel = match &form.quote {
            Some(Ok((_, to, dest, q))) => {
                let get = |units: u64| {
                    format!(
                        "{} {}",
                        keywarden_core::evm::units_text(u128::from(units), 8),
                        chains::symbol(*to)
                    )
                };
                let floor = swap::memo(*to, dest, q).limit;
                panel
                    .child(ui::row(
                        tr!("Получите около"),
                        mono(get(q.expected)),
                        &theme,
                    ))
                    .child(ui::row(
                        tr!("Не меньше"),
                        h_flex().gap_3().child(mono(get(floor))).child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(tr!(
                                    "если курс упадёт ниже, обмен не состоится и монеты вернутся"
                                )),
                        ),
                        &theme,
                    ))
                    .child(ui::row(
                        tr!("На ваш адрес"),
                        mono(format!("{} · {}", to.label(), short(dest))),
                        &theme,
                    ))
                    .child(ui::row(
                        tr!("Комиссия и время"),
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(tr!(
                                "{percent}% от суммы уже учтены в оценке · около {minutes} мин",
                                percent = format!("{:.2}", q.fee_bps as f64 / 100.0),
                                minutes = q.seconds.div_ceil(60).max(1)
                            )),
                        &theme,
                    ))
            }
            Some(Err(e)) => panel.child(note(e.clone(), theme.danger)),
            None => panel,
        };
        panel.child(
            ui::footer(&theme)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(tr!(
                            "Адрес хранилища сообщает сервер обмена. Начните с небольшой суммы"
                        )),
                )
                .child(
                    Button::new("swap-quote")
                        .outline()
                        .icon(IconName::RefreshCw)
                        .label(tr!("Узнать курс"))
                        .loading(form.busy)
                        .disabled(form.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.swap_quote(cx))),
                )
                .child(
                    Button::new("swap-go")
                        .primary()
                        .icon(IconName::ArrowLeftRight)
                        .label(tr!("Обменять"))
                        .disabled(!ready || form.busy)
                        .on_click(cx.listener(|this, _, w, cx| this.swap_go(w, cx))),
                ),
        )
    }
}
