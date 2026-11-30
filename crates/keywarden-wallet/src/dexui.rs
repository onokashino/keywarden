//! Вкладка «Обмен» у сетей с роутером DEX: монета сети и токены меняются внутри той же
//! сети, результат приходит на свой же адрес. Курс даёт сам контракт; что подписать,
//! показывает Keywarden.

use crate::chains;
use crate::dex::{self, Quote};
use crate::sendui::Stage;
use crate::shell::hug;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex};
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::dex::Router;
use keywarden_core::evm::{self, Token};
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;

/// Оценка и то, для чего её спрашивали: что отдать и что получить (0 это монета сети).
type Asked = (usize, usize, Quote);

pub(crate) struct DexForm {
    /// 0: монета сети, дальше токены по порядку из `dex_tokens`
    give: usize,
    get: usize,
    amount: Entity<InputState>,
    quote: Option<Result<Asked, String>>,
    busy: bool,
    _subs: Vec<Subscription>,
}

impl WalletWindow {
    /// Роутер обмена этой сети, если Keywarden умеет читать его вызовы.
    pub(crate) fn dex_router(coin: Coin) -> Option<Router> {
        matches!(coin, Coin::Eth | Coin::Bnb)
            .then(|| keywarden_core::dex::router_of(evm::chain_id(coin == Coin::Bnb, false)))
            .flatten()
    }

    /// Токены, которые можно менять: известные и добавленные человеком.
    fn dex_tokens(&self) -> Vec<Token> {
        crate::tokens::evm_list(self.evm_chain(), &self.saved_tokens())
    }

    /// Название и число знаков: 0 это монета сети.
    fn dex_asset(&self, at: usize) -> (String, u32, Option<[u8; 20]>) {
        match at.checked_sub(1).and_then(|i| self.dex_tokens().get(i).copied()) {
            Some(t) => (
                t.symbol.to_string(),
                t.decimals,
                evm::parse_address(t.contract).ok(),
            ),
            None => (chains::symbol(self.coin).to_string(), 18, None),
        }
    }

