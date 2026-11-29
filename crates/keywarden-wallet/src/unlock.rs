//! Разблокировка базы прямо из кошелька: мастер-пароль или PIN, если он сейчас действует.
//! Файл-ключ и YubiKey Keywarden помнит сам.

use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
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
    /// что Keywarden знает о базе: её файл, действует ли PIN, нужен ли YubiKey
    status: Option<StatusInfo>,
    /// человек сам выбрал мастер-пароль, хотя PIN действует
    password: bool,
    error: Option<String>,
    busy: bool,
    _sub: Subscription,
}

impl UnlockForm {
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
        let input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.unlock_submit(cx);
            }
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.unlock = Some(UnlockForm {
            input,
            status: None,
            password: false,
            error: None,
            busy: false,
            _sub: sub,
        });
        self.tasks
            .push(client::call(cx, Request::Status, |this, res, cx| {
                if let (Ok(Response::Status(s)), Some(form)) = (res, &mut this.unlock) {
                    form.status = Some(s);
                    cx.notify();
                }
            }));
    }

    fn unlock_submit(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.unlock else {
            return;
        };
        let text = form.input.read(cx).value().to_string();
        if form.busy || text.is_empty() {
            return;
        }
        form.busy = true;
        form.error = None;
        let secret = Secret::new(text);
        let req = if form.pin() {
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
        let quick = status.is_some_and(|s| s.quick_unlock);
        let yubikey = status.is_some_and(|s| s.yubikey.is_some());
        let card = ui::panel(&theme)
            .w(px(460.))
            .child(
                h_flex()
                    .gap_3()
                    .px_4()
                    .py_4()
                    .child(ui::icon_tile(IconName::Lock, 40., &theme))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tr!("База заблокирована")),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(if file.is_empty() {
                                        tr!("Кошелёк берёт ключи из Keywarden").to_string()
                                    } else {
                                        file
                                    }),
                            ),
                    ),
            )
            .when(quick, |p| {
                p.child(div().px_4().pb_3().child(ui::segmented(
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
                            cx.notify();
                        }
                    },
                )))
            })
            .child(
                v_flex()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .child(ui::field_label(
                        if form.pin() {
                            "PIN"
                        } else {
                            tr!("Мастер-пароль")
                        },
                        &theme,
                    ))
                    .child(Input::new(&form.input))
                    .when(yubikey && !form.pin(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(tr!("После ввода коснитесь YubiKey")),
                        )
                    }),
            )
            .child(
                ui::footer(&theme)
                    .when_some(form.error.clone(), |d, e| {
                        d.child(div().flex_1().text_xs().text_color(theme.danger).child(e))
                    })
                    .child(
                        Button::new("unlock")
                            .primary()
                            .icon(IconName::LockOpen)
                            .label(tr!("Разблокировать"))
                            .loading(form.busy)
                            .disabled(form.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.unlock_submit(cx))),
                    ),
            );
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .child(card)
            .into_any_element()
    }
}
