//! Новый кошелёк: создать сид-фразу (показать, проверить, что записана) или перенести
//! существующую. Фраза сразу уходит в Keywarden записью «Криптокошелёк».

use crate::shell::hug;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{Request, Response};
use keywarden_core::model::{EntryKind, EntryPatch, FieldSet};
use keywarden_core::secret::Secret;
use keywarden_core::{tr, wallet};
use keywarden_kit::client;
use keywarden_kit::ui;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    New,
    Import,
    /// без сид-фразы: только xpub и адреса, подписать нечем
    Watch,
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Form,
    /// фраза на экране: записать на бумагу
    Write,
    /// проверка, что записали: три слова по номерам
    Check,
}

pub(crate) struct Create {
    mode: Mode,
    step: Step,
    name: Entity<InputState>,
    passphrase: Entity<InputState>,
    phrase: Entity<TextareaState>,
    count: usize,
    words: Vec<String>,
    checks: Vec<(usize, Entity<InputState>)>,
    error: Option<String>,
    busy: bool,
    _subs: Vec<Subscription>,
}

impl Drop for Create {
    fn drop(&mut self) {
        // слова не держим в памяти дольше мастера
        for w in self.words.iter_mut() {
            zeroize::Zeroize::zeroize(w);
        }
    }
}

