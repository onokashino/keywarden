//! Разблокировка базы прямо из кошелька: мастер-пароль или PIN, если он сейчас действует.
//! Файл-ключ и YubiKey Keywarden помнит сам.

use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{Request, Response, StatusInfo};
use keywarden_core::secret::Secret;
use keywarden_core::tr;
use keywarden_kit::client::{self, CallError};
use keywarden_kit::ui;

pub(crate) struct UnlockForm {
    input: Entity<InputState>,
    /// повтор пароля при создании своего хранилища
    repeat: Entity<InputState>,
    /// что Keywarden знает о базе: её файл, действует ли PIN, нужен ли YubiKey
    status: Option<StatusInfo>,
    /// человек сам выбрал мастер-пароль, хотя PIN действует
    password: bool,
    error: Option<String>,
    busy: bool,
    /// окно формы: подсказку в поле можно сменить только с ним
    window: AnyWindowHandle,
    _sub: Subscription,
}

impl UnlockForm {
    /// Своего хранилища ещё нет: вместо разблокировки его надо создать.
    fn creating(&self) -> bool {
        self.status.as_ref().is_some_and(|s| {
            s.locked
                && !s
                    .default_path
                    .as_deref()
                    .is_some_and(|p| std::path::Path::new(p).exists())
        })
    }

    fn pin(&self) -> bool {
        !self.password && self.status.as_ref().is_some_and(|s| s.quick_unlock)
    }
}

