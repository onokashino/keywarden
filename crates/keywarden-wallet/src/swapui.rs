//! Вкладка «Обмен»: что отдать, что получить и куда. Получить можно токен этой же сети
//! (через роутер DEX) или монету другой сети (через THORChain); провайдер следует из пары.
//! В TRON внутри сети меняет SunSwap (V2 или V3, чей курс лучше), а в другие сети через
//! THORChain уходят TRX и USDT.
//! Адрес получения свой или любой другой. Что подписать, показывает Keywarden.

use crate::chains;
use crate::dex;
use crate::sendui::Stage;
use crate::shell::coin_tile;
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

/// Сколько своих адресов сети назначения показывать на выбор.
const OWN_MAX: usize = 8;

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
    /// сколько свежих адресов показать сверх первого
    dest_more: usize,
    dest: Entity<InputState>,
    /// номер допуска курса в `SLIPS`
    slip: usize,
    quote: Option<Result<Asked, String>>,
    busy: bool,
    /// раскрыт список выбора: `true` у отдаваемого, `false` у получаемого
    pick: Option<bool>,
    /// растёт с каждой правкой формы: оценка для прежней формы не годится
    tick: u64,
    /// отложенный запрос курса после правки
    soon: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

/// Значок токена: цветной кружок с первой буквой. Картинок токенов кошелёк не скачивает.
fn token_tile(symbol: &str, size: f32) -> Div {
    // у каждого токена свой цвет: по первой букве USDT и USDC не различить
    let hue = symbol
        .bytes()
        .fold(0u32, |h, b| (h * 31 + u32::from(b)) % 360) as f32
        / 360.0;
    let color = hsla(hue, 0.65, 0.62, 1.0);
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(color.opacity(0.45))
        .bg(color.opacity(0.16))
        .text_color(color)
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
    /// Litecoin, Dogecoin и TRON через THORChain; Ethereum и BNB ещё и внутри сети).
    pub(crate) fn swap_tab(coin: Coin) -> Option<usize> {
        (chains::many_addresses(coin) || coin == Coin::Tron || Self::dex_router(coin).is_some())
            .then(|| Self::sign_tab(coin) + 1)
    }

    /// Токены этой сети, которые можно менять: известные и добавленные человеком.
    fn swap_tokens(&self) -> Vec<Token> {
        if self.coin == Coin::Tron {
            return crate::tokens::tron_list(false, &self.saved_tokens())
                .into_iter()
                .map(|t| Token {
                    symbol: t.symbol,
                    decimals: t.decimals,
                    contract: t.contract,
                })
                .collect();
        }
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
                if self.coin == Coin::Tron {
                    Self::tron20(t.contract).ok()
                } else {
                    evm::parse_address(t.contract).ok()
                },
            ),
            None => (
                chains::symbol(self.coin).to_string(),
                if self.coin == Coin::Tron { 6 } else { 18 },
                None,
            ),
        }
    }

    /// Адрес TRON без служебного байта: в таком виде его знают вызовы контрактов.
    fn tron20(address: &str) -> Result<[u8; 20], String> {
        let full = keywarden_core::tron::parse_address(address)?;
        Ok(full[1..].try_into().expect("20 байт"))
    }

    /// Есть ли у сети обмен внутри неё самой.
    fn swaps_here(coin: Coin) -> bool {
        coin == Coin::Tron || Self::dex_router(coin).is_some()
    }

    /// Сети, на монету которых можно поменять: все показанные, кроме открытой.
    fn swap_targets(&self) -> Vec<Coin> {
        Coin::ALL
            .into_iter()
            .filter(|c| *c != self.coin && self.visible(*c))
            .collect()
    }

    /// Свои адреса, куда может прийти результат. У сетей со многими адресами это свежие,
    /// ещё не тронутые адреса приёма (сколько сверх первого, решает `more`), у остальных
    /// все заведённые.
    fn swap_own(&self, get: Asset, more: usize) -> Vec<String> {
        let coin = match get {
            Asset::Here(_) if self.coin == Coin::Tron => {
                return self.acct.iter().map(|f| f.from.clone()).collect();
            }
            Asset::Here(_) => return self.evm.iter().map(|f| f.from.clone()).collect(),
            Asset::There(coin) => coin,
        };
        let Some(n) = self.network(coin) else {
            return vec![];
        };
        if let (true, Balance::Ready(f)) = (chains::many_addresses(coin), &n.balance) {
            return f
                .addresses
                .iter()
                .filter(|a| a.chain == 0 && !a.used)
                .take(1 + more)
                .map(|a| a.address.clone())
                .collect();
        }
        let mut list = self.listed(n).unwrap_or_default();
        if list.is_empty() {
            list.extend(self.receive(n));
        }
        list.truncate(OWN_MAX);
        list
    }

    /// Ещё один свой адрес в сети назначения: из того же сида, следующий по счёту.
    fn swap_more(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.swap else { return };
        let Asset::There(coin) = form.get else { return };
        if chains::many_addresses(coin) {
            // следующий нетронутый адрес уже известен из обхода сети
            form.dest_more = (form.dest_more + 1).min(OWN_MAX - 1);
            form.dest_own = form.dest_more;
        } else if let Some(id) = self.selected.clone() {
            let mut count = 0;
            self.config.set_coin(&id, coin.id(), |p| {
                p.addresses = (p.addresses.max(1) + 1).min(OWN_MAX as u32);
                count = p.addresses;
            });
            form.dest_own = count as usize - 1;
            self.request_account(coin, cx);
        }
        self.swap_touch(cx);
    }

    pub(crate) fn open_swap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dex = Self::swaps_here(self.coin);
        // подпись и отправка идут через форму перевода: она знает адрес и готовит монеты
        if self.coin == Coin::Tron {
            self.open_acct(window, cx);
        } else if dex {
            self.open_evm(window, cx);
        } else {
            self.open_send(window, cx);
        }
        if let Some(form) = &self.swap {
            // вернулись на вкладку: сумму можно печатать сразу
            let amount = form.amount.clone();
            amount.update(cx, |i, cx| i.focus(window, cx));
            self.input_focused = true;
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
                    InputEvent::Change => this.swap_touch(cx),
                    InputEvent::PressEnter { .. } => this.swap_quote(cx),
                    _ => {}
                }
                cx.notify();
            }),
            cx.subscribe(&dest, |this, _, ev: &InputEvent, cx| {
                match ev {
                    InputEvent::Change => this.swap_touch(cx),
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
            dest_more: 0,
            dest,
            slip: if dex { 1 } else { 2 },
            quote: None,
            busy: false,
            pick: None,
            tick: 0,
            soon: None,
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
                .swap_own(form.get, form.dest_more)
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
            Asset::Here(_) if self.coin == Coin::Tron => Self::tron20(&text).is_ok(),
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

    /// Форму поправили: прежняя оценка не годится, новую спросить, когда правки утихнут.
    fn swap_touch(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.swap else { return };
        form.quote = None;
        form.busy = false;
        form.tick += 1;
        form.soon = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(700))
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(form) = &this.swap else { return };
                let filled = |input: &Entity<InputState>| !input.read(cx).value().trim().is_empty();
                // пустую форму не спрашиваем: ошибка «укажите сумму» тут ни к чему
                if filled(&form.amount) && (!form.dest_other || filled(&form.dest)) {
                    this.swap_quote(cx);
                }
            });
        }));
        cx.notify();
    }

    fn swap_quote(&mut self, cx: &mut Context<Self>) {
        let coin = self.coin;
        let Some(form) = &self.swap else { return };
        let tick = form.tick;
        let (give, get, bps) = (form.give, form.get, SLIPS[form.slip.min(2)]);
        let dest = match self.swap_dest(form, cx) {
            Ok(d) => d,
            Err(e) => return self.swap_error(e, cx),
        };
        let text = form.amount.read(cx).value().trim().replace(',', ".");
        let (tor, epoch) = (self.tor.clone(), self.epoch);
        type Job = Box<dyn FnOnce() -> Result<Quoted, String> + Send>;
        let job: Job = match get {
            Asset::Here(to) if coin == Coin::Tron => {
                let Some(acct) = &self.acct else { return };
                let (_, decimals, give_token) = self.swap_asset(give);
                let (_, _, get_token) = self.swap_asset(to);
                let amount = match evm::parse_units(&text, decimals) {
                    Ok(a) if a > 0 => a,
                    Ok(_) => return self.swap_error(tr!("Укажите сумму больше нуля").into(), cx),
                    Err(e) => return self.swap_error(e, cx),
                };
                let recipient = match Self::tron20(&dest) {
                    Ok(a) => a,
                    Err(e) => return self.swap_error(e, cx),
                };
                let (from, server) = (acct.from.clone(), self.acct_server());
                Box::new(move || {
                    crate::sun::quote(&*tor, &server, &from, (give_token, get_token), amount)
                        .map(|q| Quoted::Dex(q, recipient))
                })
            }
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
                let usdt = keywarden_core::swap::TRON_USDT;
                let token = give
                    .checked_sub(1)
                    .and_then(|i| self.swap_tokens().get(i).copied());
                if coin == Coin::Tron && token.is_some_and(|t| t.contract != usdt) {
                    return self.swap_error(
                        tr!("В другую сеть из токенов TRON меняется только USDT").into(),
                        cx,
                    );
                }
                if give != 0 && coin != Coin::Tron {
                    return self.swap_error(
                        tr!(
                            "В другую сеть меняется только монета сети: отдайте {coin}",
                            coin = chains::symbol(coin)
                        ),
                        cx,
                    );
                }
                let amount = match crate::send::parse_amount(&text) {
                    // у TRX и USDT шесть знаков: мельче сеть не переведёт
                    Ok(a) if coin == Coin::Tron => a - a % 100,
                    Ok(a) => a,
                    Err(e) => return self.swap_error(e, cx),
                };
                let asked = dest.clone();
                let from = keywarden_core::swap::source(coin, give != 0);
                let name = self.swap_asset(give).0;
                Box::new(move || {
                    let q = swap::quote(&*tor, &from, to, amount, &asked)?;
                    if amount < q.min_in {
                        return Err(tr!(
                            "Слишком мало: комиссии съедят всё. Нужно не меньше {amount}",
                            amount = format!("{} {name}", evm::units_text(u128::from(q.min_in), 8))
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
                    // пока шёл запрос, форму могли поправить: такая оценка не нужна
                    if form.busy && form.tick == tick {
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
            Quoted::Dex(q, to) if coin == Coin::Tron => self.tron_dex(q, to, asked.bps, cx),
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
                if coin == Coin::Tron {
                    // THORChain считает в единицах 10^-8, сеть в 10^-6
                    return self.tron_swap(q.inbound, amount / 100, memo, asked.give != 0, cx);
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
        // узкая колонка по центру: на всю ширину окна обмен расползается
        let column = |inner: Div| {
            div()
                .w_full()
                .flex()
                .justify_center()
                .child(inner.w_full().max_w(px(560.)))
        };
        let callout = |text: String, color: Hsla| {
            div()
                .px_4()
                .py_3()
                .rounded_lg()
                .border_1()
                .border_color(color.opacity(0.35))
                .bg(color.opacity(0.08))
                .text_sm()
                .text_color(color)
                .child(text)
        };
        let head = v_flex()
            .gap_0p5()
            .px_1()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("Обмен")),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr!(
                        "Что вы отдаёте, что получите и куда, перед подписью покажет Keywarden"
                    )),
            );
        let page = v_flex().gap_3().child(head);
        if self.config.testnet {
            return column(page.child(callout(
                tr!("Обмен работает только в Mainnet: в Testnet менять нечего").into(),
                theme.muted_foreground,
            )));
        }
        let Some(form) = &self.swap else {
            return column(page);
        };
        let tokens = self.swap_tokens();
        let here = Self::swaps_here(coin);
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
            Some(t) => token_tile(t.symbol, 24.),
            None => coin_tile(coin, 24., &theme),
        };
        let caption = |text: String| {
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .child(text)
        };
        // кнопка выбранной монеты: по щелчку раскрывает список под парой
        let pill = |id: &'static str, tile: Div, name: String, open: bool, can: bool| {
            h_flex()
                .id(id)
                .h(px(40.))
                .flex_shrink_0()
                .gap_2()
                .pl_2()
                .pr_3()
                .rounded_full()
                .border_1()
                .border_color(if open {
                    theme.primary.opacity(0.6)
                } else {
                    theme.border
                })
                .bg(theme.background)
                .child(tile)
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                .when(can, |d| {
                    d.cursor_pointer().hover(|d| d.bg(theme.secondary)).child(
                        Icon::new(IconName::ChevronDown)
                            .small()
                            .text_color(theme.muted_foreground),
                    )
                })
        };
        let toggle = |give: bool| {
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(form) = &mut this.swap {
                    form.pick = (form.pick != Some(give)).then_some(give);
                }
                cx.notify();
            })
        };
        let side = |open: bool| {
            v_flex()
                .gap_2()
                .p_4()
                .rounded_xl()
                .border_1()
                .border_color(if open {
                    theme.primary.opacity(0.5)
                } else {
                    theme.border
                })
                .bg(theme.list_even)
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
        let give_box = side(form.pick == Some(true))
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
                        div().flex_1().min_w_0().child(
                            Input::new(&form.amount)
                                .appearance(false)
                                .px_0()
                                .h(px(44.))
                                .text_size(px(28.))
                                .font_family(theme.mono_font_family.clone()),
                        ),
                    )
                    .child(
                        pill(
                            "swap-give-pill",
                            here_tile(form.give),
                            give_name.clone(),
                            form.pick == Some(true),
                            !tokens.is_empty(),
                        )
                        .when(!tokens.is_empty(), |d| d.on_click(toggle(true))),
                    ),
            );
        // сумма к получению: оценка, скелет на время запроса или ноль
        let got: AnyElement = match (&form.quote, form.busy) {
            (_, true) => Skeleton::new()
                .h(px(30.))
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
                        .text_size(px(28.))
                        .font_family(theme.mono_font_family.clone())
                        .child(out),
                    "swap-out",
                )
                .into_any_element()
            }
            _ => div()
                .text_size(px(28.))
                .font_family(theme.mono_font_family.clone())
                .text_color(theme.muted_foreground.opacity(0.6))
                .child("0")
                .into_any_element(),
        };
        let targets = self.swap_targets();
        let can_get = tokens.len() + targets.len() > 1;
        let get_box = side(form.pick == Some(false))
            .child(caption(tr!("Получаете").into()))
            .child(
                h_flex()
                    .gap_3()
                    .h(px(44.))
                    .child(div().flex_1().min_w_0().child(got))
                    .child(
                        pill(
                            "swap-get-pill",
                            match form.get {
                                Asset::Here(at) => here_tile(at),
                                Asset::There(c) => coin_tile(c, 24., &theme),
                            },
                            get_name.clone(),
                            form.pick == Some(false),
                            can_get,
                        )
                        .when(can_get, |d| d.on_click(toggle(false))),
                    ),
            );
        // стрелка между сторонами: внутри сети меняет их местами
        let flips = matches!(form.get, Asset::Here(_));
        let arrow = h_flex()
            .absolute()
            .top(px(-21.))
            .left_0()
            .right_0()
            .justify_center()
            .child(
                div()
                    .id("swap-flip")
                    .size(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_4()
                    .border_color(theme.background)
                    .bg(theme.secondary)
                    .child(
                        Icon::new(if flips {
                            IconName::ArrowUpDown
                        } else {
                            IconName::ArrowDown
                        })
                        .small()
                        .text_color(theme.muted_foreground),
                    )
                    .when(flips, |d| {
                        d.cursor_pointer()
                            .hover(|d| d.bg(theme.primary.opacity(0.25)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(form) = &mut this.swap
                                    && let Asset::Here(at) = form.get
                                {
                                    form.get = Asset::Here(form.give);
                                    form.give = at;
                                }
                                this.swap_touch(cx);
                            }))
                    }),
            );
        let pair = v_flex()
            .gap_1p5()
            .child(give_box)
            .child(div().relative().child(get_box).child(arrow));
        // список на выбор под парой: что отдать или что получить
        let picker = form.pick.map(|give| {
            let list = ui::panel(&theme).p_4().gap_3();
            let list = if give {
                list.child(caption(tr!("Что отдать").into())).child(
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
                                        form.pick = None;
                                    }
                                    this.swap_touch(cx);
                                },
                            ))
                        })),
                )
            } else {
                let pick_get = |get: Asset| {
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let dex = matches!(get, Asset::Here(_));
                        if let Some(form) = &mut this.swap {
                            if form.get != get {
                                form.dest_own = 0;
                                form.dest_more = 0;
                                // между сетями курс успевает уйти дальше: допуск шире
                                form.slip = if dex { 1 } else { 2 };
                            }
                            form.get = get;
                            if matches!(get, Asset::There(_)) && coin != Coin::Tron {
                                // в другую сеть меняется только монета сети
                                form.give = 0;
                            }
                            form.pick = None;
                        }
                        this.swap_touch(cx);
                    })
                };
                list.when(here, |d| {
                    d.child(caption(tr!("В этой сети").into())).child(
                        h_flex().flex_wrap().gap_2().children(
                            (0..=tokens.len()).filter(|at| *at != form.give).map(|at| {
                                chip(
                                    ("swap-get", at).into(),
                                    here_tile(at),
                                    self.swap_asset(at).0,
                                    form.get == Asset::Here(at),
                                )
                                .on_click(pick_get(Asset::Here(at)))
                            }),
                        ),
                    )
                })
                .when(!targets.is_empty(), |d| {
                    d.child(caption(tr!("В другой сети").into())).child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .children(targets.iter().map(|c| {
                                chip(
                                    ("swap-to", *c as usize).into(),
                                    coin_tile(*c, 24., &theme),
                                    format!("{} · {}", chains::symbol(*c), c.label()),
                                    form.get == Asset::There(*c),
                                )
                                .on_click(pick_get(Asset::There(*c)))
                            })),
                    )
                })
            };
            ui::appear(list, ("swap-pick", usize::from(give)))
        });
        // строка подробностей: подпись с пояснением слева, значение справа
        let line = |label: String, sub: Option<String>, control: AnyElement| {
            h_flex()
                .gap_4()
                .px_4()
                .py_2p5()
                .min_h(px(48.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(div().text_sm().child(label))
                        .when_some(sub, |d, sub| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(sub),
                            )
                        }),
                )
                .child(div().flex_shrink_0().child(control))
        };
        let mono = |text: String| {
            div()
                .text_sm()
                .font_family(theme.mono_font_family.clone())
                .child(text)
                .into_any_element()
        };
        let mut rows: Vec<Div> = vec![];
        let mut blocked = false;
        let mut approve = false;
        let mut notes: Vec<Div> = vec![];
        match &form.quote {
            Some(Ok(asked)) => {
                let (name, decimals, _) = self.swap_asset(asked.give);
                let (rate, floor) = match &asked.quoted {
                    Quoted::Dex(q, _) => (
                        rate_text(q.amount_in, decimals, q.out, get_decimals),
                        Some(evm::units_text(dex::floor(q.out, asked.bps), get_decimals)),
                    ),
                    Quoted::Thor(amount, q) => (
                        rate_text(u128::from(*amount), 8, u128::from(q.expected), 8),
                        match asked.get {
                            Asset::There(to) => Some(evm::units_text(
                                u128::from(swap::memo(to, &asked.dest, q, asked.bps).limit),
                                8,
                            )),
                            Asset::Here(_) => None,
                        },
                    ),
                };
                if let Some(rate) = rate {
                    rows.push(line(
                        tr!("Курс").into(),
                        None,
                        mono(format!("1 {name} ≈ {rate} {get_name}")),
                    ));
                }
                if let Some(floor) = floor {
                    rows.push(line(
                        tr!("Не меньше").into(),
                        Some(tr!("если курс уйдёт дальше, обмен не состоится").into()),
                        mono(format!("{floor} {get_name}")),
                    ));
                }
                match &asked.quoted {
                    // чего не хватает, скажет сама кнопка
                    Quoted::Dex(q, _) if q.amount_in > q.have => blocked = true,
                    Quoted::Dex(q, _) if !q.allowed => {
                        approve = true;
                        notes.push(callout(
                            tr!(
                                "Сначала разрешение: контракт обмена сможет потратить не больше {amount}. Это отдельная транзакция с комиссией сети. Когда она попадёт в блок, спросите курс заново и обменяйте",
                                amount = format!("{} {name}", evm::units_text(q.amount_in, decimals))
                            ),
                            theme.muted_foreground,
                        ));
                    }
                    _ => {}
                }
            }
            Some(Err(e)) => notes.push(callout(e.clone(), theme.danger)),
            None => {}
        }
        // провайдер следует из пары: внутри сети роутер DEX, между сетями THORChain
        let (provider, about) = match (form.get, &form.quote) {
            (
                Asset::Here(_),
                Some(Ok(Asked {
                    quoted: Quoted::Dex(q, _),
                    ..
                })),
            ) => (
                q.router.name.to_string(),
                tr!(
                    "внутри сети одной транзакцией, комиссия пула {percent}% уже в оценке",
                    // у V2 комиссия одна на все пулы, у V3 своя у каждого, в миллионных долях
                    percent = q.fee.map_or(0.3, |fee| f64::from(fee) / 10_000.0)
                ),
            ),
            (Asset::Here(_), _) => (
                Self::dex_router(coin)
                    .map_or("SunSwap", |r| r.name)
                    .to_string(),
                tr!("внутри сети одной транзакцией, комиссия пула уже в оценке").to_string(),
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
        rows.push(line(
            tr!("Провайдер").into(),
            Some(about),
            ui::badge(provider, theme.primary).into_any_element(),
        ));
        rows.push(line(
            tr!("Допуск курса").into(),
            None,
            ui::segmented(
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
                    }
                    this.swap_touch(cx);
                },
            )
            .into_any_element(),
        ));
        // куда: свой адрес из списка или любой другой
        let own = self.swap_own(form.get, form.dest_more);
        let dest_coin = match form.get {
            Asset::Here(_) => coin,
            Asset::There(c) => c,
        };
        let dest = v_flex()
            .px_4()
            .py_3()
            .gap_2p5()
            .child(
                h_flex()
                    .gap_4()
                    .child(div().flex_1().text_sm().child(tr!("Куда")))
                    .child(ui::segmented(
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
                                if ix == 1 {
                                    let input = form.dest.clone();
                                    input.update(cx, |i, cx| i.focus(w, cx));
                                    this.input_focused = true;
                                }
                            }
                            this.swap_touch(cx);
                        },
                    )),
            )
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
                let chosen = form.dest_own.min(own.len() - 1);
                // новый адрес: в другой сети, пока обход сети знает следующий нетронутый
                let can_more = match form.get {
                    Asset::Here(_) => false,
                    Asset::There(c) if chains::many_addresses(c) => {
                        own.len() == 1 + form.dest_more && own.len() < OWN_MAX
                    }
                    Asset::There(_) => own.len() < OWN_MAX,
                };
                v_flex()
                    .gap_1p5()
                    .children(own.iter().enumerate().map(|(ix, address)| {
                        let active = chosen == ix;
                        h_flex()
                            .id(("swap-own", ix))
                            .h(px(40.))
                            .gap_2p5()
                            .px_2()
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
                            .child(coin_tile(dest_coin, 24., &theme))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_family(theme.mono_font_family.clone())
                                    .child(address.clone()),
                            )
                            .when(active, |d| {
                                d.child(
                                    Icon::new(IconName::Check)
                                        .small()
                                        .text_color(theme.primary),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(form) = &mut this.swap {
                                    form.dest_own = ix;
                                }
                                this.swap_touch(cx);
                            }))
                    }))
                    .when(can_more, |d| {
                        d.child(
                            h_flex().child(
                                Button::new("swap-more")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Plus)
                                    .label(tr!("Ещё адрес"))
                                    .on_click(cx.listener(|this, _, _, cx| this.swap_more(cx))),
                            ),
                        )
                    })
                    .into_any_element()
            });
        rows.push(dest);
        let details = ui::panel(&theme).children(rows.into_iter().enumerate().map(|(ix, row)| {
            row.when(ix > 0, |d| {
                d.border_t_1().border_color(theme.table_row_border)
            })
        }));
        let ready = matches!(form.quote, Some(Ok(_))) && !blocked;
        let button = Button::new("swap-go")
            .primary()
            .large()
            .w_full()
            .loading(form.busy)
            .disabled(form.busy || blocked);
        let button = if form.busy {
            button.label(tr!("Узнаю курс"))
        } else if blocked {
            button.label(tr!("Не хватает {coin}", coin = give_name.clone()))
        } else if ready {
            button
                .icon(IconName::ArrowLeftRight)
                .label(if approve {
                    tr!("Разрешить")
                } else {
                    tr!("Обменять")
                })
                .on_click(cx.listener(|this, _, w, cx| this.swap_go(w, cx)))
        } else {
            button
                .icon(IconName::RefreshCw)
                .label(tr!("Узнать курс"))
                .on_click(cx.listener(|this, _, _, cx| this.swap_quote(cx)))
        };
        column(
            page.child(pair)
                .children(picker)
                .child(details)
                .children(
                    notes
                        .into_iter()
                        .enumerate()
                        .map(|(ix, note)| ui::appear(note, ("swap-note", ix))),
                )
                .child(button)
                .child(
                    div()
                        .px_1()
                        .text_xs()
                        .text_center()
                        .text_color(theme.muted_foreground)
                        .child(match form.get {
                            Asset::Here(_) => {
                                tr!("Курс даёт сам контракт обмена. Начните с небольшой суммы")
                            }
                            Asset::There(_) => tr!(
                                "Адрес хранилища сообщает сервер обмена. Начните с небольшой суммы"
                            ),
                        }),
                ),
        )
    }
}

/// Сколько получаемого дают за одну единицу отдаваемого: шесть значащих цифр.
fn rate_text(give: u128, give_decimals: u32, get: u128, get_decimals: u32) -> Option<String> {
    let rate = (get as f64 / 10f64.powi(get_decimals as i32))
        / (give as f64 / 10f64.powi(give_decimals as i32));
    if !rate.is_finite() || rate <= 0.0 {
        return None;
    }
    let digits = (5 - rate.log10().floor() as i32).clamp(0, 12) as usize;
    let text = format!("{rate:.digits$}");
    Some(match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => text,
    })
}

#[cfg(test)]
mod tests {
    use super::rate_text;

    #[test]
    fn rate_keeps_six_digits_and_drops_zeros() {
        let eth = 10u128.pow(18);
        assert_eq!(
            rate_text(eth, 18, 1_655_230_000, 6).as_deref(),
            Some("1655.23")
        );
        assert_eq!(rate_text(2 * eth, 18, 3_000_000, 6).as_deref(), Some("1.5"));
        assert_eq!(
            rate_text(100_000_000, 8, 3012, 8).as_deref(),
            Some("0.00003012")
        );
        assert_eq!(rate_text(0, 18, 5, 6), None);
    }
}
