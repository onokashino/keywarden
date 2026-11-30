//! Адресаты: кому уже отправляли. Лежат в записи кошелька в хранилище (а не открытым файлом
//! рядом): список тех, кому человек платит, говорит о нём не меньше, чем баланс.

use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{Request, Response};
use keywarden_core::model::{EntryPatch, FieldSet};
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_core::{evm, sol, tron};
use keywarden_kit::client;
use keywarden_kit::ui;

/// С чего начинается название поля записи, в котором лежит адресат.
const PREFIX: &str = "contact:";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Contact {
    /// сеть: id монеты, в тестовой сети с буквой t впереди (адреса там другие)
    pub net: String,
    pub name: String,
    pub address: String,
}

/// Поле записи -> адресат. Чужие поля не трогаются.
pub(crate) fn parse(field: &str, value: &str) -> Option<Contact> {
    let (net, name) = field.strip_prefix(PREFIX)?.split_once(':')?;
    Some(Contact {
        net: net.into(),
        name: name.into(),
        address: value.into(),
    })
}

/// С чего начинается название поля записи с меткой своего адреса.
const LABEL: &str = "label:";

/// Поле записи -> (сеть и адрес, метка).
pub(crate) fn parse_label(field: &str, value: &str) -> Option<((String, String), String)> {
    let (net, address) = field.strip_prefix(LABEL)?.split_once(':')?;
    Some(((net.into(), address.into()), value.into()))
}

fn field(c: &Contact) -> String {
    format!("{PREFIX}{}:{}", c.net, c.name)
}

fn net(coin: Coin, test: bool) -> String {
    format!("{}{}", if test { "t" } else { "" }, coin.id())
}

fn valid(coin: Coin, test: bool, address: &str) -> bool {
    match coin {
        Coin::Btc | Coin::Ltc | Coin::Doge => crate::send::recipient(address, coin, test).is_ok(),
        Coin::Eth | Coin::Bnb => evm::parse_address(address).is_ok(),
        Coin::Sol => sol::parse_address(address).is_ok(),
        Coin::Tron => tron::parse_address(address).is_ok(),
    }
}

impl WalletWindow {
    /// Метка своего адреса в открытой сети.
    pub(crate) fn label(&self, coin: Coin, address: &str) -> Option<&str> {
        self.labels
            .get(&(net(coin, self.config.testnet), address.to_string()))
            .map(String::as_str)
    }

    /// Сохранить метку из поля правки; пустая метка убирает её.
    pub(crate) fn save_label(&mut self, coin: Coin, cx: &mut Context<Self>) {
        let (Some(id), Some((address, input))) = (self.selected.clone(), self.label_edit.take())
        else {
            return;
        };
        let text = input.read(cx).value().trim().to_string();
        let key = (net(coin, self.config.testnet), address);
        let name = format!("{LABEL}{}:{}", key.0, key.1);
        let patch = if text.is_empty() {
            self.labels.remove(&key);
            EntryPatch {
                remove: vec![name],
                ..Default::default()
            }
        } else {
            self.labels.insert(key, text.clone());
            EntryPatch {
                set: vec![FieldSet {
                    name,
                    value: text.into(),
                    protected: Some(false),
                }],
                ..Default::default()
            }
        };
        cx.notify();
        self.tasks.push(client::call(
            cx,
            Request::Update { id, patch },
            |this, res, cx| {
                if let Err(e) = res {
                    this.flash(e.message(), cx);
                }
            },
        ));
    }

    pub(crate) fn load_contacts(&mut self, cx: &mut Context<Self>) {
        self.contacts.clear();
        self.labels.clear();
        let Some(id) = self.selected.clone() else {
            return;
        };
        let epoch = self.epoch;
        let req = Request::Get { id, reveal: false };
        self.tasks.push(client::call(cx, req, move |this, res, cx| {
            if let (true, Ok(Response::Entry { entry })) = (this.epoch == epoch, res) {
                this.contacts = entry
                    .fields
                    .iter()
                    .filter_map(|f| parse(&f.name, f.value.as_ref()?.expose()))
                    .collect();
                this.labels = entry
                    .fields
                    .iter()
                    .filter_map(|f| parse_label(&f.name, f.value.as_ref()?.expose()))
                    .collect();
                cx.notify();
            }
        }));
    }

