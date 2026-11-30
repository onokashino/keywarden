//! Рекомендации на главной: только то, что касается сохранности денег или мешает работе.
//! Каждая выводится из состояния кошелька; прочитанную можно убрать. Советы «как лучше»
//! живут в справке.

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
    pub spend_auth: Option<bool>,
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
            tr!("Вы в Testnet"),
            tr!("Монеты здесь не настоящие. Адреса отличаются от адресов Mainnet"),
            Some((tr!("В Mainnet"), Act::MainNetworks)),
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
    out
}

impl WalletWindow {
    pub(crate) fn advice(&self) -> Vec<Advice> {
        let facts = Facts {
            tor_failed: matches!(self.tor_status, crate::tor::Status::Failed(_)),
            testnet: self.config.testnet,
            spend_auth: self.prefs.as_ref().map(|p| p.wallet_spend_auth),
            // у кошелька для наблюдения сид-фразы нет: сверять нечего
            wallet: self.selected.as_deref().filter(|_| !self.watch_wallet()),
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
            spend_auth: Some(true),
            ..Default::default()
        };
        assert!(ids(&f).is_empty());
        // пока Keywarden не ответил, про PIN перед переводом не гадаем
        assert!(ids(&Facts::default()).is_empty());
    }

    #[test]
    fn advice_follows_the_state() {
        let f = Facts {
            tor_failed: true,
            testnet: true,
            spend_auth: Some(false),
            wallet: Some("w1"),
        };
        assert_eq!(ids(&f), ["tor", "testnet", "spend-auth", "backup:w1"]);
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