impl WalletWindow {
    pub(crate) fn open_create(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Например, Основной")));
        let passphrase = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("Необязательно"))
                .masked(true)
        });
        let phrase = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr!("12 или 24 слова через пробел"))
                .auto_grow(3, 6)
        });
        // проверка фразы идёт по мере ввода
        // Enter в поле названия доходит до окна и сам ведёт на следующий шаг
        let subs = vec![cx.subscribe(&phrase, |_, _, _: &InputEvent, cx| cx.notify())];
        name.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.page = Page::Create(Create {
            mode,
            step: Step::Form,
            name,
            passphrase,
            phrase,
            count: 12,
            words: vec![],
            checks: vec![],
            error: None,
            busy: false,
            _subs: subs,
        });
        cx.notify();
    }

    /// Enter вне поля ввода: следующий шаг мастера или подтверждение показа фразы.
    pub(crate) fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            Page::Create(_) => self.create_next(window, cx),
            Page::Seed(_) => self.seed_auth(cx),
            _ => {}
        }
    }

    fn create_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Page::Create(c) = &mut self.page else {
            return;
        };
        c.error = None;
        if c.name.read(cx).value().trim().is_empty() {
            c.error = Some(tr!("Дайте кошельку название").into());
            cx.notify();
            return;
        }
        match (c.mode, c.step) {
            (Mode::New, Step::Form) => match wallet::generate_bip39(c.count) {
                Ok(s) => {
                    c.words = s.expose().split(' ').map(String::from).collect();
                    c.step = Step::Write;
                }
                Err(e) => c.error = Some(e),
            },
            (Mode::New, Step::Write) => {
                // три разных слова по возрастанию номеров
                let mut picked: Vec<usize> = vec![];
                while picked.len() < 3 {
                    let i = rand::random::<u32>() as usize % c.words.len();
                    if !picked.contains(&i) {
                        picked.push(i);
                    }
                }
                picked.sort_unstable();
                c.checks = picked
                    .into_iter()
                    .map(|i| {
                        let input = cx.new(|cx| {
                            InputState::new(window, cx).placeholder(tr!("Слово №{n}", n = i + 1))
                        });
                        (i, input)
                    })
                    .collect();
                if let Some((_, first)) = c.checks.first() {
                    first.update(cx, |i, cx| i.focus(window, cx));
                }
                self.input_focused = true;
                c.step = Step::Check;
            }
            (Mode::New, Step::Check) => {
                let wrong = c
                    .checks
                    .iter()
                    .any(|(i, input)| input.read(cx).value().trim().to_lowercase() != c.words[*i]);
                if wrong {
                    c.error = Some(
                        tr!("Слова не совпали. Сверьтесь с записанной фразой или вернитесь к ней")
                            .into(),
                    );
                } else {
                    let phrase = c.words.join(" ");
                    self.save_wallet(phrase, cx);
                    return;
                }
            }
            (Mode::Watch, _) => {
                let text = c.phrase.read(cx).value().to_string();
                match watch_fields(&text) {
                    Ok((xpubs, addresses)) => {
                        self.save_watch(xpubs, addresses, cx);
                        return;
                    }
                    Err(e) => c.error = Some(e),
                }
            }
            (Mode::Import, _) => {
                let text = c.phrase.read(cx).value().trim().to_string();
                let check = wallet::check_seed(&text);
                if check.valid && check.complete {
                    self.save_wallet(text, cx);
                    return;
                }
                // не фраза, а приватный ключ одного адреса
                if wallet::private_key_format(&text).is_some() {
                    let set = vec![
                        FieldSet::new("Title", c.name.read(cx).value().trim().to_string()),
                        FieldSet::new(wallet::PRIVATE_KEY, Secret::new(text)),
                    ];
                    self.save_entry(set, cx);
                    return;
                }
                c.error = Some(if check.message.is_empty() {
                    tr!("Фраза не распознана").into()
                } else {
                    check.message
                });
            }
        }
        cx.notify();
    }

    /// Кошелёк для наблюдения: в записи только открытое, сид-фразы нет.
    fn save_watch(&mut self, xpubs: String, addresses: String, cx: &mut Context<Self>) {
        let Page::Create(c) = &mut self.page else {
            return;
        };
        let mut set = vec![FieldSet::new(
            "Title",
            c.name.read(cx).value().trim().to_string(),
        )];
        if !xpubs.is_empty() {
            set.push(FieldSet::new(wallet::XPUB, xpubs));
        }
        if !addresses.is_empty() {
            set.push(FieldSet::new(wallet::ADDRESSES, addresses));
        }
        self.save_entry(set, cx);
    }

    fn save_wallet(&mut self, phrase: String, cx: &mut Context<Self>) {
        let Page::Create(c) = &mut self.page else {
            return;
        };
        let mut set = vec![
            FieldSet::new("Title", c.name.read(cx).value().trim().to_string()),
            FieldSet::new(wallet::SEED, Secret::new(phrase)),
        ];
        let passphrase = c.passphrase.read(cx).value().to_string();
        if !passphrase.is_empty() {
            set.push(FieldSet::new(wallet::PASSPHRASE, Secret::new(passphrase)));
        }
        self.save_entry(set, cx);
    }

    fn save_entry(&mut self, set: Vec<FieldSet>, cx: &mut Context<Self>) {
        let Page::Create(c) = &mut self.page else {
            return;
        };
        c.busy = true;
        let req = Request::Add {
            patch: EntryPatch {
                kind: Some(EntryKind::CryptoWallet),
                set,
                ..Default::default()
            },
        };
        self.tasks.push(client::call(cx, req, |this, res, cx| {
            match res {
                Ok(Response::Created { id }) => {
                    // запись появится в списке с событием «база изменилась»: тогда и откроем
                    this.want = Some(id);
                    this.page = Page::Wallet;
                    this.load(cx);
                }
                Ok(_) => {}
                Err(e) => {
                    if let Page::Create(c) = &mut this.page {
                        c.busy = false;
                        c.error = Some(e.message());
                    }
                }
            }
            cx.notify();
        }));
        cx.notify();
    }

    fn create_back(&mut self, cx: &mut Context<Self>) {
        let Page::Create(c) = &mut self.page else {
            return;
        };
        c.error = None;
        match c.step {
            Step::Form => return self.back(cx),
            Step::Write => c.step = Step::Form,
            Step::Check => c.step = Step::Write,
        }
        cx.notify();
    }

    pub(crate) fn create_page(&self, c: &Create, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let passphrase_row = || {
            ui::row(
                "Passphrase",
                v_flex()
                    .gap_1()
                    .child(Input::new(&c.passphrase))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr!("Дополнительное слово к фразе. Без него кошелёк не восстановить, его тоже надо записать")),
                    ),
                &theme,
            )
        };
        let (title, hint, body): (&'static str, &'static str, Div) = match (c.mode, c.step) {
            (Mode::New, Step::Form) => (
                tr!("Новый кошелёк"),
                tr!("Сид-фраза создаётся на этом компьютере и сохраняется в Keywarden"),
                v_flex()
                    .child(ui::row(tr!("Название"), Input::new(&c.name), &theme))
                    .child(ui::row(
                        tr!("Длина фразы"),
                        hug(ui::segmented(
                            "words",
                            vec![
                                (None, tr!("12 слов").to_string()),
                                (None, tr!("24 слова").to_string()),
                            ],
                            usize::from(c.count == 24),
                            cx,
                            |this, ix, _, cx| {
                                if let Page::Create(c) = &mut this.page {
                                    c.count = if ix == 1 { 24 } else { 12 };
                                    cx.notify();
                                }
                            },
                        )),
                        &theme,
                    ))
                    .child(passphrase_row()),
            ),
            (Mode::New, Step::Write) => (
                tr!("Запишите фразу"),
                tr!("На бумагу, по порядку. Кто знает эти слова, тот владеет деньгами"),
                v_flex().child(
                    div()
                        .p_4()
                        .border_t_1()
                        .border_color(theme.table_row_border)
                        .child(ui::word_grid(&c.words, |_| false, &theme)),
                ),
            ),
            (Mode::New, Step::Check) => (
                tr!("Проверка записи"),
                tr!("Введите три слова из записанной фразы"),
                v_flex().children(c.checks.iter().map(|(i, input)| {
                    h_flex()
                        .gap_4()
                        .px_4()
                        .min_h(px(52.))
                        .py_2()
                        .border_t_1()
                        .border_color(theme.table_row_border)
                        .child(
                            div()
                                .w(px(180.))
                                .flex_shrink_0()
                                .text_sm()
                                .child(tr!("Слово №{n}", n = i + 1)),
                        )
                        .child(div().flex_1().min_w_0().child(Input::new(input)))
                })),
            ),
            (Mode::Watch, _) => (
                tr!("Кошелёк для наблюдения"),
                tr!("Только открытое: балансы и история видны, отправить отсюда нельзя. Сид-фраза не нужна и не хранится"),
                v_flex()
                    .child(ui::row(tr!("Название"), Input::new(&c.name), &theme))
                    .child(ui::row(
                        tr!("Ключи и адреса"),
                        v_flex()
                            .gap_2()
                            .child(Textarea::new(&c.phrase))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr!("По одному в строке. Bitcoin, Litecoin и Dogecoin: открытый ключ счёта (xpub, zpub, Ltub). Остальные сети: адрес. Перед строкой можно назвать сеть: «bnb: 0x…»")),
                            ),
                        &theme,
                    )),
            ),
            (Mode::Import, _) => {
                let text = c.phrase.read(cx).value().to_string();
                let check = wallet::check_seed(&text);
                let status = if text.trim().is_empty() {
                    None
                } else if check.valid && check.complete {
                    Some(ui::badge(check.label.clone(), theme.success))
                } else if let Some(format) = wallet::private_key_format(text.trim()) {
                    Some(ui::badge(tr!("приватный ключ: {format}", format = format), theme.success))
                } else {
                    Some(ui::badge(
                        if check.message.is_empty() {
                            tr!("не распознана").to_string()
                        } else {
                            check.message.clone()
                        },
                        theme.warning,
                    ))
                };
                (
                    tr!("Импорт кошелька"),
                    tr!("Фраза или приватный ключ одного адреса из другой программы. Сохранится в Keywarden"),
                    v_flex()
                        .child(ui::row(tr!("Название"), Input::new(&c.name), &theme))
                        .child(ui::row(
                            tr!("Фраза или ключ"),
                            v_flex()
                                .gap_2()
                                .child(Textarea::new(&c.phrase))
                                .when_some(status, |d, s| d.child(h_flex().child(s))),
                            &theme,
                        ))
                        .child(passphrase_row()),
                )
            }
        };
        let next = match (c.mode, c.step) {
            (Mode::New, Step::Form) => tr!("Создать фразу"),
            (Mode::New, Step::Write) => tr!("Я записал"),
            (Mode::New, Step::Check) => tr!("Сохранить кошелёк"),
            (Mode::Import, _) => tr!("Импортировать"),
            (Mode::Watch, _) => tr!("Наблюдать"),
        };
        let panel = ui::panel(&theme)
            .child(ui::section(title, hint, &theme))
            .child(body)
            .child(
                ui::footer(&theme)
                    .when_some(c.error.clone(), |d, e| {
                        d.child(div().flex_1().text_xs().text_color(theme.danger).child(e))
                    })
                    .child(
                        Button::new("create-back")
                            .outline()
                            .label(if c.step == Step::Form {
                                tr!("Отмена")
                            } else {
                                tr!("Назад")
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.create_back(cx))),
                    )
                    .child(
                        Button::new("create-next")
                            .primary()
                            .label(next)
                            .loading(c.busy)
                            .disabled(c.busy)
                            .on_click(cx.listener(|this, _, w, cx| this.create_next(w, cx))),
                    ),
            );
        v_flex()
            .size_full()
            .child(Self::page_head(
                IconName::Plus,
                tr!("Новый кошелёк").into(),
                tr!("Одна фраза даёт адреса во всех сетях").into(),
                div(),
                &theme,
            ))
            .child(
                div()
                    .id("create-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .p_6()
                            .gap_5()
                            .when(c.step == Step::Form, |d| {
                                d.child(hug(ui::segmented(
                                    "create-mode",
                                    vec![
                                        (Some(IconName::Plus), tr!("Создать новый").to_string()),
                                        (Some(IconName::Import), tr!("Импортировать").to_string()),
                                        (Some(IconName::Eye), tr!("Только наблюдать").to_string()),
                                    ],
                                    match c.mode {
                                        Mode::New => 0,
                                        Mode::Import => 1,
                                        Mode::Watch => 2,
                                    },
                                    cx,
                                    |this, ix, _, cx| {
                                        if let Page::Create(c) = &mut this.page {
                                            c.mode = match ix {
                                                1 => Mode::Import,
                                                2 => Mode::Watch,
                                                _ => Mode::New,
                                            };
                                            c.error = None;
                                            cx.notify();
                                        }
                                    },
                                )))
                            })
                            .child(panel),
                    ),
            )
            .into_any_element()
    }
}