    fn save_contact(&mut self, coin: Coin, address: String, cx: &mut Context<Self>) {
        let (Some(id), Some(input)) = (self.selected.clone(), &self.contact_name) else {
            return;
        };
        let name = input.read(cx).value().trim().replace(':', " ");
        if name.is_empty() {
            return;
        }
        let contact = Contact {
            net: net(coin, self.config.testnet),
            name,
            address,
        };
        let patch = EntryPatch {
            set: vec![FieldSet {
                name: field(&contact),
                value: contact.address.clone().into(),
                protected: Some(false),
            }],
            ..Default::default()
        };
        self.contact_name = None;
        self.tasks.push(client::call(
            cx,
            Request::Update { id, patch },
            move |this, res, cx| match res {
                Ok(_) => {
                    this.contacts.retain(|c| field(c) != field(&contact));
                    this.contacts.push(contact.clone());
                    this.flash(tr!("Адресат сохранён"), cx);
                }
                Err(e) => this.flash(e.message(), cx),
            },
        ));
    }

    fn forget_contact(&mut self, contact: Contact, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let patch = EntryPatch {
            remove: vec![field(&contact)],
            ..Default::default()
        };
        self.tasks.push(client::call(
            cx,
            Request::Update { id, patch },
            move |this, res, cx| match res {
                Ok(_) => {
                    this.contacts.retain(|c| *c != contact);
                    cx.notify();
                }
                Err(e) => this.flash(e.message(), cx),
            },
        ));
    }

    /// Строка под полем «Кому»: сохранённые адресаты этой сети (нажатие подставляет адрес) и
    /// кнопка, которая запоминает набранный адрес. Пусто: показывать нечего.
    pub(crate) fn contacts_row(
        &self,
        coin: Coin,
        to: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let theme = cx.theme().clone();
        let test = self.config.testnet;
        let net = net(coin, test);
        let typed = to.read(cx).value().trim().to_string();
        let known = self
            .contacts
            .iter()
            .find(|c| c.net == net && c.address == typed);
        let can_save = known.is_none() && valid(coin, test, &typed);
        let mine: Vec<&Contact> = self.contacts.iter().filter(|c| c.net == net).collect();
        if mine.is_empty() && !can_save {
            return None;
        }
        let chips = mine.into_iter().enumerate().map(|(i, c)| {
            let (fill, to) = (c.address.clone(), to.clone());
            Button::new(("contact", i))
                .small()
                .map(|b| {
                    if Some(c) == known {
                        b.primary()
                    } else {
                        b.outline()
                    }
                })
                .label(c.name.clone())
                .on_click(cx.listener(move |_, _, w, cx| {
                    to.update(cx, |i, cx| i.set_value(fill.clone(), w, cx));
                    cx.notify();
                }))
        });
        let row = h_flex().gap_2().flex_wrap().children(chips);
        let row = match (&self.contact_name, known, can_save) {
            // выбранного адресата можно убрать из списка
            (_, Some(c), _) => {
                let c = c.clone();
                row.child(
                    Button::new("contact-forget")
                        .ghost()
                        .small()
                        .icon(IconName::Trash)
                        .label(tr!("Забыть"))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.forget_contact(c.clone(), cx)),
                        ),
                )
            }
            (Some(name), None, true) => row
                .child(div().w(px(180.)).child(Input::new(name).small()))
                .child(
                    Button::new("contact-save")
                        .primary()
                        .small()
                        .label(tr!("Сохранить"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.save_contact(coin, typed.clone(), cx)
                        })),
                ),
            (None, None, true) => row.child(
                Button::new("contact-new")
                    .ghost()
                    .small()
                    .icon(IconName::Plus)
                    .label(tr!("Запомнить адресата"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        let input =
                            cx.new(|cx| InputState::new(w, cx).placeholder(tr!("Имя адресата")));
                        input.update(cx, |i, cx| i.focus(w, cx));
                        this.input_focused = true;
                        this.contact_name = Some(input);
                        cx.notify();
                    })),
            ),
            _ => row,
        };
        Some(ui::row(tr!("Адресаты"), row, &theme))
    }
}

#[cfg(test)]
mod tests {
    use super::{Contact, field, parse, parse_label};

    #[test]
    fn contact_survives_the_trip_through_an_entry_field() {
        let c = Contact {
            net: "tbtc".into(),
            name: "Биржа, вывод".into(),
            address: "tb1qxyz".into(),
        };
        assert_eq!(parse(&field(&c), &c.address), Some(c));
        // чужие поля записи адресатами не становятся
        assert_eq!(parse("Notes", "x"), None);
        assert_eq!(parse("contact:btc", "x"), None);
        assert_eq!(
            parse_label("label:btc:bc1qxyz", "Зарплата"),
            Some((("btc".into(), "bc1qxyz".into()), "Зарплата".into()))
        );
        assert_eq!(parse_label("contact:btc:x", "y"), None);
    }
}
