//! Журнал кошелька: что он делает прямо сейчас. Запросы к серверам сетей, обращения к
//! Keywarden, сообщения самой программы. Страница главного окна, открывается в любой момент.
//!
//! В журнал не попадает ничего секретного. Ключей и сид-фраз у кошелька нет вовсе, пароли
//! и PIN сюда не пишутся, а адреса, номера транзакций и подписанные данные сокращаются до
//! начала и конца: по журналу, отданному другому человеку, кошелёк не собрать по адресам.
//! Живёт только в памяти и пропадает с закрытием кошелька.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
pub use keywarden_wallet_core::journal::*;

/// Окно журнала.
pub struct JournalWindow {
    seen: u64,
    only_errors: bool,
    /// прокрутка держится у последней строки, пока человек сам не ушёл вверх
    scroll: ScrollHandle,
    _tick: Task<()>,
}

/// Сколько последних строк показывать: больше экран всё равно не вмещает разумно.
const SHOWN: usize = 600;

impl JournalWindow {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(300))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    let now = version();
                    if now != this.seen {
                        this.seen = now;
                        this.scroll.scroll_to_bottom();
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        });
        Self {
            seen: 0,
            only_errors: false,
            scroll: ScrollHandle::new(),
            _tick: tick,
        }
    }
}

impl Render for JournalWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let all = snapshot();
        let total = all.len();
        let lines: Vec<Line> = all
            .into_iter()
            .filter(|l| !self.only_errors || l.level != Level::Info)
            .collect();
        let skip = lines.len().saturating_sub(SHOWN);
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tr!("Журнал кошелька")),
                            )
                            .child(div().text_xs().text_color(theme.muted_foreground).child(tr!(
                                "Запросы и события, строк: {n}. Адреса и номера сокращены, секретов здесь нет",
                                n = total
                            ))),
                    )
                    .child(
                        Button::new("journal-errors")
                            .when(self.only_errors, |b| b.primary())
                            .when(!self.only_errors, |b| b.outline())
                            .label(tr!("Только ошибки"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.only_errors = !this.only_errors;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("journal-copy")
                            .outline()
                            .icon(IconName::Copy)
                            .label(tr!("Скопировать"))
                            .on_click(cx.listener(|_, _, _, cx| {
                                let text: String = snapshot()
                                    .iter()
                                    .map(|l| format!("{} {}\n", l.at, l.text))
                                    .collect();
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            })),
                    )
                    .child(
                        Button::new("journal-clear")
                            .ghost()
                            .icon(IconName::Trash)
                            .label(tr!("Очистить"))
                            .on_click(cx.listener(|_, _, _, cx| {
                                clear();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("journal-lines")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px_4()
                    .py_2()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .when(lines.is_empty(), |d| {
                        d.child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child(tr!("Пока тихо")),
                        )
                    })
                    .children(lines.into_iter().skip(skip).map(|l| {
                        h_flex()
                            .items_start()
                            .gap_3()
                            .py(px(1.))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(theme.muted_foreground)
                                    .child(l.at),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_color(match l.level {
                                        Level::Info => theme.foreground,
                                        Level::Warn => theme.warning,
                                        Level::Error => theme.danger,
                                    })
                                    .child(l.text),
                            )
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    // не `use super::*`: вместе с ним приходит #[test] из gpui и подменяет обычный
    use super::redact;

    #[test]
    fn long_identifiers_are_cut_and_words_stay() {
        assert_eq!(
            redact("GET host/address/bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu · 340 ms"),
            "GET host/address/bc1qcr…6fyu · 340 ms"
        );
        // номер транзакции, адрес Ethereum, подписанные данные
        assert_eq!(
            redact("tx 9f1967a70852eedf6ba066a618bf2eea42a839ceb9c2c6842a17227b942b0b46"),
            "tx 9f1967…0b46"
        );
        assert_eq!(
            redact("0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045"),
            "0xd8dA…6045"
        );
        // узлы серверов, методы и числа не трогаются
        let plain = "POST ethereum-rpc.publicnode.com eth_getBalance · 12 ms · HTTP 429";
        assert_eq!(redact(plain), plain);
        assert_eq!(redact("getSignaturesForAddress"), "getSignaturesForAddress");
    }
}