impl WalletWindow {
    /// Форма появляется вместе с экраном блокировки: поле ввода можно создать только с окном.
    pub(crate) fn ensure_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.unlock.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(tr!("Мастер-пароль"))
        });
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.unlock_submit(cx);
            }
        });
        let repeat = cx.new(|cx| InputState::new(window, cx).masked(true));
        input.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.unlock = Some(UnlockForm {
            input,
            repeat,
            status: None,
            password: false,
            error: None,
            busy: false,
            window: window.window_handle(),
            _sub: sub,
        });
        self.tasks
            .push(client::call(cx, Request::Status, |this, res, cx| {
                if let (Ok(Response::Status(s)), Some(form)) = (res, &mut this.unlock) {
                    form.status = Some(s);
                    this.unlock_hint(cx);
                    cx.notify();
                }
            }));
    }

    /// Подсказка в поле говорит, что вводить: PIN или мастер-пароль.
    fn unlock_hint(&self, cx: &mut Context<Self>) {
        let Some(form) = &self.unlock else {
            return;
        };
        let (input, window) = (form.input.clone(), form.window);
        let hint = if form.pin() {
            "PIN"
        } else {
            tr!("Мастер-пароль")
        };
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                input.update(cx, |s, cx| s.set_placeholder(hint, window, cx))
            });
        });
    }

    fn unlock_submit(&mut self, cx: &mut Context<Self>) {
        let own = self.own();
        let Some(form) = &mut self.unlock else {
            return;
        };
        let text = form.input.read(cx).value().to_string();
        if form.busy || text.is_empty() {
            return;
        }
        let creating = own && form.creating();
        if creating {
            if text.chars().count() < 8 {
                form.error = Some(tr!("Мастер-пароль: не короче 8 символов").into());
                cx.notify();
                return;
            }
            if form.repeat.read(cx).value() != text.as_str() {
                form.error = Some(tr!("Пароли не совпали").into());
                cx.notify();
                return;
            }
        }
        form.busy = true;
        form.error = None;
        let secret = Secret::new(text);
        let req = if creating {
            Request::Create {
                path: crate::storage::own_db().display().to_string(),
                password: Some(secret),
                keyfile: None,
                yubikey: None,
                cipher: Default::default(),
            }
        } else if form.pin() {
            Request::QuickUnlock { pin: secret }
        } else {
            let status = form.status.as_ref();
            Request::Unlock {
                path: None,
                password: Some(secret),
                keyfile: status.and_then(|s| s.keyfile.clone()),
                yubikey: status.and_then(|s| s.yubikey.clone()),
            }
        };
        self.tasks.push(client::call(cx, req, |this, res, cx| {
            let Some(form) = &mut this.unlock else {
                return;
            };
            form.busy = false;
            match res {
                // список кошельков придёт с событием «база открыта»
                Ok(_) => this.load(cx),
                Err(e) => {
                    form.error = Some(match e {
                        CallError::WrongKey(m) | CallError::Daemon(m) => m,
                        e => e.message(),
                    });
                    // после неверных PIN он сгорает: спросим заново, чем можно открыть
                    this.tasks
                        .push(client::call(cx, Request::Status, |this, res, cx| {
                            if let (Ok(Response::Status(s)), Some(form)) = (res, &mut this.unlock) {
                                form.status = Some(s);
                                this.unlock_hint(cx);
                                cx.notify();
                            }
                        }));
                }
            }
            cx.notify();
        }));
        cx.notify();
    }

    pub(crate) fn unlock_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(form) = &self.unlock else {
            return div().size_full().into_any_element();
        };
        let status = form.status.as_ref();
        let file = status
            .and_then(|s| s.default_path.as_deref())
            .map(|p| {
                std::path::Path::new(p)
                    .file_name()
                    .map_or_else(|| p.to_string(), |n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        let creating = self.own() && form.creating();
        let quick = !creating && status.is_some_and(|s| s.quick_unlock);
        let yubikey = status.is_some_and(|s| s.yubikey.is_some());
        let failed = form.error.is_some();
        let card = v_flex()
            .w(px(420.))
            .gap_5()
            .p_8()
            .rounded(px(16.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .shadow_lg()
            // шапка как в окне Keywarden: значок слева, рядом что это и какая база
            .child(
                h_flex()
                    .gap_3()
                    .child(ui::icon_tile(IconName::Wallet, 44., &theme))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(if creating {
                                        tr!("Своё хранилище кошелька")
                                    } else {
                                        tr!("Разблокировать хранилище")
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(if creating {
                                        tr!("Придумайте мастер-пароль: им шифруются сид-фразы").to_string()
                                    } else if file.is_empty() {
                                        tr!("Кошелёк берёт ключи из Keywarden").to_string()
                                    } else {
                                        file
                                    }),
                            ),
                    ),
            )
            .when(quick, |p| {
                p.child(h_flex().justify_center().child(ui::segmented(
                    "unlock-kind",
                    vec![
                        (None, "PIN".to_string()),
                        (None, tr!("Мастер-пароль").to_string()),
                    ],
                    usize::from(form.password),
                    cx,
                    |this, ix, _, cx| {
                        if let Some(form) = &mut this.unlock {
                            form.password = ix == 1;
                            form.error = None;
                            this.unlock_hint(cx);
                            cx.notify();
                        }
                    },
                )))
            })
            .child(
                v_flex()
                    .gap_2()
                    // подпись не нужна: что вводить, сказано в самом поле
                    .child(
                        Input::new(&form.input)
                            .large()
                            .prefix(Icon::new(IconName::Lock).small())
                            .mask_toggle(),
                    )
                    .when(creating, |d| {
                        d.child(ui::field_label(tr!("Ещё раз"), &theme))
                            .child(
                                Input::new(&form.repeat)
                                    .large()
                                    .prefix(Icon::new(IconName::Lock).small())
                                    .mask_toggle(),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr!("Восстановить пароль нельзя. Сами деньги при этом вернёт записанная сид-фраза")),
                            )
                    })
                    .when(yubikey && !form.pin(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(tr!("После ввода коснитесь YubiKey")),
                        )
                    }),
            )
            .when_some(form.error.clone(), |d, e| {
                d.child(
                    h_flex()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.danger.opacity(0.35))
                        .bg(theme.danger.opacity(0.1))
                        .text_sm()
                        .child(
                            Icon::new(IconName::CircleX)
                                .small()
                                .text_color(theme.danger),
                        )
                        .child(div().flex_1().min_w_0().child(e)),
                )
            })
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        Button::new("unlock")
                            .primary()
                            .large()
                            .w_full()
                            .label(if creating {
                                tr!("Создать хранилище")
                            } else {
                                tr!("Открыть")
                            })
                            .loading(form.busy)
                            .disabled(form.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.unlock_submit(cx))),
                    )
                    // из своего хранилища всегда есть путь назад, к базе Keywarden: без него
                    // человек, случайно выбравший своё хранилище, застревал на этом экране
                    .when(self.own(), |d| {
                        d.child(
                            Button::new("unlock-back")
                                .ghost()
                                .w_full()
                                .label(if creating {
                                    tr!("Отмена")
                                } else {
                                    tr!("К базе Keywarden")
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.set_storage(false, cx))),
                        )
                    }),
            )
            // появление карточки; на отказ она коротко покачивается
            .with_animation(
                if failed { "unlock-card-no" } else { "unlock-card" },
                Animation::new(std::time::Duration::from_millis(if failed { 420 } else { 260 }))
                    .with_easing(ease_out_quint()),
                move |el, t| {
                    if failed {
                        let x = (t * std::f32::consts::PI * 6.).sin() * 9. * (1. - t);
                        el.relative().left(px(x))
                    } else {
                        el.opacity(t).relative().top(px(10. * (1. - t)))
                    }
                },
            );
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .bg(theme.sidebar)
            .child(card)
            .into_any_element()
    }
}
