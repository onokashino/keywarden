//! Вкладка «Токены» у сетей со счетами: что есть на адресе и какие токены предлагать в
//! переводе.

use crate::chains;
use crate::shell::short;
use crate::tokens::{self, Origin, Row, Saved};
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;

impl WalletWindow {
    /// Номер вкладки «Токены»: сразу за историей.
    pub(crate) fn tokens_tab(coin: Coin) -> Option<usize> {
        Self::activity_tab(coin).map(|ix| ix + 1)
    }

    /// Сервер истории открытого режима сети: свой из настроек или встроенный. `None`: такого
    /// нет или запросы к серверам истории выключены.
    pub(crate) fn indexer(&self, coin: Coin) -> Option<String> {
        if !self.config.indexers {
            return None;
        }
        let test = self.config.testnet;
        self.config
            .history_servers
            .get(&chains::server_key(coin, test))
            .cloned()
            .or_else(|| crate::activity::source(coin, test).map(str::to_string))
    }

    fn token_key(&self) -> String {
        chains::server_key(self.coin, self.config.testnet)
    }

    /// Добавленные человеком токены текущей сети.
    pub(crate) fn saved_tokens(&self) -> Vec<Saved> {
        self.config
            .tokens
            .get(&self.token_key())
            .cloned()
            .unwrap_or_default()
    }

