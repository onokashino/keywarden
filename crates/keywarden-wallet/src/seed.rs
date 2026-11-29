//! Показ сид-фразы: только после PIN или мастер-пароля и ненадолго.

use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{KeySpec, Request, Response};
use keywarden_core::secret::Secret;
use keywarden_core::{tr, wallet};
use keywarden_kit::client::{self, CallError};
use keywarden_kit::ui;
use std::time::Duration;

#[derive(PartialEq)]
enum Stage {
    Checking,
    Auth,
    Shown,
}

pub(crate) struct SeedView {
    stage: Stage,
    input: Entity<InputState>,
    use_pin: bool,
    error: Option<String>,
    words: Vec<String>,
    passphrase: Option<Secret>,
    show_passphrase: bool,
    /// сколько секунд фраза ещё на экране
    left: u64,
    note: Option<String>,
    busy: bool,
    _sub: Subscription,
}

impl Drop for SeedView {
    fn drop(&mut self) {
        for w in self.words.iter_mut() {
            zeroize::Zeroize::zeroize(w);
        }
    }
}

impl WalletWindow {
    pub(crate) fn open_seed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.seed_auth(cx);
            }
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.page = Page::Seed(SeedView {
            stage: Stage::Checking,
            input,
            use_pin: self.prefs.as_ref().is_some_and(|p| p.pin_set),
            error: None,
            words: vec![],
            passphrase: None,
            show_passphrase: false,
            left: 0,
            note: None,
            busy: false,
            _sub: sub,
        });
        self.seed_reveal(cx);
    }

    /// Попросить фразу у Keywarden. Без недавнего PIN или мастер-пароля он её не отдаст.
    fn seed_reveal(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let seconds = self.config.seed_seconds;
        let req = Request::Get { id, reveal: true };
        self.tasks.push(client::call(cx, req, move |this, res, cx| {
            let Page::Seed(view) = &mut this.page else {
                return;
            };
            view.busy = false;
            match res {
                Ok(Response::Entry { entry }) => {
                    let field = |name: &str| entry.fields.iter().find(|f| f.name == name);
                    match field(wallet::SEED) {
                        None => view.error = Some(tr!("в записи нет сид-фразы").into()),
                        Some(f) => match &f.value {
                            // значение скрыто: нужно подтверждение
                            None => view.stage = Stage::Auth,
                            Some(v) => {
                                view.words =
                                    v.expose().split_whitespace().map(String::from).collect();
                                view.passphrase = field(wallet::PASSPHRASE)
                                    .and_then(|f| f.value.clone())
                                    .filter(|p| !p.expose().is_empty());
                                view.left = seconds;
                                view.stage = Stage::Shown;
                                this.seed_countdown(cx);
                            }
                        },
                    }
                }
                Ok(_) => {}
                Err(e) => view.error = Some(e.message()),
            }
            cx.notify();
        }));
    }

    /// Фраза уходит с экрана сама: забытое открытое окно не должно её показывать.
    fn seed_countdown(&mut self, cx: &mut Context<Self>) {
        self.tasks.push(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let go_on = this.update(cx, |this, cx| {
                    let Page::Seed(view) = &mut this.page else {
                        return false;
                    };
                    view.left = view.left.saturating_sub(1);
                    if view.left == 0 {
                        this.back(cx);
                        return false;
                    }
                    cx.notify();
                    true
                });
                if !go_on.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    pub(crate) fn seed_auth(&mut self, cx: &mut Context<Self>) {
        let Page::Seed(view) = &mut self.page else {
            return;
        };
        let text = view.input.read(cx).value().to_string();
        if text.is_empty() || view.busy {
            return;
        }
        view.busy = true;
        view.error = None;
        let secret = Secret::new(text);
        let req = if view.use_pin {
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
        self.tasks.push(client::call(cx, req, |this, res, cx| {
            match res {
                Ok(_) => return this.seed_reveal(cx),
                Err(e) => {
                    if let Page::Seed(view) = &mut this.page {
                        view.busy = false;
                        view.error = Some(match e {
                            CallError::WrongKey(m) | CallError::Daemon(m) => m,
                            e => e.message(),
                        });
                    }
                }
            }
            cx.notify();
        }));
        cx.notify();
    }

    /// Скопировать фразу через Keywarden: буфер помечен для менеджеров истории и очистится сам.
    fn seed_copy(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let req = Request::Copy {
            id,
            field: wallet::SEED.into(),
        };
        self.tasks.push(client::call(cx, req, |this, res, cx| {
            if let Page::Seed(view) = &mut this.page {
                view.note = Some(match res {
                    Ok(_) => tr!("Скопировано, буфер очистится через 10 секунд").into(),
                    Err(e) => e.message(),
                });
                cx.notify();
            }
        }));
    }

    pub(crate) fn seed_page(&self, view: &SeedView, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let pin_set = self.prefs.as_ref().is_some_and(|p| p.pin_set);
        let panel = match view.stage {
            Stage::Checking => ui::panel(&theme).child(ui::section(
                tr!("Сид-фраза"),
                tr!("Спрашиваю Keywarden"),
                &theme,
            )),
            Stage::Auth => ui::panel(&theme)
                .child(ui::section(
                    tr!("Подтвердите, что это вы"),
                    tr!("Фразу Keywarden показывает только после PIN или мастер-пароля"),
                    &theme,
                ))
                .when(pin_set, |p| {
                    p.child(ui::row(
                        tr!("Чем подтвердить"),
                        ui::segmented(
                            "auth-kind",
                            vec![
                                (None, "PIN".to_string()),
                                (None, tr!("Мастер-пароль").to_string()),
                            ],
                            usize::from(!view.use_pin),
                            cx,
                            |this, ix, _, cx| {
                                if let Page::Seed(view) = &mut this.page {
                                    view.use_pin = ix == 0;
                                    view.error = None;
                                    cx.notify();
                                }
                            },
                        ),
                        &theme,
                    ))
                })
                .child(ui::row(
                    if view.use_pin {
                        "PIN"
                    } else {
                        tr!("Мастер-пароль")
                    },
                    Input::new(&view.input),
                    &theme,
                ))
                .child(
                    ui::footer(&theme)
                        .when_some(view.error.clone(), |d, e| {
                            d.child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(theme.danger)
                                    .child(e),
                            )
                        })
                        .child(
                            Button::new("seed-cancel")
                                .outline()
                                .label(tr!("Отмена"))
                                .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                        )
                        .child(
                            Button::new("seed-auth")
                                .primary()
                                .icon(IconName::LockOpen)
                                .label(tr!("Показать фразу"))
                                .loading(view.busy)
                                .disabled(view.busy)
                                .on_click(cx.listener(|this, _, _, cx| this.seed_auth(cx))),
                        ),
                ),
            Stage::Shown => ui::panel(&theme)
                .child(ui::section(
                    tr!("Сид-фраза"),
                    tr!("Никому не показывайте и не вводите на сайтах: этими словами тратятся деньги"),
                    &theme,
                ))
                .child(
                    div()
                        .p_4()
                        .border_t_1()
                        .border_color(theme.table_row_border)
                        .child(ui::word_grid(&view.words, |_| false, &theme)),
                )
                .when_some(view.passphrase.clone(), |p, pass| {
                    let shown = view.show_passphrase;
                    p.child(ui::row(
                        "Passphrase",
                        h_flex()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_family(theme.mono_font_family.clone())
                                    .child(if shown {
                                        pass.expose().to_string()
                                    } else {
                                        "••••••••".to_string()
                                    }),
                            )
                            .child(
                                Button::new("pass-eye")
                                    .ghost()
                                    .small()
                                    .icon(if shown {
                                        IconName::EyeOff
                                    } else {
                                        IconName::Eye
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Page::Seed(view) = &mut this.page {
                                            view.show_passphrase = !view.show_passphrase;
                                            cx.notify();
                                        }
                                    })),
                            ),
                        &theme,
                    ))
                })
                .child(
                    ui::footer(&theme)
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(match &view.note {
                                    Some(n) => n.clone(),
                                    None => tr!("Скроется через {n} с", n = view.left),
                                }),
                        )
                        .child(
                            Button::new("seed-copy")
                                .outline()
                                .icon(IconName::Copy)
                                .label(tr!("Скопировать"))
                                .on_click(cx.listener(|this, _, _, cx| this.seed_copy(cx))),
                        )
                        .child(
                            Button::new("seed-hide")
                                .primary()
                                .icon(IconName::EyeOff)
                                .label(tr!("Скрыть"))
                                .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                        ),
                ),
        };
        // ошибка до окна подтверждения (нет фразы, Keywarden недоступен)
        let trouble = (view.stage == Stage::Checking)
            .then(|| view.error.clone())
            .flatten();
        v_flex()
            .size_full()
            .child(Self::page_head(
                IconName::KeyRound,
                self.wallet_title(),
                tr!("Сид-фраза кошелька").into(),
                Button::new("seed-back")
                    .outline()
                    .icon(IconName::ArrowLeft)
                    .label(tr!("К кошельку"))
                    .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                &theme,
            ))
            .child(
                v_flex()
                    .max_w(px(760.))
                    .p_6()
                    .gap_4()
                    .child(panel)
                    .when_some(trouble, |d, e| {
                        d.child(div().text_sm().text_color(theme.danger).child(e))
                    }),
            )
            .into_any_element()
    }
}
