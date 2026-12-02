//! Настройки кошелька: какие сети показывать и через какие серверы, Tor, безопасность.

use crate::chains;
use crate::shell::hug;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{Prefs, Request, Response};
use keywarden_core::model::{EntryPatch, FieldSet};
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::client;
use keywarden_kit::ui;

pub(crate) struct SettingsForm {
    /// открытый раздел настроек
    tab: usize,
    servers: Vec<(Coin, Entity<InputState>)>,
    /// свои серверы истории: только у сетей, где история идёт не с ноды
    history: Vec<(Coin, Entity<InputState>)>,
    /// что сказать после «Сохранить»: текст и удача ли это
    note: Option<(String, bool)>,
    /// название открытого кошелька
    title: Entity<InputState>,
    /// «Удалить кошелёк» нажато: ждём подтверждения
    deleting: bool,
}

/// Сколько разделов в настройках.
const TABS: usize = 6;

impl SettingsForm {
    /// Следующий раздел по кругу (Ctrl+Tab).
    pub(crate) fn next_tab(&mut self) {
        self.tab = (self.tab + 1) % TABS;
        self.note = None;
        self.deleting = false;
    }
}

const SEED_SECONDS: [u64; 3] = [15, 30, 60];
/// Через сколько минут простоя хранилище блокируется; 0: не блокировать.
const AUTOLOCK_MINUTES: [u64; 4] = [0, 5, 15, 60];