    pub(crate) fn open_dex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // подпись и отправка идут через форму перевода: она знает адрес и его номер
        self.open_evm(window, cx);
        if self.dex.is_some() {
            return;
        }
        let amount = cx.new(|cx| InputState::new(window, cx).placeholder("0.01"));
        let subs = vec![cx.subscribe(&amount, |this, _, ev: &InputEvent, cx| {
            match ev {
                // оценка была для другой суммы
                InputEvent::Change => {
                    if let Some(form) = &mut this.dex {
                        form.quote = None;
                    }
                }
                InputEvent::PressEnter { .. } => this.dex_quote(cx),
                _ => {}
            }
            cx.notify();
        })];
        amount.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.dex = Some(DexForm {
            give: 0,
            get: 1,
            amount,
            quote: None,
            busy: false,
            _subs: subs,
        });
        cx.notify();
    }

    fn dex_error(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.dex {
            form.busy = false;
            form.quote = Some(Err(error));
        }
        cx.notify();
    }

    fn dex_quote(&mut self, cx: &mut Context<Self>) {
        let coin = self.coin;
        let (Some(form), Some(r), Some(evm_form)) =
            (&self.dex, Self::dex_router(coin), &self.evm)
        else {
            return;
        };
        let (give, get) = (form.give, form.get);
        let (_, decimals, give_token) = self.dex_asset(give);
        let (_, _, get_token) = self.dex_asset(get);
        let text = form.amount.read(cx).value().trim().replace(',', ".");
        let amount = match evm::parse_units(&text, decimals) {
            Ok(a) if a > 0 => a,
            Ok(_) => return self.dex_error(tr!("Укажите сумму больше нуля").into(), cx),
            Err(e) => return self.dex_error(e, cx),
        };
        let (from, server, tor, epoch) = (
            evm_form.from.clone(),
            self.evm_server(),
            self.tor.clone(),
            self.epoch,
        );
        if let Some(form) = &mut self.dex {
            form.busy = true;
            form.quote = None;
        }
        self.tasks.push(cx.spawn(async move |this, cx| {
            let quote = cx
                .background_spawn(async move {
                    dex::quote(
                        &*tor,
                        &server,
                        &r,
                        &from,
                        (give_token, get_token),
                        amount,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let (true, Some(form)) = (this.epoch == epoch && this.coin == coin, &mut this.dex)
                {
                    form.busy = false;
                    form.quote = Some(quote.map(|q| (give, get, q)));
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// Собрать по оценке разрешение или сам обмен и отдать на подпись Keywarden. Дальше
    /// всё идёт на вкладке «Отправить»: там же видно, что происходит.
    fn dex_go(&mut self, cx: &mut Context<Self>) {
        let coin = self.coin;
        let (Some(form), Some(r), Some(evm_form)) =
            (&mut self.dex, Self::dex_router(coin), &self.evm)
        else {
            return;
        };
        let Some(Ok((_, _, q))) = form.quote.take() else {
            return;
        };
        if !matches!(evm_form.stage(), Stage::Edit) {
            return;
        }
        let from = evm_form.from.clone();
        self.section = 2;
        if q.amount_in > q.have {
            return self.evm_fail(tr!("Для обмена столько на адресе нет").into(), cx);
        }
        let owner = match evm::parse_address(&from) {
            Ok(a) => a,
            Err(e) => return self.evm_fail(e, cx),
        };
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let tx = dex::call(&r, &q, owner, self.evm_chain(), now);
        let (server, tor, epoch) = (self.evm_server(), self.tor.clone(), self.epoch);
        self.evm_stage(Stage::Busy(tr!("Собираю обмен").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let built = cx
                .background_spawn(async move { dex::finish(&*tor, &server, &from, tx) })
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

    pub(crate) fn dex_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let name = Self::dex_router(self.coin).map_or("", |r| r.name);
        let panel = ui::panel(&theme).child(ui::section(
            tr!("Обмен"),
            crate::tokens::intern(&tr!(
                "Через {name}: монета и токены меняются внутри сети и приходят на ваш же адрес. Обмен показывает и подписывает Keywarden",
                name = name
            )),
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
        let Some(form) = &self.dex else {
            return panel;
        };
        let assets: Vec<(Option<IconName>, String)> = (0..=self.dex_tokens().len())
            .map(|at| (None, self.dex_asset(at).0))
            .collect();
        // выбрали с обеих сторон одно и то же: другая сторона уступает
        let pick = |giving: bool| {
            move |this: &mut Self, ix: usize, _: &mut Window, cx: &mut Context<Self>| {
                if let Some(form) = &mut this.dex {
                    let (mine, other) = if giving {
                        (&mut form.give, &mut form.get)
                    } else {
                        (&mut form.get, &mut form.give)
                    };
                    *mine = ix;
                    if *other == ix {
                        *other = usize::from(ix == 0);
                    }
                    form.quote = None;
                }
                cx.notify();
            }
        };
        let mono = |text: String| {
            div()
                .text_sm()
                .font_family(theme.mono_font_family.clone())
                .child(text)
        };
        let panel = panel
            .child(ui::row(
                tr!("Отдать"),
                h_flex()
                    .gap_2()
                    .child(hug(ui::segmented(
                        "dex-give",
                        assets.clone(),
                        form.give,
                        cx,
                        pick(true),
                    )))
                    .child(div().flex_1().min_w_0().child(Input::new(&form.amount))),
                &theme,
            ))
            .child(ui::row(
                tr!("Получить"),
                hug(ui::segmented("dex-get", assets, form.get, cx, pick(false))),
                &theme,
            ));
        let quoted = form.quote.as_ref().and_then(|q| q.as_ref().ok());
        let approve = quoted.is_some_and(|(_, _, q)| !q.allowed);
        // на адресе меньше, чем просят отдать: курс показываем, обменять не даём
        let short = quoted.is_some_and(|(_, _, q)| q.amount_in > q.have);
        let panel = match &form.quote {
            Some(Ok((give, get, q))) => {
                let (give_name, give_decimals, _) = self.dex_asset(*give);
                let (get_name, get_decimals, _) = self.dex_asset(*get);
                let got =
                    |units: u128| format!("{} {get_name}", evm::units_text(units, get_decimals));
                let panel = panel
                    .child(ui::row(tr!("Получите около"), mono(got(q.out)), &theme))
                    .child(ui::row(
                        tr!("Не меньше"),
                        h_flex().gap_3().child(mono(got(dex::floor(q.out)))).child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(tr!(
                                    "если курс упадёт ниже, обмен не состоится: уйдёт только комиссия сети"
                                )),
                        ),
                        &theme,
                    ));
                if short {
                    panel.child(note(
                        tr!("Для обмена столько на адресе нет").into(),
                        theme.danger,
                    ))
                } else if q.allowed {
                    panel
                } else {
                    panel.child(note(
                        tr!(
                            "Сначала разрешение: контракт обмена сможет потратить не больше {amount}. Это отдельная транзакция с комиссией сети. Когда она попадёт в блок, спросите курс заново и обменяйте",
                            amount = format!(
                                "{} {give_name}",
                                evm::units_text(q.amount_in, give_decimals)
                            )
                        ),
                        theme.muted_foreground,
                    ))
                }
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
                        .child(tr!("Курс даёт сам контракт обмена. Начните с небольшой суммы")),
                )
                .child(
                    Button::new("dex-quote")
                        .outline()
                        .icon(IconName::RefreshCw)
                        .label(tr!("Узнать курс"))
                        .loading(form.busy)
                        .disabled(form.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.dex_quote(cx))),
                )
                .child(
                    Button::new("dex-go")
                        .primary()
                        .icon(IconName::ArrowLeftRight)
                        .label(if approve {
                            tr!("Разрешить")
                        } else {
                            tr!("Обменять")
                        })
                        .disabled(quoted.is_none() || short || form.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.dex_go(cx))),
                ),
        )
    }
}
