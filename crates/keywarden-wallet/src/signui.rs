//! Вкладка «Подпись»: подписать текст ключом адреса и проверить чужую подпись. Подписывает
//! Keywarden после своего окна с адресом и текстом; проверка идёт прямо здесь, ключи ей
//! не нужны.

use crate::chains;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{KeySpec, Request, Response};
use keywarden_core::secret::Secret;
use keywarden_core::tr;
use keywarden_core::wallet_derive::{self, Coin, Script};
use keywarden_kit::client::{self, CallError};
use keywarden_kit::ui;

pub(crate) struct SignForm {
    text: Entity<TextareaState>,
    auth: Entity<InputState>,
    /// Keywarden просит PIN или мастер-пароль: подпись ждёт
    need_auth: bool,
    busy: bool,
    error: Option<String>,
    /// что получилось: адрес и подпись
    signed: Option<(String, String)>,
    check_address: Entity<InputState>,
    check_text: Entity<TextareaState>,
    check_signature: Entity<InputState>,
    /// итог проверки: верна ли подпись, или почему её не разобрать
    verdict: Option<Result<bool, String>>,
    _subs: Vec<Subscription>,
}

impl WalletWindow {
    /// Номер вкладки «Подпись»: последняя у любой сети.
    pub(crate) fn sign_tab(coin: Coin) -> usize {
        Self::tokens_tab(coin).map_or(5, |t| t + 1)
    }