impl WalletWindow {
    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let test = self.config.testnet;
        let servers = Coin::ALL
            .into_iter()
            .filter(|c| !test || chains::test_network(*c).is_some())
            .map(|coin| {
                let own = self
                    .config
                    .servers
                    .get(&chains::server_key(coin, test))
                    .cloned();
                let input = cx.new(|cx| {
                    let mut s =
                        InputState::new(window, cx).placeholder(chains::default_server(coin, test));
                    if let Some(own) = own {
                        s.set_value(own, window, cx);
                    }
                    s
                });
                (coin, input)
            })
            .collect();
        let history = [Coin::Eth, Coin::Bnb, Coin::Sol, Coin::Tron]
            .into_iter()
            .map(|coin| {
                let own = self
                    .config
                    .history_servers
                    .get(&chains::server_key(coin, test))
                    .cloned();
                let default = crate::activity::source(coin, test)
                    .map_or_else(|| tr!("открытого сервера нет").to_string(), str::to_string);
                let input = cx.new(|cx| {
                    let mut s = InputState::new(window, cx).placeholder(default);
                    if let Some(own) = own {
                        s.set_value(own, window, cx);
                    }
                    s
                });
                (coin, input)
            })
            .collect();
        // раздел сохраняется, когда страница собирается заново (смена режима сетей)
        let tab = match &self.page {
            Page::Settings(form) => form.tab,
            _ => 0,
        };
        let name = self.wallet_title();
        let title = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(tr!("Название кошелька"));
            s.set_value(name, window, cx);
            s
        });
        self.page = Page::Settings(SettingsForm {
            tab,
            servers,
            history,
            note: None,
            title,
            deleting: false,
        });
        cx.notify();
    }

    fn save_servers(&mut self, cx: &mut Context<Self>) {
        let Page::Settings(form) = &mut self.page else {
            return;
        };
        // серверы другого режима (настоящие или тестовые сети) остаются как были
        let test = self.config.testnet;
        let mut servers = self.config.servers.clone();
        for (coin, input) in &form.servers {
            let key = chains::server_key(*coin, test);
            let url = input.read(cx).value().trim().to_string();
            if url.is_empty() {
                servers.remove(&key);
                continue;
            }
            if !chains::server_ok(*coin, &url) {
                form.note = Some((
                    tr!(
                        "{network}: адрес сервера начинается с https:// или http://, у Electrum с ssl:// или tcp://",
                        network = coin.label()
                    ),
                    false,
                ));
                cx.notify();
                return;
            }
            servers.insert(key, url);
        }
        let mut history = self.config.history_servers.clone();
        for (coin, input) in &form.history {
            let key = chains::server_key(*coin, test);
            let url = input.read(cx).value().trim().to_string();
            if url.is_empty() {
                history.remove(&key);
            } else if url.starts_with("https://") || url.starts_with("http://") {
                history.insert(key, url);
            } else {
                form.note = Some((
                    tr!(
                        "{network}: адрес сервера истории начинается с https:// или http://",
                        network = coin.label()
                    ),
                    false,
                ));
                cx.notify();
                return;
            }
        }
        form.note = Some((tr!("Сохранено, балансы спрашиваются заново").into(), true));
        self.config.servers = servers;
        self.config.history_servers = history;
        self.config.save();
        self.fetch_all(true, cx);
        cx.notify();
    }

    fn show_network(&mut self, coin: Coin, on: bool, cx: &mut Context<Self>) {
        self.config.hidden.retain(|h| h != coin.id());
        if !on {
            self.config.hidden.push(coin.id().into());
        }
        self.config.save();
        // список сетей другой: прежние ответы больше не к месту
        self.epoch += 1;
        self.rebuild_networks(cx);
    }

    fn rename_wallet(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Page::Settings(form)) = (self.selected.clone(), &self.page) else {
            return;
        };
        let title = form.title.read(cx).value().trim().to_string();
        if title.is_empty() || title == self.wallet_title() {
            return;
        }
        let patch = EntryPatch {
            set: vec![FieldSet::new("Title", title)],
            ..Default::default()
        };
        self.tasks.push(client::call(
            cx,
            Request::Update { id, patch },
            |this, res, cx| match res {
                Ok(_) => {
                    this.flash(tr!("Кошелёк переименован"), cx);
                    this.load(cx);
                }
                Err(e) => this.flash(e.message(), cx),
            },
        ));
    }

    /// Убрать кошелёк из хранилища. Монеты остаются в сети: доступ к ним даёт сид-фраза.
    fn delete_wallet(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        self.tasks.push(client::call(
            cx,
            Request::Delete { id },
            |this, res, cx| match res {
                Ok(_) => {
                    this.page = Page::Wallet;
                    this.selected = None;
                    this.flash(tr!("Кошелёк удалён: запись лежит в корзине хранилища"), cx);
                    this.load(cx);
                }
                Err(e) => this.flash(e.message(), cx),
            },
        ));
    }

    fn set_autolock(&mut self, minutes: u64, cx: &mut Context<Self>) {
        let Some(mut prefs) = self.prefs.clone() else {
            return;
        };
        prefs.autolock_minutes = minutes;
        self.save_prefs(prefs, cx);
    }

    /// Настройка Keywarden на этом компьютере: PIN или мастер-пароль перед переводом.
    pub(crate) fn set_spend_auth(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(mut prefs) = self.prefs.clone() else {
            return;
        };
        prefs.wallet_spend_auth = on;
        self.save_prefs(prefs, cx);
    }

    fn save_prefs(&mut self, prefs: Prefs, cx: &mut Context<Self>) {
        self.tasks.push(client::call(
            cx,
            Request::Prefs { set: Some(prefs) },
            |this, res, cx| {
                if let Ok(Response::Prefs { prefs }) = res {
                    this.prefs = Some(*prefs);
                    cx.notify();
                }
            },
        ));
    }

    /// Переключить тестовые сети из настроек: поля серверов у режимов свои.
    fn switch_testnet(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.set_testnet(on, cx);
        self.open_settings(window, cx);
    }

    fn new_identity(&mut self, cx: &mut Context<Self>) {
        self.tor.new_identity();
        if let Page::Settings(form) = &mut self.page {
            form.note = None;
        }
        self.fetch_all(true, cx);
    }

    pub(crate) fn settings_page(&self, form: &SettingsForm, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (dot, tor) = self.tor_text(&theme);
        let networks = ui::panel(&theme)
            .child(ui::section(
                tr!("Сети и серверы"),
                tr!("Выключенная сеть не показывается и не опрашивается. Пустое поле: сервер по умолчанию"),
                &theme,
            ))
            .children(form.servers.iter().map(|(coin, input)| {
                let coin = *coin;
                ui::row(
                    coin.label(),
                    h_flex()
                        .gap_3()
                        .child(
                            Switch::new(SharedString::from(format!("show-{}", coin.id())))
                                .checked(self.visible(coin))
                                .on_change(cx.listener(move |this, v: &bool, _, cx| {
                                    this.show_network(coin, *v, cx)
                                })),
                        )
                        .child(div().flex_1().min_w_0().child(Input::new(input)))
                        .child(
                            div()
                                .w(px(110.))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(chains::server_kind(coin)),
                        ),
                    &theme,
                )
            }))
            .child(
                div().border_t_1().border_color(theme.table_row_border).child(ui::section(
                tr!("Серверы истории"),
                tr!("Историю и список токенов этих сетей отдаёт не нода, а сервер-обозреватель. Свой сервер должен быть того же вида"),
                &theme,
            )),
            )
            .children(form.history.iter().map(|(coin, input)| {
                ui::row(
                    coin.label(),
                    h_flex()
                        .gap_3()
                        .child(div().flex_1().min_w_0().child(Input::new(input)))
                        .child(
                            div()
                                .w(px(110.))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(match coin {
                                    Coin::Eth => "Blockscout",
                                    Coin::Bnb => "3xpl",
                                    Coin::Sol => "Solana RPC",
                                    _ => "TronGrid",
                                }),
                        ),
                    &theme,
                )
            }))
            .child(
                ui::footer(&theme)
                    .when_some(form.note.clone(), |d, (text, ok)| {
                        d.child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(if ok { theme.success } else { theme.danger })
                                .child(text),
                        )
                    })
                    .child(
                        Button::new("save-servers")
                            .primary()
                            .icon(IconName::Save)
                            .label(tr!("Сохранить серверы"))
                            .on_click(cx.listener(|this, _, _, cx| this.save_servers(cx))),
                    ),
            );
        let test_panel = ui::panel(&theme)
            .child(ui::section(
                tr!("Режим и список"),
                tr!("В Testnet монеты ничего не стоят, их бесплатно раздают краны: удобно для пробы без риска"),
                &theme,
            ))
            .child(ui::row(
                tr!("Режим"),
                Switch::new("testnet")
                    .checked(self.config.testnet)
                    .label(tr!("Работать в Testnet"))
                    .on_change(cx.listener(|this, v: &bool, w, cx| this.switch_testnet(*v, w, cx))),
                &theme,
            ))
            .child(ui::row(
                tr!("Пустые сети"),
                Switch::new("show-empty")
                    .checked(self.config.show_empty)
                    .label(tr!("Показывать в списке и сети без монет"))
                    .on_change(cx.listener(|this, v: &bool, _, cx| {
                        this.config.show_empty = *v;
                        this.config.save();
                        cx.notify();
                    })),
                &theme,
            ));
        // с какой скорости начинает форма перевода: в самой форме её можно сменить
        let speed_row = |label: &'static str,
                         id: &'static str,
                         names: [&'static str; 3],
                         now: usize,
                         set: fn(&mut Self, usize),
                         cx: &mut Context<Self>| {
            ui::row(
                label,
                hug(ui::segmented(
                    id,
                    names.iter().map(|n| (None, n.to_string())).collect(),
                    now.min(2),
                    cx,
                    move |this, ix, _, cx| {
                        set(this, ix);
                        this.config.save();
                        cx.notify();
                    },
                )),
                &theme,
            )
        };
        let frozen: usize = self.config.frozen.values().map(Vec::len).sum();
        let transfers = ui::panel(&theme)
            .child(ui::section(
                tr!("Переводы"),
                tr!("С какой скорости начинает форма перевода. В самой форме её всегда можно сменить"),
                &theme,
            ))
            .child(speed_row(
                "Bitcoin, Litecoin, Dogecoin",
                "default-speed",
                [tr!("За сутки"), tr!("За час"), tr!("Следующий блок")],
                self.config.send_speed,
                |this, ix| this.config.send_speed = ix,
                cx,
            ))
            .child(speed_row(
                "Ethereum, BNB Chain",
                "default-gas",
                [tr!("Не спеша"), tr!("Обычно"), tr!("Быстро")],
                self.config.evm_speed,
                |this, ix| this.config.evm_speed = ix,
                cx,
            ))
            .child(speed_row(
                "Solana",
                "default-priority",
                [tr!("Без доплаты"), tr!("Выше"), tr!("Высокий")],
                self.config.sol_priority,
                |this, ix| this.config.sol_priority = ix,
                cx,
            ))
            .child(ui::row(
                tr!("Замороженные монеты"),
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(if frozen == 0 {
                                tr!("нет").to_string()
                            } else {
                                tr!("во всех кошельках: {n}", n = frozen)
                            }),
                    )
                    .when(frozen > 0, |d| {
                        d.child(
                            Button::new("unfreeze-all")
                                .outline()
                                .label(tr!("Разморозить все"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.config.frozen.clear();
                                    this.config.save();
                                    cx.notify();
                                })),
                        )
                    }),
                &theme,
            ));
        let tor_panel = ui::panel(&theme)
            .child(ui::section(
                "Tor",
                tr!("Кошелёк выходит в сеть только через Tor. О каждом адресе сервер спрашивается отдельной цепочкой"),
                &theme,
            ))
            .child(ui::row(
                tr!("Состояние"),
                h_flex()
                    .gap_2()
                    .text_sm()
                    .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(dot))
                    .child(tor),
                &theme,
            ))
            .child(ui::row(
                tr!("Личность"),
                h_flex()
                    .gap_3()
                    .child(
                        Button::new("new-identity")
                            .outline()
                            .icon(IconName::RefreshCw)
                            .label(tr!("Новая личность"))
                            .on_click(cx.listener(|this, _, _, cx| this.new_identity(cx))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr!("Все следующие запросы пойдут новыми цепочками")),
                    ),
                &theme,
            ));
        let privacy = ui::panel(&theme)
            .child(ui::section(
                tr!("Сторонние серверы"),
                tr!("Ноды сетей нужны всегда. Серверы-обозреватели нужны только для истории и поиска токенов: им виден адрес, о котором вы спрашиваете"),
                &theme,
            ))
            .child(ui::row(
                tr!("История и токены"),
                Switch::new("indexers")
                    .checked(self.config.indexers)
                    .label(tr!("Спрашивать серверы-обозреватели"))
                    .on_change(cx.listener(|this, v: &bool, _, cx| {
                        this.config.indexers = *v;
                        this.config.save();
                        // прежние ответы и ошибки больше не к месту
                        for n in &mut this.networks {
                            n.activity = None;
                            n.tokens = None;
                        }
                        cx.notify();
                    })),
                &theme,
            ))
            .child(ui::row(
                tr!("Суммы"),
                Switch::new("hide-balances")
                    .checked(self.config.hide_balances)
                    .label(tr!("Скрывать балансы на экране"))
                    .on_change(cx.listener(|this, _: &bool, _, cx| this.toggle_balances(cx))),
                &theme,
            ))
            .child({
                use keywarden_core::capture;
                let hidden = match self.capture.get() {
                    Some(hidden) => hidden,
                    None => {
                        let hidden = capture::enabled("keywarden-wallet");
                        self.capture.set(Some(hidden));
                        hidden
                    }
                };
                ui::row(
                    tr!("Запись экрана"),
                    Switch::new("capture")
                        .checked(hidden)
                        .disabled(capture::support() == capture::Support::None)
                        .label(capture::hint())
                        .on_change(cx.listener(|this, on: &bool, window, cx| {
                            match capture::set("keywarden-wallet", *on) {
                                Ok(()) => ui::hide_from_capture(window, *on),
                                Err(e) => this.flash(tr!("Не удалось: {e}", e = e), cx),
                            }
                            this.capture.set(None);
                            cx.notify();
                        })),
                    &theme,
                )
            });
        const ROTATE: [u64; 4] = [0, 10, 30, 60];
        const REFRESH: [u64; 3] = [0, 5, 15];
        let minutes = |m: &u64| {
            (
                None,
                if *m == 0 {
                    tr!("вручную").to_string()
                } else {
                    tr!("{n} мин", n = m)
                },
            )
        };
        // язык общий с основной программой: лежит рядом с её настройками
        let langs = keywarden_core::i18n::languages();
        let codes: Vec<&'static str> = langs.iter().map(|(c, _)| *c).collect();
        let mut names = vec![(None, tr!("Как в системе").to_string())];
        names.extend(langs.iter().map(|(_, n)| (None, n.to_string())));
        let language = ui::panel(&theme)
            .child(ui::section(
                tr!("Язык"),
                tr!("Меняется сразу, перезапуск не нужен"),
                &theme,
            ))
            .child(ui::row(
                tr!("Язык интерфейса"),
                hug(ui::segmented(
                    "language",
                    names,
                    keywarden_core::i18n::saved()
                        .map_or(0, |c| 1 + codes.iter().position(|x| *x == c).unwrap_or(0)),
                    cx,
                    move |this, ix, _, cx| match keywarden_core::i18n::save(
                        ix.checked_sub(1).map(|i| codes[i]),
                    ) {
                        Ok(()) => cx.refresh_windows(),
                        Err(e) => this.flash(e.to_string(), cx),
                    },
                )),
                &theme,
            ));
        let fiat_codes: Vec<&'static str> = crate::rates::FIATS.iter().map(|(c, _)| *c).collect();
        let mut fiat_names = vec![(None, tr!("Выкл").to_string())];
        fiat_names.extend(fiat_codes.iter().map(|c| (None, c.to_uppercase())));
        let fiat_now = fiat_codes
            .iter()
            .position(|c| *c == self.config.fiat)
            .map_or(0, |i| i + 1);
        let money = ui::panel(&theme)
            .child(ui::section(
                tr!("Стоимость"),
                tr!("Сколько стоят монеты в обычных деньгах. Курсы спрашиваются одним запросом на все сети, через Tor: по нему не видно, что у вас есть"),
                &theme,
            ))
            .child(ui::row(
                tr!("Показывать в"),
                hug(ui::segmented(
                    "fiat",
                    fiat_names,
                    fiat_now,
                    cx,
                    move |this, ix, _, cx| {
                        this.config.fiat = ix
                            .checked_sub(1)
                            .map(|i| fiat_codes[i].to_string())
                            .unwrap_or_default();
                        this.config.save();
                        cx.notify();
                    },
                )),
                &theme,
            ));
        let rotation = ui::panel(&theme)
            .child(ui::section(
                tr!("Обновление и ротация"),
                tr!("Что кошелёк делает сам, без нажатий"),
                &theme,
            ))
            .child(ui::row(
                tr!("Балансы"),
                hug(ui::segmented(
                    "refresh-minutes",
                    REFRESH.iter().map(minutes).collect(),
                    REFRESH
                        .iter()
                        .position(|m| *m == self.config.refresh_minutes)
                        .unwrap_or(0),
                    cx,
                    |this, ix, _, cx| {
                        this.config.refresh_minutes = REFRESH[ix];
                        this.config.save();
                        cx.notify();
                    },
                )),
                &theme,
            ))
            .child(ui::row(
                tr!("Личность Tor"),
                hug(ui::segmented(
                    "rotate-minutes",
                    ROTATE.iter().map(minutes).collect(),
                    ROTATE
                        .iter()
                        .position(|m| *m == self.config.tor_rotate_minutes)
                        .unwrap_or(0),
                    cx,
                    |this, ix, _, cx| {
                        this.config.tor_rotate_minutes = ROTATE[ix];
                        this.config.save();
                        cx.notify();
                    },
                )),
                &theme,
            ))
            .child(ui::row(
                tr!("Адрес получения"),
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!(
                        "У Bitcoin, Litecoin и Dogecoin меняется сам после каждого поступления"
                    )),
                &theme,
            ));
        let spend_auth = self.prefs.as_ref().map(|p| p.wallet_spend_auth);
        let autolock = self.prefs.as_ref().map(|p| p.autolock_minutes);
        let wallet = self.selected.is_some().then(|| {
            ui::panel(&theme)
                .child(ui::section(
                    tr!("Этот кошелёк"),
                    tr!("Название видно только вам. Удаление убирает запись из хранилища, монеты остаются в сети"),
                    &theme,
                ))
                .child(ui::row(
                    tr!("Название"),
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(Input::new(&form.title)))
                        .child(
                            Button::new("wallet-rename")
                                .outline()
                                .label(tr!("Переименовать"))
                                .on_click(cx.listener(|this, _, _, cx| this.rename_wallet(cx))),
                        ),
                    &theme,
                ))
                .child(ui::row(
                    tr!("Цвет и значок"),
                    self.look_editor(&self.look(&self.selected.clone().unwrap_or_default()), &theme, cx),
                    &theme,
                ))
                .child(ui::row(
                    tr!("Удаление"),
                    if form.deleting {
                        v_flex()
                            .gap_2()
                            .child(div().text_sm().text_color(theme.danger).child(tr!(
                                "Без записанной сид-фразы доступ к монетам пропадёт. Удалить?"
                            )))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("wallet-delete-yes")
                                            .danger()
                                            .label(tr!("Удалить кошелёк"))
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.delete_wallet(cx)),
                                            ),
                                    )
                                    .child(
                                        Button::new("wallet-delete-no")
                                            .outline()
                                            .label(tr!("Отмена"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Page::Settings(form) = &mut this.page {
                                                    form.deleting = false;
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            )
                    } else {
                        v_flex().child(hug(Button::new("wallet-delete")
                            .outline()
                            .icon(IconName::Trash)
                            .label(tr!("Удалить кошелёк"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Page::Settings(form) = &mut this.page {
                                    form.deleting = true;
                                }
                                cx.notify();
                            }))))
                    },
                    &theme,
                ))
        });
        let seconds = SEED_SECONDS
            .iter()
            .position(|s| *s == self.config.seed_seconds)
            .unwrap_or(1);
        let security = ui::panel(&theme)
            .child(ui::section(
                tr!("Безопасность"),
                tr!("Ключи и сид-фразы хранит Keywarden. Кошелёк получает их на экран только после PIN или мастер-пароля"),
                &theme,
            ))
            .when_some(spend_auth, |p, on| {
                p.child(ui::row(
                    tr!("Перед переводом"),
                    Switch::new("spend-auth")
                        .checked(on)
                        .label(tr!("Просить PIN или мастер-пароль"))
                        .on_change(cx.listener(|this, v: &bool, _, cx| {
                            this.set_spend_auth(*v, cx)
                        })),
                    &theme,
                ))
            })
            .when_some(autolock, |p, minutes| {
                p.child(ui::row(
                    tr!("Блокировка при простое"),
                    hug(ui::segmented(
                        "autolock",
                        AUTOLOCK_MINUTES
                            .iter()
                            .map(|m| {
                                (
                                    None,
                                    if *m == 0 {
                                        tr!("Выкл").to_string()
                                    } else {
                                        tr!("{n} мин", n = m)
                                    },
                                )
                            })
                            .collect(),
                        // своё значение из основной программы: ни одна кнопка не выбрана
                        AUTOLOCK_MINUTES
                            .iter()
                            .position(|m| *m == minutes)
                            .unwrap_or(usize::MAX),
                        cx,
                        |this, ix, _, cx| this.set_autolock(AUTOLOCK_MINUTES[ix], cx),
                    )),
                    &theme,
                ))
            })
            .child(ui::row(
                tr!("Сид-фраза на экране"),
                hug(ui::segmented(
                    "seed-seconds",
                    SEED_SECONDS
                        .iter()
                        .map(|s| (None, tr!("{n} с", n = s)))
                        .collect(),
                    seconds,
                    cx,
                    |this, ix, _, cx| {
                        this.config.seed_seconds = SEED_SECONDS[ix];
                        this.config.save();
                        cx.notify();
                    },
                )),
                &theme,
            ))
            .child(ui::row(
                "Keywarden",
                hug(Button::new("lock-now")
                    .outline()
                    .icon(IconName::Lock)
                    .label(tr!("Заблокировать сейчас"))
                    .on_click(cx.listener(|this, _, _, cx| this.lock(cx)))),
                &theme,
            ));
        // разделы слева: одна длинная страница читалась как каша
        let tabs = [
            (IconName::Settings, tr!("Общие")),
            (IconName::Wallet, tr!("Кошелёк")),
            (IconName::Server, tr!("Сети")),
            (IconName::ExternalLink, tr!("Переводы")),
            (IconName::Globe, tr!("Приватность")),
            (IconName::Shield, tr!("Безопасность")),
        ];
        let tab = form.tab.min(tabs.len() - 1);
        let nav = v_flex()
            .w(px(190.))
            .flex_shrink_0()
            .gap_1()
            .p_3()
            .border_r_1()
            .border_color(theme.border)
            .children(tabs.into_iter().enumerate().map(|(ix, (icon, name))| {
                let on = ix == tab;
                h_flex()
                    .id(("settings-tab", ix))
                    .h(px(34.))
                    .gap_2p5()
                    .px_2p5()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .when(on, |d| {
                        d.bg(theme.secondary)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                    })
                    .when(!on, |d| {
                        d.text_color(theme.muted_foreground)
                            .hover(|d| d.bg(theme.secondary.opacity(0.5)))
                    })
                    .child(
                        gpui_kit::component::Icon::new(icon)
                            .small()
                            .text_color(if on {
                                theme.primary
                            } else {
                                theme.muted_foreground
                            }),
                    )
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Page::Settings(form) = &mut this.page {
                            form.tab = ix;
                            form.note = None;
                            form.deleting = false;
                        }
                        cx.notify();
                    }))
            }));
        let body = v_flex().p_6().gap_6().map(|d| match tab {
            0 => d.child(language).child(money).child(rotation),
            1 => d.children(wallet).child(self.storage_panel(cx)),
            2 => d.child(test_panel).child(networks),
            3 => d.child(transfers),
            4 => d.child(tor_panel).child(privacy),
            _ => d.child(security),
        });
        v_flex()
            .size_full()
            .child(Self::page_head(
                IconName::Settings,
                tr!("Настройки кошелька").into(),
                tr!("Сети, серверы, Tor и безопасность на этом компьютере").into(),
                Button::new("settings-back")
                    .outline()
                    .icon(IconName::ArrowLeft)
                    .label(tr!("К кошельку"))
                    .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                &theme,
            ))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(nav.h_full())
                    .child(
                        div()
                            .id("settings-scroll")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .child(body),
                    ),
            )
            .into_any_element()
    }
}