    /// Открыть вкладку: поле для контракта и список, если его ещё нет.
    pub(crate) fn open_tokens(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.token_input.is_none() {
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Адрес контракта токена")));
            cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.add_token(cx);
                }
            })
            .detach();
            self.token_input = Some(input);
        }
        if let (Some(input), true) = (&self.token_input, self.coin != Coin::Sol) {
            input.update(cx, |i, cx| i.focus(window, cx));
            self.input_focused = true;
        }
        if !matches!(
            self.network(self.coin).map(|n| &n.tokens),
            Some(Some(Ok(_)))
        ) {
            self.load_tokens(cx);
        }
    }

    pub(crate) fn load_tokens(&mut self, cx: &mut Context<Self>) {
        let coin = self.coin;
        let index = self.receive_at.unwrap_or(0) as usize;
        let Some(n) = self.network(coin) else { return };
        let Some(address) = self.listed(n).and_then(|l| l.get(index).cloned()) else {
            return;
        };
        let (generation, test, saved) = (n.generation, self.config.testnet, self.saved_tokens());
        let (server, tor, epoch) = (self.acct_server(), self.tor.clone(), self.epoch);
        let finder = self.indexer(coin);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move {
                    tokens::load(
                        &*tor,
                        coin,
                        test,
                        &server,
                        &address,
                        &saved,
                        finder.as_deref(),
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
                    n.tokens = Some(loaded);
                }
                cx.notify();
            });
        }));
    }

    /// Список токенов сети изменился: записать и перечитать остатки, формы перевода собрать
    /// заново (в них свой список токенов).
    fn set_saved_tokens(&mut self, list: Vec<Saved>, cx: &mut Context<Self>) {
        let key = self.token_key();
        if list.is_empty() {
            self.config.tokens.remove(&key);
        } else {
            self.config.tokens.insert(key, list);
        }
        self.config.save();
        self.evm = None;
        self.acct = None;
        self.load_tokens(cx);
        cx.notify();
    }

    fn keep_token(&mut self, token: Saved, cx: &mut Context<Self>) {
        let mut list = self.saved_tokens();
        if !list.iter().any(|t| t.contract == token.contract) {
            list.push(token);
        }
        self.set_saved_tokens(list, cx);
    }

    fn drop_token(&mut self, contract: &str, cx: &mut Context<Self>) {
        let mut list = self.saved_tokens();
        list.retain(|t| t.contract != contract);
        self.set_saved_tokens(list, cx);
    }

    /// Добавить токен по контракту из поля: название и число знаков говорит сам контракт.
    fn add_token(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.token_input.clone() else {
            return;
        };
        let text = input.read(cx).value().to_string();
        if text.trim().is_empty() || self.token_busy {
            return;
        }
        let coin = self.coin;
        if let Err(e) = tokens::normal_contract(coin, &text) {
            self.token_error = Some(e);
            cx.notify();
            return;
        }
        self.token_busy = true;
        self.token_error = None;
        let (server, tor, epoch) = (self.acct_server(), self.tor.clone(), self.epoch);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { tokens::describe(&*tor, coin, &server, &text) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.token_busy = false;
                if this.epoch != epoch || this.coin != coin {
                    return;
                }
                let listed = matches!(
                    (&found, this.network(coin).and_then(|n| n.tokens.as_ref())),
                    (Ok(t), Some(Ok(rows))) if rows.iter().any(|r| {
                        r.contract == t.contract && matches!(r.origin, Origin::Known | Origin::Added)
                    })
                );
                match found {
                    Ok(_) if listed => {
                        this.token_error = Some(tr!("Этот токен уже в списке").into())
                    }
                    Ok(token) => {
                        this.flash(tr!("Токен добавлен"), cx);
                        this.token_clear = true;
                        this.keep_token(token, cx);
                    }
                    Err(e) => this.token_error = Some(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn tokens_panel(&self, n: &Network, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let coin = n.coin;
        let hint = if coin == Coin::Sol {
            tr!(
                "Что лежит на адресе кроме монеты сети. Отправить токен можно на вкладке «Отправить»"
            )
        } else if tokens::finds(coin) && self.indexer(coin).is_some() {
            tr!(
                "В переводе предлагаются известные токены и те, что добавили вы. Найденные на адресе сначала проверьте: мусорные токены рассылают нарочно и подделывают названия"
            )
        } else {
            tr!(
                "В переводе предлагаются известные токены и те, что добавили вы. Сама сеть токены адреса не показывает: добавьте свой по адресу контракта"
            )
        };
        let panel = ui::panel(&theme).child(ui::section(tr!("Токены"), hint, &theme));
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
        let panel = match &n.tokens {
            None => panel.child(note(
                tr!("Спрашиваю сеть о токенах").into(),
                theme.muted_foreground,
            )),
            Some(Err(e)) => panel.child(note(e.clone(), theme.danger)),
            Some(Ok(rows)) if rows.is_empty() => panel.child(note(
                tr!("Токенов на адресе нет").into(),
                theme.muted_foreground,
            )),
            Some(Ok(rows)) => panel.children(
                rows.iter()
                    .enumerate()
                    .map(|(ix, r)| self.token_row(ix, r, coin, cx)),
            ),
        };
        if coin == Coin::Sol {
            return panel;
        }
        let Some(input) = self.token_input.clone() else {
            return panel;
        };
        panel
            .child(ui::row(
                tr!("Свой токен"),
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&input)))
                    .child(
                        Button::new("token-add")
                            .outline()
                            .icon(IconName::Plus)
                            .label(tr!("Добавить"))
                            .loading(self.token_busy)
                            .disabled(self.token_busy)
                            .on_click(cx.listener(|this, _, _, cx| this.add_token(cx))),
                    ),
                &theme,
            ))
            .when_some(self.token_error.clone(), |p, e| {
                p.child(note(e, theme.danger))
            })
    }

    fn token_row(&self, ix: usize, r: &Row, coin: Coin, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let amount = if self.config.hide_balances {
            format!("•••• {}", r.symbol)
        } else {
            crate::activity::amount(r.units, r.decimals, &r.symbol)
        };
        let (badge, color) = match r.origin {
            Origin::Known => (tr!("известный"), theme.muted_foreground),
            Origin::Added => (tr!("добавлен вами"), theme.primary),
            Origin::Found => (tr!("найден на адресе"), theme.muted_foreground),
            Origin::Unknown => (tr!("неизвестный"), theme.warning),
        };
        let copy = r.contract.clone();
        let token = Saved {
            contract: r.contract.clone(),
            symbol: r.symbol.clone(),
            decimals: r.decimals,
        };
        let contract = r.contract.clone();
        h_flex()
            .id(("token", ix))
            .h(px(48.))
            .flex_shrink_0()
            .gap_3()
            .px_4()
            .border_t_1()
            .border_color(theme.table_row_border)
            .child(
                div()
                    .w(px(110.))
                    .flex_shrink_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(r.symbol.clone()),
            )
            .child(
                div()
                    .id(("token-contract", ix))
                    .w(px(190.))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(short(&r.contract))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        this.flash(tr!("Адрес контракта скопирован"), cx);
                    })),
            )
            .child(h_flex().flex_1().child(ui::badge(badge, color)))
            .child(
                div()
                    .flex_shrink_0()
                    .text_sm()
                    .font_family(theme.mono_font_family.clone())
                    .child(amount),
            )
            .when(
                coin != Coin::Sol && matches!(r.origin, Origin::Found | Origin::Unknown),
                |d| {
                    d.child(
                        Button::new(("token-keep", ix))
                            .ghost()
                            .small()
                            .icon(IconName::Plus)
                            .label(tr!("В перевод"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.keep_token(token.clone(), cx)
                            })),
                    )
                },
            )
            .when(r.origin == Origin::Added, |d| {
                d.child(
                    Button::new(("token-drop", ix))
                        .ghost()
                        .small()
                        .icon(IconName::Close)
                        .label(tr!("Убрать"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.drop_token(&contract, cx)),
                        ),
                )
            })
    }
}