    pub(crate) fn open_sign(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign.is_some() {
            return;
        }
        let area = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 8)
                    .placeholder(hint)
            })
        };
        let text = area(tr!("Текст, который подтвердит, что адрес ваш"), window, cx);
        let check_text = area(tr!("Текст в точности как его подписали"), window, cx);
        let auth = cx.new(|cx| InputState::new(window, cx).masked(true));
        let check_address = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Адрес")));
        let check_signature = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Подпись")));
        // правка любого поля проверки снимает прежний ответ: он был про другие данные
        let stale = |this: &mut Self, cx: &mut Context<Self>| {
            if let Some(form) = &mut this.sign {
                form.verdict = None;
            }
            cx.notify();
        };
        let subs = vec![
            cx.subscribe_in(&auth, window, |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.sign_auth(cx);
                }
            }),
            cx.subscribe(&check_address, move |this, _, _: &InputEvent, cx| {
                stale(this, cx)
            }),
            cx.subscribe(&check_signature, move |this, _, _: &InputEvent, cx| {
                stale(this, cx)
            }),
            cx.subscribe(&check_text, move |this, _, _: &InputEvent, cx| {
                stale(this, cx)
            }),
            cx.subscribe(&text, |this, _, _: &InputEvent, cx| {
                if let Some(form) = &mut this.sign {
                    form.signed = None;
                    form.error = None;
                }
                cx.notify();
            }),
        ];
        self.sign = Some(SignForm {
            text,
            auth,
            need_auth: false,
            busy: false,
            error: None,
            signed: None,
            check_address,
            check_text,
            check_signature,
            verdict: None,
            _subs: subs,
        });
        cx.notify();
    }

    /// Адрес, которым подписываем (тот, что выбран для получения), и путь его ключа.
    fn sign_target(&self) -> Option<(String, String)> {
        let n = self.network(self.coin)?;
        let address = self.receive(n)?;
        let Some(Ok(account)) = &n.account else {
            return None;
        };
        if n.coin == Coin::Sol {
            let index = n.solana.iter().find(|(_, a)| **a == address)?.0;
            let path = wallet_derive::default_path(Coin::Sol, Script::Legacy, *index, 0);
            return Some((address, path));
        }
        let (chain, index) = match &n.balance {
            Balance::Ready(f) => f
                .addresses
                .iter()
                .find(|a| a.address == address)
                .map(|a| (a.chain, a.index))?,
            _ => return None,
        };
        Some((address, format!("m/{}/{chain}/{index}", account.path)))
    }

    fn sign_message(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some((_, path)), Some(form)) =
            (self.selected.clone(), self.sign_target(), &mut self.sign)
        else {
            return;
        };
        let text = form.text.read(cx).value().to_string();
        if let Err(e) = keywarden_core::message::check_text(&text) {
            form.error = Some(e);
            cx.notify();
            return;
        }
        form.busy = true;
        form.error = None;
        form.signed = None;
        let coin = self.coin;
        let req = Request::MessageSign {
            script: chains::script_id(chains::script(
                coin,
                &self.config.coin(&id, coin.id()).script,
            ))
            .into(),
            id,
            coin: coin.id().into(),
            test: self.config.testnet,
            path,
            message: text,
        };
        self.tasks.push(client::call(cx, req, |this, res, cx| {
            let Some(form) = &mut this.sign else { return };
            form.busy = false;
            match res {
                Ok(Response::MessageSigned { address, signature }) => {
                    form.need_auth = false;
                    form.signed = Some((address, signature));
                }
                Ok(_) => form.error = Some(tr!("неожиданный ответ Keywarden").into()),
                // сначала PIN или мастер-пароль
                Err(CallError::NeedsAuth(_)) => form.need_auth = true,
                Err(e) => form.error = Some(e.message()),
            }
            cx.notify();
        }));
        cx.notify();
    }

    fn sign_auth(&mut self, cx: &mut Context<Self>) {
        let pin_set = self.prefs.as_ref().is_some_and(|p| p.pin_set);
        let Some(form) = &mut self.sign else { return };
        let text = form.auth.read(cx).value().to_string();
        if text.is_empty() || !form.need_auth {
            return;
        }
        let secret = Secret::new(text);
        // PIN, если он задан; иначе мастер-пароль
        let req = if pin_set {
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
        self.tasks
            .push(client::call(cx, req, |this, res, cx| match res {
                Ok(_) => this.sign_message(cx),
                Err(e) => {
                    if let Some(form) = &mut this.sign {
                        form.error = Some(e.message());
                    }
                    cx.notify();
                }
            }));
    }

    fn sign_verify(&mut self, cx: &mut Context<Self>) {
        let (coin, test) = (self.coin, self.config.testnet);
        let Some(form) = &mut self.sign else { return };
        let address = form.check_address.read(cx).value().to_string();
        let text = form.check_text.read(cx).value().to_string();
        let signature = form.check_signature.read(cx).value().to_string();
        if address.trim().is_empty() || text.is_empty() || signature.trim().is_empty() {
            form.verdict = Some(Err(tr!("Укажите адрес, текст и подпись").into()));
        } else {
            form.verdict = Some(keywarden_core::message::verify(
                coin, test, &address, &text, &signature,
            ));
        }
        cx.notify();
    }

    pub(crate) fn sign_panels(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let Some(form) = &self.sign else {
            return v_flex();
        };
        let target = self.sign_target();
        let mono = |text: String| {
            div()
                .text_sm()
                .font_family(theme.mono_font_family.clone())
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let sign = ui::panel(&theme)
            .child(ui::section(
                tr!("Подпись сообщения"),
                tr!("Доказывает, что адрес ваш, без перевода. Адрес и текст покажет Keywarden в своём окне"),
                &theme,
            ))
            .child(ui::row(
                tr!("Адрес"),
                match &target {
                    Some((address, _)) => mono(address.clone()),
                    None => div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(tr!("Сначала дождитесь баланса: по нему видно, что можно потратить")),
                },
                &theme,
            ))
            .child(ui::row(tr!("Сообщение"), Textarea::new(&form.text), &theme))
            .when(form.need_auth, |p| {
                p.child(ui::row(
                    tr!("PIN или мастер-пароль"),
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(Input::new(&form.auth)))
                        .child(
                            Button::new("sign-auth")
                                .primary()
                                .small()
                                .label(tr!("Подтвердить"))
                                .on_click(cx.listener(|this, _, _, cx| this.sign_auth(cx))),
                        ),
                    &theme,
                ))
            })
            .when_some(form.signed.clone(), |p, (address, signature)| {
                let copy = signature.clone();
                let both = format!("{address}\n{signature}");
                p.child(ui::row(
                    tr!("Подпись"),
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_family(theme.mono_font_family.clone())
                                .whitespace_normal()
                                .child(signature),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("sign-copy")
                                        .outline()
                                        .small()
                                        .icon(IconName::Copy)
                                        .label(tr!("Скопировать подпись"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy.clone(),
                                            ));
                                            this.flash(tr!("Подпись скопирована"), cx);
                                        })),
                                )
                                .child(
                                    Button::new("sign-copy-both")
                                        .ghost()
                                        .small()
                                        .label(tr!("Вместе с адресом"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                both.clone(),
                                            ));
                                            this.flash(tr!("Адрес и подпись скопированы"), cx);
                                        })),
                                ),
                        ),
                    &theme,
                ))
            })
            .child(
                ui::footer(&theme)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(if form.error.is_some() {
                                theme.danger
                            } else {
                                theme.muted_foreground
                            })
                            .child(match (&form.error, form.busy, form.need_auth) {
                                (Some(e), ..) => e.clone(),
                                (None, true, _) => {
                                    tr!("Подтвердите подпись в окне Keywarden").to_string()
                                }
                                (None, false, true) => {
                                    tr!("Keywarden просит подтвердить, что это вы").to_string()
                                }
                                _ => String::new(),
                            }),
                    )
                    .child(
                        Button::new("sign-submit")
                            .primary()
                            .icon(IconName::KeySquare)
                            .label(tr!("Подписать"))
                            .loading(form.busy)
                            .disabled(form.busy || target.is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.sign_message(cx))),
                    ),
            );
        let verdict = form.verdict.clone().map(|v| match v {
            Ok(true) => (
                tr!("Подпись верна: её сделал владелец этого адреса").to_string(),
                theme.success,
            ),
            Ok(false) => (
                tr!("Подпись не подходит к этому адресу и тексту").to_string(),
                theme.danger,
            ),
            Err(e) => (e, theme.danger),
        });
        let check = ui::panel(&theme)
            .child(ui::section(
                tr!("Проверка подписи"),
                tr!("Проверяется на этом устройстве: ключи и сеть для этого не нужны"),
                &theme,
            ))
            .child(ui::row(
                tr!("Адрес"),
                Input::new(&form.check_address),
                &theme,
            ))
            .child(ui::row(
                tr!("Сообщение"),
                Textarea::new(&form.check_text),
                &theme,
            ))
            .child(ui::row(
                tr!("Подпись"),
                Input::new(&form.check_signature),
                &theme,
            ))
            .child(
                ui::footer(&theme)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .when_some(verdict, |d, (text, color)| d.text_color(color).child(text)),
                    )
                    .child(
                        Button::new("sign-verify")
                            .outline()
                            .icon(IconName::ShieldCheck)
                            .label(tr!("Проверить"))
                            .on_click(cx.listener(|this, _, _, cx| this.sign_verify(cx))),
                    ),
            );
        v_flex().gap_5().child(sign).child(check)
    }
}
