//! Настройки кошелька: какие сети показывать и через какие серверы, Tor, безопасность.

use crate::chains;
use crate::shell::hug;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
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
    servers: Vec<(Coin, Entity<InputState>)>,
    /// что сказать после «Сохранить»: текст и удача ли это
    note: Option<(String, bool)>,
    /// название открытого кошелька
    title: Entity<InputState>,
    /// «Удалить кошелёк» нажато: ждём подтверждения
    deleting: bool,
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
        let name = self.wallet_title();
        let title = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(tr!("Название кошелька"));
            s.set_value(name, window, cx);
            s
        });
        self.page = Page::Settings(SettingsForm {
            servers,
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
        form.note = Some((tr!("Сохранено, балансы спрашиваются заново").into(), true));
        self.config.servers = servers;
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
                tr!("Тестовые сети"),
                tr!("Для пробы без риска: монеты там ничего не стоят, их бесплатно раздают краны"),
                &theme,
            ))
            .child(ui::row(
                tr!("Режим"),
                Switch::new("testnet")
                    .checked(self.config.testnet)
                    .label(tr!("Работать в тестовых сетях"))
                    .on_change(cx.listener(|this, v: &bool, w, cx| this.switch_testnet(*v, w, cx))),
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
                tr!("Суммы"),
                Switch::new("hide-balances")
                    .checked(self.config.hide_balances)
                    .label(tr!("Скрывать балансы на экране"))
                    .on_change(cx.listener(|this, _: &bool, _, cx| this.toggle_balances(cx))),
                &theme,
            ))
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
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .p_6()
                            .gap_6()
                            .child(self.storage_panel(cx))
                            .children(wallet)
                            .child(test_panel)
                            .child(networks)
                            .child(tor_panel)
                            .child(rotation)
                            .child(security)
                            .child(language),
                    ),
            )
            .into_any_element()
    }
}
