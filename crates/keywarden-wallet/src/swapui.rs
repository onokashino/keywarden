//! Вкладка «Обмен»: что отдать, что получить и куда. Получить можно токен этой же сети
//! (через роутер DEX) или монету другой сети (через THORChain); провайдер следует из пары.
//! Адрес получения свой или любой другой. Что подписать, показывает Keywarden.

use crate::chains;
use crate::dex;
use crate::sendui::Stage;
use crate::shell::{coin_tile, hug, short};
use crate::swap;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::dex::Router;
use keywarden_core::evm::{self, Token};
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;

/// Допуск курса на выбор, в сотых долях процента.
const SLIPS: [u32; 3] = [50, 100, 300];

/// Что получить: токен или монету этой же сети (0 это монета, дальше токены по порядку)
/// либо монету другой сети.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Asset {
    Here(usize),
    There(Coin),
}

#[derive(Debug, Clone)]
enum Quoted {
    /// обмен внутри сети: оценка роутера и адрес получателя
    Dex(dex::Quote, [u8; 20]),
    /// обмен в другую сеть: сумма в единицах 10^-8 и оценка THORChain
    Thor(u64, swap::Quote),
}

/// Оценка и то, для чего её спрашивали.
#[derive(Debug, Clone)]
struct Asked {
    give: usize,
    get: Asset,
    dest: String,
    bps: u32,
    quoted: Quoted,
}

pub(crate) struct SwapForm {
    /// 0: монета сети, дальше токены по порядку из `swap_tokens`
    give: usize,
    get: Asset,
    amount: Entity<InputState>,
    /// получатель не свой адрес, а вписанный в поле `dest`
    dest_other: bool,
    /// какой из своих адресов сети назначения
    dest_own: usize,
    dest: Entity<InputState>,
    /// номер допуска курса в `SLIPS`
    slip: usize,
    quote: Option<Result<Asked, String>>,
    busy: bool,
    _subs: Vec<Subscription>,
}

/// Значок токена: кружок с первой буквой. Картинок токенов кошелёк не скачивает.
fn token_tile(symbol: &str, size: f32, theme: &gpui_kit::component::Theme) -> Div {
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(theme.primary.opacity(0.4))
        .bg(theme.primary.opacity(0.14))
        .text_color(theme.primary)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .child(symbol.chars().next().unwrap_or('?').to_string())
}

impl WalletWindow {
    /// Роутер обмена этой сети, если Keywarden умеет читать его вызовы.
    pub(crate) fn dex_router(coin: Coin) -> Option<Router> {
        matches!(coin, Coin::Eth | Coin::Bnb)
            .then(|| keywarden_core::dex::router_of(evm::chain_id(coin == Coin::Bnb, false)))
            .flatten()
    }

    /// Номер вкладки «Обмен»: у сетей, где обмен умеет показать Keywarden (Bitcoin,
    /// Litecoin, Dogecoin через THORChain; Ethereum и BNB ещё и внутри сети).
    pub(crate) fn swap_tab(coin: Coin) -> Option<usize> {
        (chains::many_addresses(coin) || Self::dex_router(coin).is_some())
            .then(|| Self::sign_tab(coin) + 1)
    }

    /// Токены этой сети, которые можно менять: известные и добавленные человеком.
    fn swap_tokens(&self) -> Vec<Token> {
        if Self::dex_router(self.coin).is_none() {
            return vec![];
        }
        crate::tokens::evm_list(self.evm_chain(), &self.saved_tokens())
    }

    /// Название, число знаков и контракт: 0 это монета сети.
    fn swap_asset(&self, at: usize) -> (String, u32, Option<[u8; 20]>) {
        match at
            .checked_sub(1)
            .and_then(|i| self.swap_tokens().get(i).copied())
        {
            Some(t) => (
                t.symbol.to_string(),
                t.decimals,
                evm::parse_address(t.contract).ok(),
            ),
            None => (chains::symbol(self.coin).to_string(), 18, None),
        }
    }

    /// Сети, на монету которых можно поменять: все показанные, кроме открытой.
    fn swap_targets(&self) -> Vec<Coin> {
        Coin::ALL
            .into_iter()
            .filter(|c| *c != self.coin && self.visible(*c))
            .collect()
    }

