//! Справка: короткие гайды о том, как пользоваться кошельком и чего остерегаться.

use crate::window::*;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_kit::ui;

struct Guide {
    icon: IconName,
    title: &'static str,
    lead: &'static str,
    /// как это работает и что полезно знать
    points: Vec<&'static str>,
    /// чего остерегаться
    risks: Vec<&'static str>,
}

fn guides() -> Vec<Guide> {
    vec![
        Guide {
            icon: IconName::QrCode,
            title: tr!("Как получить перевод"),
            lead: tr!("Откройте сеть, вкладка «Получить»: покажите QR-код или отправьте адрес"),
            points: vec![
                tr!(
                    "У Bitcoin, Litecoin и Dogecoin адрес после поступления меняется сам, старые продолжают работать"
                ),
                tr!(
                    "Баланс обновляется кнопкой в верхней строке, по Ctrl+R или сам по расписанию из настроек"
                ),
            ],
            risks: vec![
                tr!("Адрес одной сети не подходит для другой: перевод не туда вернуть нельзя"),
                tr!("Перед крупной суммой сверьте начало и конец адреса у отправителя"),
            ],
        },
        Guide {
            icon: IconName::KeyRound,
            title: tr!("Сид-фраза"),
            lead: tr!("12 или 24 слова, из которых получаются все ключи и адреса кошелька"),
            points: vec![
                tr!(
                    "Хранится в Keywarden. Кошелёк показывает её только после PIN или мастер-пароля и ненадолго"
                ),
                tr!(
                    "Запишите на бумагу и держите отдельно от компьютера: это единственная копия на случай потери базы"
                ),
            ],
            risks: vec![
                tr!("Кто знает фразу, тот распоряжается деньгами"),
                tr!("Не вводите её на сайтах, не фотографируйте и не храните в заметках"),
            ],
        },
        Guide {
            icon: IconName::ShieldKeyhole,
            title: "Passphrase",
            lead: tr!(
                "Дополнительное слово к фразе: с ним из тех же слов получается другой кошелёк"
            ),
            points: vec![tr!("Защищает деньги, если бумагу с фразой найдут")],
            risks: vec![tr!(
                "Забытый passphrase восстановить нельзя: записывайте его так же надёжно, как фразу"
            )],
        },
        Guide {
            icon: IconName::Globe,
            title: tr!("Приватность и Tor"),
            lead: tr!("Кошелёк выходит в сеть только через Tor: серверы не видят ваш IP"),
            points: vec![
                tr!(
                    "О каждом адресе сервер спрашивается отдельной цепочкой и не может связать их между собой"
                ),
                tr!(
                    "«Новая личность» меняет все цепочки разом. В настройках её можно менять по расписанию"
                ),
                tr!("Свой узел в настройках убирает зависимость от публичных серверов"),
            ],
            risks: vec![
                tr!("Сами блокчейны открыты: переводы между адресами видит любой"),
                tr!("Сайты кранов открываются в обычном браузере, не через Tor"),
            ],
        },
        Guide {
            icon: IconName::RotateCcwClock,
            title: tr!("Связи между адресами"),
            lead: tr!("Блокчейн открыт: по нему видно, какие адреса принадлежат одному человеку"),
            points: vec![
                tr!("Новый адрес ни с чем не связан: по нему нельзя сказать, чей он"),
                tr!(
                    "Вкладка «Связи» у Bitcoin показывает, какие ваши адреса уже связаны и какой транзакцией"
                ),
            ],
            risks: vec![
                tr!(
                    "Когда монеты с двух адресов уходят одной транзакцией, оба адреса считаются вашими, и это навсегда"
                ),
                tr!("Повторный приём на тот же адрес связывает все поступления на него"),
            ],
        },
        Guide {
            icon: IconName::SlidersHorizontal,
            title: tr!("Адреса, счёт и вид адреса"),
            lead: tr!("Из одной фразы выводится сколько угодно адресов, и кошелёк находит их сам"),
            points: vec![
                tr!("Пока кошелёк создан здесь, вид адреса и номер счёта менять не нужно"),
                tr!(
                    "Кошелёк перенесён из другой программы, а баланс не виден: попробуйте другой вид адреса или счёт"
                ),
            ],
            risks: vec![],
        },
        Guide {
            icon: IconName::WandSparkles,
            title: tr!("Проверочные сети"),
            lead: tr!("Копии настоящих сетей, где монеты ничего не стоят"),
            points: vec![
                tr!("Включаются в настройках или по Ctrl+T"),
                tr!("Монеты раздают краны: кнопка на вкладке «Получить»"),
                tr!("Удобно, чтобы попробовать перевод без риска"),
            ],
            risks: vec![],
        },
    ]
}

