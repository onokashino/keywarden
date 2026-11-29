//! Рекомендации на главной: что стоит сделать с этим кошельком прямо сейчас. Каждая
//! выводится из состояния, а не показывается всем подряд; прочитанную можно убрать.

use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_kit::ui;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Act {
    Settings,
    Guide,
    Seed,
    MainNetworks,
    SpendAuth,
}

pub(crate) struct Advice {
    pub id: String,
    pub icon: IconName,
    /// требует внимания (жёлтая), а не просто совет
    pub warn: bool,
    pub title: String,
    pub text: String,
    pub action: Option<(String, Act)>,
    /// убрать нельзя: исчезнет, когда причина уйдёт
    pub sticky: bool,
}

/// Что известно о кошельке: из этого выводятся рекомендации.
#[derive(Default)]
pub(crate) struct Facts<'a> {
    pub tor_failed: bool,
    pub testnet: bool,
    /// `None`: Keywarden ещё не ответил
    pub pin_set: Option<bool>,
    pub spend_auth: Option<bool>,
    pub own_servers: bool,
    /// все балансы получены и равны нулю
    pub empty: bool,
    pub tor_rotates: bool,
    pub wallet: Option<&'a str>,
}

pub(crate) fn advice_for(f: &Facts) -> Vec<Advice> {
    let mut out = vec![];
    let mut add =
        |id: String, icon, warn, title: &str, text: &str, action: Option<(&str, Act)>, sticky| {
            out.push(Advice {
                id,
                icon,
                warn,
                title: title.into(),
                text: text.into(),
                action: action.map(|(l, a)| (l.to_string(), a)),
                sticky,
            })
        };
    if f.tor_failed {
        add(
            "tor".into(),
            IconName::TriangleAlert,
            true,
            tr!("Tor не работает"),
            tr!(
                "Без него кошелёк в сеть не выходит: балансы не обновятся. Проверьте подключение к интернету"
            ),
            Some((tr!("Настройки"), Act::Settings)),
            true,
        );
    }
    if f.testnet {
        add(
            "testnet".into(),
            IconName::Info,
            true,
            tr!("Вы в проверочных сетях"),
            tr!("Монеты здесь не настоящие. Адреса отличаются от адресов настоящих сетей"),
            Some((tr!("К настоящим сетям"), Act::MainNetworks)),
            true,
        );
    }
    if f.spend_auth == Some(false) {
        add(
            "spend-auth".into(),
            IconName::ShieldAlert,
            true,
            tr!("Переводы не защищены PIN"),
            tr!(
                "Сейчас для перевода хватит нажатия в окне подтверждения. С PIN чужой человек за открытым компьютером ничего не отправит"
            ),
            Some((tr!("Включить"), Act::SpendAuth)),
            false,
        );
    }
    if let Some(id) = f.wallet {
        add(
            format!("backup:{id}"),
            IconName::KeyRound,
            false,
            tr!("Проверьте копию сид-фразы"),
            tr!(
                "Если компьютер и база пропадут, кошелёк вернёт только записанная фраза. Сверьте бумагу с экраном"
            ),
            Some((tr!("Показать фразу"), Act::Seed)),
            false,
        );
    }
    if f.pin_set == Some(false) {
        add(
            "pin".into(),
            IconName::Lock,
            false,
            tr!("Задайте PIN в Keywarden"),
            tr!(
                "Тогда показ фразы и переводы подтверждаются коротким PIN, а мастер-пароль вводится реже"
            ),
            None,
            false,
        );
    }
    if !f.own_servers && !f.testnet {
        add(
            "servers".into(),
            IconName::Server,
            false,
            tr!("Балансы спрашиваются у публичных серверов"),
            tr!("Ваш IP они не видят, но адреса видят. Свой узел надёжнее и быстрее"),
            Some((tr!("Серверы"), Act::Settings)),
            false,
        );
    }
    if !f.tor_rotates {
        add(
            "rotate".into(),
            IconName::RefreshCw,
            false,
            tr!("Меняйте личность Tor по расписанию"),
            tr!("Тогда долгие сеансы не идут через одни и те же узлы"),
            Some((tr!("Настройки"), Act::Settings)),
            false,
        );
    }
    if f.empty && !f.testnet {
        add(
            "empty".into(),
            IconName::QrCode,
            false,
            tr!("Кошелёк пуст"),
            tr!(
                "Откройте нужную сеть и покажите отправителю QR-код или адрес. Для пробы без риска есть проверочные сети"
            ),
            Some((tr!("Как получить перевод"), Act::Guide)),
            false,
        );
    }
    out
}

