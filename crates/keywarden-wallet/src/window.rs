//! Окно кошелька: записи «Криптокошелёк» из базы и аккаунт Bitcoin выбранной записи.

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{Event, Request, Response};
use keywarden_core::model::{EntryKind, EntrySummary};
use keywarden_core::search::Filter;
use keywarden_core::tr;
use keywarden_core::wallet_derive::{Coin, Script, parse_xpub};
use keywarden_kit::client::{self, CallError};
use keywarden_kit::ui;

enum State {
    Loading,
    Locked,
    Unavailable(String),
    Ready,
}

/// Аккаунт Bitcoin выбранной записи: только открытое.
struct Account {
    fingerprint: String,
    path: String,
    /// первый адрес для получения
    address: String,
}

pub struct WalletWindow {
    state: State,
    wallets: Vec<EntrySummary>,
    selected: Option<String>,
    account: Option<Result<Account, String>>,
    copied: bool,
    tasks: Vec<Task<()>>,
}

/// Первый адрес аккаунта считается здесь, из открытого ключа: демон для этого не нужен.
fn first_address(xpub: &str) -> Result<String, String> {
    parse_xpub(xpub)?.address(Coin::Btc, Script::Segwit, 0, 0)
}

impl WalletWindow {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            state: State::Loading,
            wallets: vec![],
            selected: None,
            account: None,
            copied: false,
            tasks: vec![],
        };
        this.tasks.push(client::subscribe(cx, |this, e, cx| {
            if matches!(e, Event::Locked | Event::Unlocked | Event::Changed) {
                this.load(cx);
            }
        }));
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let req = Request::Search {
            query: String::new(),
            limit: 500,
            filter: Filter {
                kind: Some(EntryKind::CryptoWallet),
                ..Default::default()
            },
        };
        self.tasks.push(client::call(cx, req, |this, res, cx| {
            match res {
                Ok(Response::Entries { entries }) => {
                    this.state = State::Ready;
                    this.wallets = entries;
                    let keep = this
                        .selected
                        .take()
                        .filter(|id| this.wallets.iter().any(|w| &w.id == id))
                        .or_else(|| this.wallets.first().map(|w| w.id.clone()));
                    match keep {
                        Some(id) => this.select(id, cx),
                        None => this.account = None,
                    }
                }
                Ok(_) => {}
                Err(CallError::Locked) => {
                    this.state = State::Locked;
                    this.account = None;
                }
                Err(e) => this.state = State::Unavailable(e.message()),
            }
            cx.notify();
        }));
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        self.selected = Some(id.clone());
        self.account = None;
        self.copied = false;
        let req = Request::WalletAccount {
            id: id.clone(),
            network: "bitcoin".into(),
            script: "segwit".into(),
            account: 0,
        };
        self.tasks.push(client::call(cx, req, move |this, res, cx| {
            // ответ на прошлый выбор не должен затереть текущий
            if this.selected.as_deref() != Some(id.as_str()) {
                return;
            }
            this.account = Some(match res {
                Ok(Response::WalletAccount {
                    xpub,
                    fingerprint,
                    path,
                }) => first_address(&xpub).map(|address| Account {
                    fingerprint,
                    path,
                    address,
                }),
                Ok(_) => Err(tr!("неожиданный ответ Keywarden").into()),
                Err(e) => Err(e.message()),
            });
            cx.notify();
        }));
        cx.notify();
    }

    fn notice(icon: IconName, title: String, text: String, cx: &App) -> Div {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(ui::icon_tile(icon, 48., theme))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(420.))
                    .text_center()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(text),
            )
    }

    fn list(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        v_flex()
            .w(px(260.))
            .flex_shrink_0()
            .h_full()
            .p_2()
            .gap_1()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .children(self.wallets.iter().map(|w| {
                let active = self.selected.as_deref() == Some(w.id.as_str());
                let id = w.id.clone();
                h_flex()
                    .id(SharedString::from(format!("wallet-{}", w.id)))
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .when(active, |d| d.bg(theme.secondary))
                    .hover(|d| d.bg(theme.secondary))
                    .child(ui::icon_tile(IconName::Wallet, 28., &theme))
                    .child(div().min_w_0().truncate().text_sm().child(w.title.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(id.clone(), cx)))
            }))
    }

    fn detail(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let title = self
            .wallets
            .iter()
            .find(|w| Some(w.id.as_str()) == self.selected.as_deref())
            .map(|w| w.title.clone())
            .unwrap_or_default();
        let body = match &self.account {
            None => div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(tr!("Читаю кошелёк")),
            Some(Err(e)) => div().text_sm().text_color(theme.danger).child(e.clone()),
            Some(Ok(a)) => {
                let address = a.address.clone();
                v_flex()
                    .gap_4()
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(ui::field_label(tr!("Адрес для получения"), &theme))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .px_3()
                                            .py_2()
                                            .rounded_md()
                                            .bg(theme.secondary)
                                            .text_sm()
                                            .font_family(theme.mono_font_family.clone())
                                            .child(a.address.clone()),
                                    )
                                    .child(
                                        Button::new("copy")
                                            .outline()
                                            .label(if self.copied {
                                                tr!("Скопировано")
                                            } else {
                                                tr!("Скопировать")
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    address.clone(),
                                                ));
                                                this.copied = true;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .font_family(theme.mono_font_family.clone())
                            .child(format!("m/{} · {}", a.path, a.fingerprint)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(tr!(
                                "Сеть ещё не подключена: баланс и отправка появятся позже"
                            )),
                    )
            }
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_6()
            .gap_5()
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(ui::badge("Bitcoin", theme.primary)),
            )
            .child(body)
    }
}

impl Render for WalletWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        window.set_rem_size(theme.font_size);
        let content = match &self.state {
            State::Loading => div().size_full(),
            State::Locked => Self::notice(
                IconName::Lock,
                tr!("База заблокирована").into(),
                tr!("Разблокируйте Keywarden: кошелёк берёт ключи из него").into(),
                cx,
            ),
            State::Unavailable(e) => Self::notice(
                IconName::Wallet,
                tr!("Keywarden не отвечает").into(),
                e.clone(),
                cx,
            ),
            State::Ready if self.wallets.is_empty() => Self::notice(
                IconName::Wallet,
                tr!("Кошельков пока нет").into(),
                tr!(
                    "Добавьте в Keywarden запись «Криптокошелёк» с сид-фразой, и она появится здесь"
                )
                .into(),
                cx,
            ),
            State::Ready => h_flex()
                .size_full()
                .items_start()
                .child(self.list(cx))
                .child(self.detail(cx)),
        };
        div()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(theme.font_family.clone())
            .child(content)
    }
}

pub fn options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(920.), px(600.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Keywarden Wallet".into()),
            ..Default::default()
        }),
        app_id: Some("keywarden-wallet".into()),
        window_min_size: Some(size(px(680.), px(420.))),
        ..Default::default()
    }
}