/// Разложить введённое по полям записи: открытые ключи счёта отдельно, адреса отдельно.
/// Ошибка: пусто или строка, в которой не узнать ни ключ, ни адрес.
fn watch_fields(text: &str) -> Result<(String, String), String> {
    let (mut xpubs, mut addresses) = (vec![], vec![]);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let value = line.split_whitespace().last().unwrap_or_default();
        if keywarden_core::wallet_derive::parse_xpub(value).is_ok() {
            xpubs.push(line);
        } else if !wallet::address_networks(value).is_empty() {
            addresses.push(line);
        } else {
            return Err(tr!(
                "Не похоже ни на ключ счёта, ни на адрес: {line}",
                line = crate::shell::short(line)
            ));
        }
    }
    if xpubs.is_empty() && addresses.is_empty() {
        return Err(tr!("Укажите хотя бы один ключ счёта или адрес").into());
    }
    Ok((xpubs.join("\n"), addresses.join("\n")))
}

#[cfg(test)]
mod tests {
    // не `use super::*`: вместе с ним приходит #[test] из gpui и подменяет обычный
    use super::watch_fields;

    #[test]
    fn watch_lines_are_sorted_into_keys_and_addresses() {
        let zpub = "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs";
        let text = format!(
            "{zpub}\n\n  bnb: 0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045\nTNPdqto8HiuMzoG7Vv9wyyYhWzCojLeHAF"
        );
        let (xpubs, addresses) = watch_fields(&text).unwrap();
        assert_eq!(xpubs, zpub);
        assert_eq!(addresses.lines().count(), 2);
        assert!(addresses.starts_with("bnb: 0x"));
        assert!(watch_fields("").is_err());
        assert!(watch_fields("legal winner thank year").is_err());
    }
}