impl WalletWindow {
    pub(crate) fn advice(&self) -> Vec<Advice> {
        let empty = !self.networks.is_empty()
            && self
                .networks
                .iter()
                .all(|n| matches!(&n.balance, Balance::Ready(f) if f.units == 0));
        let test = self.config.testnet;
        let facts = Facts {
            tor_failed: matches!(self.tor_status, crate::tor::Status::Failed(_)),
            testnet: test,
            pin_set: self.prefs.as_ref().map(|p| p.pin_set),
            spend_auth: self.prefs.as_ref().map(|p| p.wallet_spend_auth),
            own_servers: self
                .config
                .servers
                .keys()
                .any(|k| k.ends_with(":test") == test),
            empty,
            tor_rotates: self.config.tor_rotate_minutes > 0,
            wallet: self.selected.as_deref(),
        };
        advice_for(&facts)
            .into_iter()
            .filter(|a| a.sticky || !self.config.dismissed.contains(&a.id))
            .collect()
    }

    fn dismiss(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.config.dismissed.contains(&id) {
            self.config.dismissed.push(id);
            self.config.save();
        }
        cx.notify();
    }

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Settings => self.open_settings(window, cx),
            Act::Guide => self.open_guide(cx),
            Act::Seed => self.open_seed(window, cx),
            Act::MainNetworks => self.set_testnet(false, cx),
            Act::SpendAuth => self.set_spend_auth(true, cx),
        }
    }

    pub(crate) fn advice_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let theme = cx.theme().clone();
        let list = self.advice();
        if list.is_empty() {
            return None;
        }
        Some(
            ui::panel(&theme)
                .flex_shrink_0()
                .child(ui::section(
                    tr!("Рекомендации"),
                    tr!("Что стоит сделать с этим кошельком. Прочитанное можно убрать"),
                    &theme,
                ))
                .children(list.into_iter().map(|a| {
                    let color = if a.warn { theme.warning } else { theme.primary };
                    let id = a.id.clone();
                    h_flex()
                        .gap_3()
                        .px_4()
                        .py_3()
                        .items_start()
                        .border_t_1()
                        .border_color(theme.table_row_border)
                        .child(
                            div()
                                .size(px(30.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_md()
                                .bg(color.opacity(0.12))
                                .child(Icon::new(a.icon).small().text_color(color)),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(a.title),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(a.text),
                                ),
                        )
                        .when_some(a.action, |d, (label, act)| {
                            d.child(
                                Button::new(SharedString::from(format!("act-{}", a.id)))
                                    .outline()
                                    .small()
                                    .label(label)
                                    .on_click(
                                        cx.listener(move |this, _, w, cx| this.act(act, w, cx)),
                                    ),
                            )
                        })
                        .when(!a.sticky, |d| {
                            d.child(
                                Button::new(SharedString::from(format!("dismiss-{id}")))
                                    .ghost()
                                    .small()
                                    .icon(IconName::Close)
                                    .tooltip(tr!("Убрать"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dismiss(id.clone(), cx)
                                    })),
                            )
                        })
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    // без `super::*`: вместе с ним приходит макрос `test` из gpui
    use super::{Facts, advice_for};

    fn ids(f: &Facts) -> Vec<String> {
        advice_for(f).into_iter().map(|a| a.id).collect()
    }

    #[test]
    fn a_tidy_wallet_gets_no_advice() {
        let f = Facts {
            pin_set: Some(true),
            spend_auth: Some(true),
            own_servers: true,
            tor_rotates: true,
            ..Default::default()
        };
        assert!(ids(&f).is_empty());
    }

    #[test]
    fn advice_follows_the_state() {
        let f = Facts {
            tor_failed: true,
            pin_set: Some(false),
            spend_auth: Some(false),
            empty: true,
            wallet: Some("w1"),
            ..Default::default()
        };
        assert_eq!(
            ids(&f),
            [
                "tor",
                "spend-auth",
                "backup:w1",
                "pin",
                "servers",
                "rotate",
                "empty"
            ]
        );
        // пока Keywarden не ответил, про PIN не гадаем
        assert!(!ids(&Facts::default()).contains(&"pin".to_string()));
        // в проверочных сетях про пустой кошелёк и публичные серверы не напоминаем
        let t = ids(&Facts {
            testnet: true,
            empty: true,
            ..Default::default()
        });
        assert_eq!(t, ["testnet", "rotate"]);
    }

    #[test]
    fn warnings_about_tor_and_test_networks_cannot_be_dismissed() {
        let all = advice_for(&Facts {
            tor_failed: true,
            testnet: true,
            ..Default::default()
        });
        assert!(all.iter().filter(|a| a.sticky).count() == 2);
    }
}