fn bullet(text: &'static str, risk: bool, theme: &Theme) -> Div {
    h_flex()
        .gap_2p5()
        .items_start()
        .text_sm()
        .child(
            div()
                .mt(px(7.))
                .size(px(6.))
                .flex_shrink_0()
                .rounded_full()
                .bg(if risk { theme.warning } else { theme.primary }),
        )
        .child(div().flex_1().min_w_0().child(text))
}

impl WalletWindow {
    pub(crate) fn open_guide(&mut self, cx: &mut Context<Self>) {
        self.page = Page::Guide;
        cx.notify();
    }

    pub(crate) fn guide_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let keys = ui::panel(&theme)
            .child(ui::section(
                tr!("Клавиши"),
                tr!("Всё основное делается без мыши"),
                &theme,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x_5()
                    .gap_y_2()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(ui::kbd_hint("enter", tr!("открыть сеть")))
                    .child(ui::kbd_hint("tab", tr!("вкладки сети")))
                    .child(ui::kbd_hint("escape", tr!("назад")))
                    .child(ui::kbd_hint("ctrl-c", tr!("адрес в буфер")))
                    .child(ui::kbd_hint("ctrl-r", tr!("обновить")))
                    .child(ui::kbd_hint("ctrl-h", tr!("скрыть суммы")))
                    .child(ui::kbd_hint("alt-down", tr!("другой кошелёк")))
                    .child(ui::kbd_hint("ctrl-n", tr!("новый кошелёк")))
                    .child(ui::kbd_hint("ctrl-shift-r", tr!("сид-фраза")))
                    .child(ui::kbd_hint("ctrl-t", tr!("проверочные сети")))
                    .child(ui::kbd_hint("ctrl-,", tr!("настройки")))
                    .child(ui::kbd_hint("f1", tr!("справка"))),
            );
        v_flex()
            .size_full()
            .child(Self::page_head(
                IconName::Info,
                tr!("Справка").into(),
                tr!("Как пользоваться кошельком и чего остерегаться").into(),
                Button::new("guide-back")
                    .outline()
                    .icon(IconName::ArrowLeft)
                    .label(tr!("К кошельку"))
                    .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                &theme,
            ))
            .child(
                div()
                    .id("guide-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .p_6()
                            .gap_5()
                            .children(guides().into_iter().map(|g| {
                                ui::panel(&theme)
                                    .child(
                                        h_flex()
                                            .gap_3()
                                            .px_4()
                                            .py_3p5()
                                            .child(
                                                Icon::new(g.icon).small().text_color(theme.primary),
                                            )
                                            .child(
                                                v_flex()
                                                    .min_w_0()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child(g.title),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .child(g.lead),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .gap_2()
                                            .px_4()
                                            .py_3()
                                            .border_t_1()
                                            .border_color(theme.table_row_border)
                                            .children(
                                                g.points
                                                    .into_iter()
                                                    .map(|p| bullet(p, false, &theme)),
                                            )
                                            .children(
                                                g.risks
                                                    .into_iter()
                                                    .map(|p| bullet(p, true, &theme)),
                                            ),
                                    )
                            }))
                            .child(keys)
                            .child(div().h(px(8.))),
                    ),
            )
            .into_any_element()
    }
}