    /// Свои адреса, куда может прийти результат.
    fn swap_own(&self, get: Asset) -> Vec<String> {
        match get {
            Asset::Here(_) => self.evm.iter().map(|f| f.from.clone()).collect(),
            Asset::There(coin) => {
                let Some(n) = self.network(coin) else {
                    return vec![];
                };
                let mut list: Vec<String> = self.receive(n).into_iter().collect();
                if !chains::many_addresses(coin) {
                    for a in self.listed(n).unwrap_or_default() {
                        if !list.contains(&a) {
                            list.push(a);
                        }
                    }
                }
                list.truncate(4);
                list
            }
        }
    }

    pub(crate) fn open_swap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dex = Self::dex_router(self.coin).is_some();
        // подпись и отправка идут через форму перевода: она знает адрес и готовит монеты
        if dex {
            self.open_evm(window, cx);
        } else {
            self.open_send(window, cx);
        }
        if self.swap.is_some() {
            return;
        }
        let get = if dex {
            Asset::Here(1)
        } else {
            match self.swap_targets().first() {
                Some(coin) => Asset::There(*coin),
                None => return,
            }
        };
        let amount = cx.new(|cx| InputState::new(window, cx).placeholder("0.01"));
        let dest = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Адрес получателя")));
        let subs = vec![
            cx.subscribe(&amount, |this, _, ev: &InputEvent, cx| {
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
            }),
            cx.subscribe(&dest, |this, _, ev: &InputEvent, cx| {
                match ev {
                    InputEvent::Change => {
                        if let Some(form) = &mut this.swap {
                            form.quote = None;
                        }
                    }
                    InputEvent::PressEnter { .. } => this.swap_quote(cx),
                    _ => {}
                }
                cx.notify();
            }),
        ];
        amount.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.swap = Some(SwapForm {
            give: 0,
            get,
            amount,
            dest_other: false,
            dest_own: 0,
            dest,
            slip: if dex { 1 } else { 2 },
            quote: None,
            busy: false,
            _subs: subs,
        });
        cx.notify();
    }

    /// Куда придёт результат: выбранный свой адрес или вписанный чужой, уже проверенный.
    fn swap_dest(&self, form: &SwapForm, cx: &App) -> Result<String, String> {
        let network = match form.get {
            Asset::Here(_) => self.coin,
            Asset::There(coin) => coin,
        };
        if !form.dest_other {
            return self
                .swap_own(form.get)
                .get(form.dest_own)
                .cloned()
                .ok_or_else(|| {
                    tr!(
                        "Адрес в сети {network} ещё не известен: откройте её и дождитесь баланса",
                        network = network.label()
                    )
                });
        }
        let text = form.dest.read(cx).value().trim().to_string();
        let fits = match form.get {
            Asset::Here(_) => evm::parse_address(&text).is_ok(),
            Asset::There(coin) => {
                keywarden_core::wallet::address_networks(&text).contains(&coin.id())
            }
        };
        if !fits {
            return Err(tr!(
                "Это не адрес сети {network}: проверьте его",
                network = network.label()
            ));
        }
        Ok(text)
    }

    fn swap_error(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.swap {
            form.busy = false;
            form.quote = Some(Err(error));
        }
        cx.notify();
    }

    fn swap_quote(&mut self, cx: &mut Context<Self>) {
        let coin = self.coin;
        let Some(form) = &self.swap else { return };
        let (give, get, bps) = (form.give, form.get, SLIPS[form.slip.min(2)]);
        let dest = match self.swap_dest(form, cx) {
            Ok(d) => d,
            Err(e) => return self.swap_error(e, cx),
        };
        let text = form.amount.read(cx).value().trim().replace(',', ".");
        let (tor, epoch) = (self.tor.clone(), self.epoch);
        type Job = Box<dyn FnOnce() -> Result<Quoted, String> + Send>;
        let job: Job = match get {
            Asset::Here(to) => {
                let (Some(r), Some(evm_form)) = (Self::dex_router(coin), &self.evm) else {
                    return;
                };
                let (_, decimals, give_token) = self.swap_asset(give);
                let (_, _, get_token) = self.swap_asset(to);
                let amount = match evm::parse_units(&text, decimals) {
                    Ok(a) if a > 0 => a,
                    Ok(_) => return self.swap_error(tr!("Укажите сумму больше нуля").into(), cx),
                    Err(e) => return self.swap_error(e, cx),
                };
                let recipient = match evm::parse_address(&dest) {
                    Ok(a) => a,
                    Err(e) => return self.swap_error(e, cx),
                };
                let (from, server) = (evm_form.from.clone(), self.evm_server());
                Box::new(move || {
                    dex::quote(&*tor, &server, &r, &from, (give_token, get_token), amount)
                        .map(|q| Quoted::Dex(q, recipient))
                })
            }
            Asset::There(to) => {
                if give != 0 {
                    return self.swap_error(
                        tr!(
                            "В другую сеть меняется только монета сети: отдайте {coin}",
                            coin = chains::symbol(coin)
                        ),
                        cx,
                    );
                }
                let amount = match crate::send::parse_amount(&text) {
                    Ok(a) => a,
                    Err(e) => return self.swap_error(e, cx),
                };
                let asked = dest.clone();
                Box::new(move || {
                    let q = swap::quote(&*tor, coin, to, amount, &asked)?;
                    if amount < q.min_in {
                        return Err(tr!(
                            "Слишком мало: комиссии съедят всё. Нужно не меньше {amount}",
                            amount = format!(
                                "{} {}",
                                evm::units_text(u128::from(q.min_in), 8),
                                chains::symbol(coin)
                            )
                        ));
                    }
                    Ok(Quoted::Thor(amount, q))
                })
            }
        };
        if let Some(form) = &mut self.swap {
            form.busy = true;
            form.quote = None;
        }
        self.tasks.push(cx.spawn(async move |this, cx| {
            let quoted = cx.background_spawn(async move { job() }).await;
            let _ = this.update(cx, |this, cx| {
                if let (true, Some(form)) =
                    (this.epoch == epoch && this.coin == coin, &mut this.swap)
                {
                    // пока шёл запрос, пару или адрес могли сменить: такая оценка не нужна
                    if form.busy && form.give == give && form.get == get {
                        form.busy = false;
                        form.quote = Some(quoted.map(|quoted| Asked {
                            give,
                            get,
                            dest,
                            bps,
                            quoted,
                        }));
                    }
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// Собрать обмен по оценке и отдать на подпись Keywarden. Дальше всё идёт на вкладке
    /// «Отправить»: там же видно, что происходит.
    fn swap_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let coin = self.coin;
        let Some(Some(Ok(asked))) = self.swap.as_mut().map(|f| f.quote.take()) else {
            return;
        };
        match asked.quoted {
            Quoted::Dex(q, to) => {
                let (Some(r), Some(evm_form)) = (Self::dex_router(coin), &self.evm) else {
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
                let now = chrono::Utc::now().timestamp().max(0) as u64;
                let tx = dex::call(&r, &q, to, asked.bps, self.evm_chain(), now);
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
            Quoted::Thor(amount, q) => {
                let Asset::There(to) = asked.get else { return };
                // адрес хранилища меняется: по старой оценке отправлять нельзя
                if chrono::Utc::now().timestamp() >= q.expiry {
                    return self
                        .swap_error(tr!("Оценка устарела: спросите курс заново").into(), cx);
                }
                let memo = swap::memo(to, &asked.dest, &q, asked.bps);
                if matches!(coin, Coin::Eth | Coin::Bnb) {
                    return self.evm_swap(q, amount, memo, cx);
                }
                self.send_swap(q.inbound, amount, memo.text(), window, cx);
            }
        }
    }

    /// Обмен из Ethereum и BNB в другую сеть: монета уходит вызовом роутера THORChain.
    fn evm_swap(
        &mut self,
        q: swap::Quote,
        amount: u64,
        memo: keywarden_core::swap::Memo,
        cx: &mut Context<Self>,
    ) {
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

    pub(crate) fn swap_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let coin = self.coin;
        let panel = ui::panel(&theme).child(ui::section(
            tr!("Обмен"),
            tr!("Меняйте внутри сети или на монету другой сети. Что вы отдаёте, что получите и куда, перед подписью покажет Keywarden"),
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
        if self.config.testnet {
            return panel.child(note(
                tr!("Обмен работает только в Mainnet: в Testnet менять нечего").into(),
                theme.muted_foreground,
            ));
        }
        let Some(form) = &self.swap else {
            return panel;
        };
        let tokens = self.swap_tokens();
        let router = Self::dex_router(coin);
        let (give_name, _, _) = self.swap_asset(form.give);
        let (get_name, get_decimals) = match form.get {
            Asset::Here(at) => {
                let (name, decimals, _) = self.swap_asset(at);
                (name, decimals)
            }
            Asset::There(c) => (chains::symbol(c).to_string(), 8),
        };
        // плитка выбора: значок, название, подсветка выбранной
        let chip = |id: ElementId, tile: Div, label: String, active: bool| {
            h_flex()
                .id(id)
                .h(px(36.))
                .flex_shrink_0()
                .gap_2()
                .pl_1p5()
                .pr_3()
                .rounded_lg()
                .border_1()
                .cursor_pointer()
                .border_color(if active {
                    theme.primary.opacity(0.6)
                } else {
                    theme.border
                })
                .when(active, |d| d.bg(theme.primary.opacity(0.14)))
                .when(!active, |d| d.hover(|d| d.bg(theme.secondary)))
                .child(tile)
                .child(
                    div()
                        .text_sm()
                        .when(active, |d| d.font_weight(FontWeight::MEDIUM))
                        .child(label),
                )
        };
        let here_tile = |at: usize| match at.checked_sub(1).and_then(|i| tokens.get(i)) {
            Some(t) => token_tile(t.symbol, 24., &theme),
            None => coin_tile(coin, 24., &theme),
        };
        let caption = |text: String| {
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let side = || {
            v_flex()
                .gap_3()
                .p_4()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.secondary.opacity(0.35))
        };
        // сколько монеты сети на адресе: известно из обхода сети
        let balance = match self.network(coin).map(|n| &n.balance) {
            Some(Balance::Ready(f)) if form.give == 0 => Some(chains::amount(f.units, coin, false)),
            _ => None,
        };
        let have = match &form.quote {
            Some(Ok(Asked {
                quoted: Quoted::Dex(q, _),
                give,
                ..
            })) => {
                let (name, decimals, _) = self.swap_asset(*give);
                Some(format!("{} {name}", evm::units_text(q.have, decimals)))
            }
            _ => balance,
        };
        let give_box = side()
            .child(
                h_flex()
                    .child(caption(tr!("Отдаёте").into()))
                    .child(div().flex_1())
                    .when_some(have, |d, have| {
                        d.child(caption(tr!("на адресе {amount}", amount = have)))
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&form.amount).large()),
                    )
                    .child(
                        h_flex().gap_2().child(here_tile(form.give)).child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(give_name.clone()),
                        ),
                    ),
            )
            .when(!tokens.is_empty(), |d| {
                d.child(
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .children((0..=tokens.len()).map(|at| {
                            chip(
                                ("swap-give", at).into(),
                                here_tile(at),
                                self.swap_asset(at).0,
                                form.give == at,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(form) = &mut this.swap {
                                        form.give = at;
                                        // то же самое с обеих сторон: получаемое уступает
                                        if form.get == Asset::Here(at) {
                                            form.get = Asset::Here(usize::from(at == 0));
                                        }
                                        form.quote = None;
                                        form.busy = false;
                                    }
                                    cx.notify();
                                },
                            ))
                        })),
                )
            });
        // сумма к получению: оценка, скелет на время запроса или прочерк
        let got: AnyElement = match (&form.quote, form.busy) {
            (_, true) => Skeleton::new()
                .h(px(28.))
                .w(px(180.))
                .rounded_md()
                .into_any_element(),
            (Some(Ok(asked)), _) => {
                let out = match &asked.quoted {
                    Quoted::Dex(q, _) => evm::units_text(q.out, get_decimals),
                    Quoted::Thor(_, q) => evm::units_text(u128::from(q.expected), 8),
                };
                ui::appear(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .font_family(theme.mono_font_family.clone())
                        .child(format!("≈ {out}")),
                    "swap-out",
                )
                .into_any_element()
            }
            _ => div()
                .text_xl()
                .text_color(theme.muted_foreground)
                .child("0")
                .into_any_element(),
        };
        let pick_get = |get: Asset| {
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                let dex = matches!(get, Asset::Here(_));
                if let Some(form) = &mut this.swap {
                    if form.get != get {
                        form.dest_own = 0;
                        // между сетями курс успевает уйти дальше: допуск по умолчанию шире
                        form.slip = if dex { 1 } else { 2 };
                    }
                    form.get = get;
                    if form.give != 0 && form.get == Asset::Here(form.give) {
                        form.give = 0;
                    }
                    form.quote = None;
                    form.busy = false;
                }
                cx.notify();
            })
        };
        let targets = self.swap_targets();
        let get_box =
            side()
                .child(caption(tr!("Получаете").into()))
                .child(
                    h_flex()
                        .gap_3()
                        .child(div().flex_1().min_w_0().child(got))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(match form.get {
                                    Asset::Here(at) => here_tile(at),
                                    Asset::There(c) => coin_tile(c, 24., &theme),
                                })
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(get_name.clone()),
                                ),
                        ),
                )
                .when(router.is_some(), |d| {
                    d.child(
                        v_flex()
                            .gap_1p5()
                            .child(caption(tr!("В этой сети").into()))
                            .child(h_flex().flex_wrap().gap_2().children(
                                (0..=tokens.len()).filter(|at| *at != form.give).map(|at| {
                                    chip(
                                        ("swap-get", at).into(),
                                        here_tile(at),
                                        self.swap_asset(at).0,
                                        form.get == Asset::Here(at),
                                    )
                                    .on_click(pick_get(Asset::Here(at)))
                                }),
                            )),
                    )
                })
                .when(!targets.is_empty(), |d| {
                    d.child(
                        v_flex()
                            .gap_1p5()
                            .child(caption(tr!("В другой сети").into()))
                            .child(h_flex().flex_wrap().gap_2().children(targets.iter().map(
                                |c| {
                                    chip(
                                        ("swap-to", *c as usize).into(),
                                        coin_tile(*c, 24., &theme),
                                        format!("{} · {}", chains::symbol(*c), c.label()),
                                        form.get == Asset::There(*c),
                                    )
                                    .on_click(pick_get(Asset::There(*c)))
                                },
                            ))),
                    )
                });
        let pair = v_flex()
            .px_4()
            .pb_4()
            .gap_2()
            .child(give_box)
            .child(
                h_flex().justify_center().child(
                    div()
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.background)
                        .child(
                            Icon::new(IconName::ArrowDown)
                                .small()
                                .text_color(theme.muted_foreground),
                        ),
                ),
            )
            .child(get_box);
        // куда: свой адрес из списка или любой другой
        let own = self.swap_own(form.get);
        let dest_row = v_flex()
            .gap_2()
            .child(hug(ui::segmented(
                "swap-dest-kind",
                vec![
                    (None, tr!("Свой адрес").to_string()),
                    (None, tr!("Другой адрес").to_string()),
                ],
                usize::from(form.dest_other),
                cx,
                |this, ix, w, cx| {
                    if let Some(form) = &mut this.swap {
                        form.dest_other = ix == 1;
                        form.quote = None;
                        form.busy = false;
                        if ix == 1 {
                            let input = form.dest.clone();
                            input.update(cx, |i, cx| i.focus(w, cx));
                            this.input_focused = true;
                        }
                    }
                    cx.notify();
                },
            )))
            .child(if form.dest_other {
                v_flex()
                    .gap_1p5()
                    .child(Input::new(&form.dest))
                    .child(div().text_xs().text_color(theme.warning).child(tr!(
                        "Монеты уйдут на этот адрес и вернуть их будет нельзя. Keywarden покажет его перед подписью"
                    )))
                    .into_any_element()
            } else if own.is_empty() {
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!("Адрес ещё не известен: откройте эту сеть и дождитесь баланса"))
                    .into_any_element()
            } else {
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .children(own.iter().enumerate().map(|(ix, address)| {
                        let active = form.dest_own.min(own.len() - 1) == ix;
                        chip(
                            ("swap-own", ix).into(),
                            match form.get {
                                Asset::Here(_) => coin_tile(coin, 24., &theme),
                                Asset::There(c) => coin_tile(c, 24., &theme),
                            },
                            short(address),
                            active,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(form) = &mut this.swap {
                                form.dest_own = ix;
                                form.quote = None;
                                form.busy = false;
                            }
                            cx.notify();
                        }))
                    }))
                    .into_any_element()
            });
        // провайдер следует из пары: внутри сети роутер DEX, между сетями THORChain
        let (provider, about) = match (form.get, &form.quote) {
            (Asset::Here(_), _) => (
                router.map_or("", |r| r.name).to_string(),
                tr!(
                    "обмен внутри сети {network} одной транзакцией, комиссия пула 0.3% уже в оценке",
                    network = coin.label()
                ),
            ),
            (
                Asset::There(_),
                Some(Ok(Asked {
                    quoted: Quoted::Thor(_, q),
                    ..
                })),
            ) => (
                "THORChain".to_string(),
                tr!(
                    "{percent}% от суммы уже учтены в оценке · около {minutes} мин",
                    percent = format!("{:.2}", q.fee_bps as f64 / 100.0),
                    minutes = q.seconds.div_ceil(60).max(1)
                ),
            ),
            (Asset::There(_), _) => (
                "THORChain".to_string(),
                tr!("обмен между сетями без регистрации, обычно от нескольких минут").to_string(),
            ),
        };
        let panel = panel
            .child(pair)
            .child(ui::row(tr!("Куда"), dest_row, &theme))
            .child(ui::row(
                tr!("Провайдер"),
                h_flex()
                    .gap_3()
                    .child(ui::badge(provider, theme.primary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(about),
                    ),
                &theme,
            ))
            .child(ui::row(
                tr!("Допуск курса"),
                h_flex()
                    .gap_3()
                    .child(ui::segmented(
                        "swap-slip",
                        SLIPS
                            .iter()
                            .map(|bps| (None, format!("{}%", *bps as f32 / 100.0)))
                            .collect(),
                        form.slip.min(2),
                        cx,
                        |this, ix, _, cx| {
                            if let Some(form) = &mut this.swap {
                                form.slip = ix;
                                form.quote = None;
                                form.busy = false;
                            }
                            cx.notify();
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr!("если курс уйдёт дальше, обмен не состоится")),
                    ),
                &theme,
            ));
        let mono = |text: String| {
            div()
                .text_sm()
                .font_family(theme.mono_font_family.clone())
                .child(text)
        };
        let mut blocked = false;
        let mut approve = false;
        let panel = match &form.quote {
            Some(Ok(asked)) => {
                let floor = match &asked.quoted {
                    Quoted::Dex(q, _) => {
                        evm::units_text(dex::floor(q.out, asked.bps), get_decimals)
                    }
                    Quoted::Thor(_, q) => {
                        let Asset::There(to) = asked.get else {
                            return panel;
                        };
                        let limit = swap::memo(to, &asked.dest, q, asked.bps).limit;
                        evm::units_text(u128::from(limit), 8)
                    }
                };
                let panel = panel
                    .child(ui::row(
                        tr!("Не меньше"),
                        mono(format!("{floor} {get_name}")),
                        &theme,
                    ))
                    .child(ui::row(tr!("На адрес"), mono(asked.dest.clone()), &theme));
                match &asked.quoted {
                    Quoted::Dex(q, _) if q.amount_in > q.have => {
                        blocked = true;
                        panel.child(note(
                            tr!("Для обмена столько на адресе нет").into(),
                            theme.danger,
                        ))
                    }
                    Quoted::Dex(q, _) if !q.allowed => {
                        approve = true;
                        let (name, decimals, _) = self.swap_asset(asked.give);
                        panel.child(note(
                            tr!(
                                "Сначала разрешение: контракт обмена сможет потратить не больше {amount}. Это отдельная транзакция с комиссией сети. Когда она попадёт в блок, спросите курс заново и обменяйте",
                                amount = format!("{} {name}", evm::units_text(q.amount_in, decimals))
                            ),
                            theme.muted_foreground,
                        ))
                    }
                    _ => panel,
                }
            }
            Some(Err(e)) => panel.child(note(e.clone(), theme.danger)),
            None => panel,
        };
        let ready = matches!(form.quote, Some(Ok(_))) && !blocked && !form.busy;
        panel.child(
            ui::footer(&theme)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(match form.get {
                            Asset::Here(_) => {
                                tr!("Курс даёт сам контракт обмена. Начните с небольшой суммы")
                            }
                            Asset::There(_) => tr!(
                                "Адрес хранилища сообщает сервер обмена. Начните с небольшой суммы"
                            ),
                        }),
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
                        .label(if approve {
                            tr!("Разрешить")
                        } else {
                            tr!("Обменять")
                        })
                        .disabled(!ready)
                        .on_click(cx.listener(|this, _, w, cx| this.swap_go(w, cx))),
                ),
        )
    }
}
