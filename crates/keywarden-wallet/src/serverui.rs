//! Окно «Сервер сети»: открытые серверы без ключа с замером ответа и поле для своего.
//! Замер идёт тем же путём, что и обычные запросы (через Tor), поэтому показывает то время,
//! с которым кошелёк будет работать на самом деле.

use crate::chains;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;

pub(crate) struct ServerPick {
    coin: Coin,
    /// свой адрес сервера
    input: Entity<InputState>,
    /// серверы и ответ каждого: время в миллисекундах или причина отказа
    servers: Vec<(String, Option<Result<u64, String>>)>,
    /// номер замера: ответы прошлого замера не попадают в новый
    round: u32,
}

/// Порядок строк: сначала ответившие, быстрые выше; потом те, кого ещё ждём; отказы внизу.
fn rank(reply: &Option<Result<u64, String>>) -> (u8, u64) {
    match reply {
        Some(Ok(ms)) => (0, *ms),
        None => (1, 0),
        Some(Err(_)) => (2, 0),
    }
}

impl WalletWindow {
    pub(crate) fn open_servers(&mut self, coin: Coin, window: &mut Window, cx: &mut Context<Self>) {
        let test = self.config.testnet;
        let own = self.config.servers.get(&chains::server_key(coin, test)).cloned();
        let mut servers: Vec<String> = chains::known_servers(coin, test)
            .into_iter()
            .map(String::from)
            .collect();
        // свой сервер, которого нет в списке, меряется вместе со всеми
        if let Some(own) = &own
            && !servers.contains(own)
        {
            servers.push(own.clone());
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(chains::server_kind(coin)));
        cx.subscribe_in(&input, window, move |this, _, ev: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.servers_own(cx);
            }
        })
        .detach();
        input.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.server_pick = Some(ServerPick {
            coin,
            input,
            servers: servers.into_iter().map(|s| (s, None)).collect(),
            round: 0,
        });
        self.servers_ping(cx);
    }

    /// Замерить все серверы заново: каждый отдельной задачей, ответы приходят по готовности.
    fn servers_ping(&mut self, cx: &mut Context<Self>) {
        let Some(pick) = &mut self.server_pick else {
            return;
        };
        pick.round += 1;
        let (coin, round) = (pick.coin, pick.round);
        let list: Vec<String> = pick
            .servers
            .iter_mut()
            .map(|(server, reply)| {
                *reply = None;
                server.clone()
            })
            .collect();
        for server in list {
            let tor = self.tor.clone();
            self.tasks.push(cx.spawn(async move |this, cx| {
                let asked = server.clone();
                let reply = cx
                    .background_spawn(async move { chains::ping(&*tor, coin, &asked) })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let Some(pick) = this.server_pick.as_mut().filter(|p| p.round == round) else {
                        return;
                    };
                    if let Some(row) = pick.servers.iter_mut().find(|(s, _)| *s == server) {
                        row.1 = Some(reply);
                    }
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    /// Выбрать сервер. Сервер по умолчанию не записывается в настройки: тогда кошелёк
    /// сам перейдёт на новый, если встроенный адрес сменится.
    fn servers_choose(&mut self, server: String, cx: &mut Context<Self>) {
        let Some(pick) = self.server_pick.take() else {
            return;
        };
        let (coin, test) = (pick.coin, self.config.testnet);
        let key = chains::server_key(coin, test);
        if server == chains::default_server(coin, test) {
            self.config.servers.remove(&key);
        } else {
            self.config.servers.insert(key, server);
        }
        self.config.save();
        self.send = None;
        self.evm = None;
        self.acct = None;
        self.fetch(coin, true, cx);
        cx.notify();
    }

    fn servers_own(&mut self, cx: &mut Context<Self>) {
        let Some(pick) = &self.server_pick else {
            return;
        };
        let url = pick.input.read(cx).value().trim().to_string();
        if url.is_empty() {
            return;
        }
        if !chains::server_ok(pick.coin, &url) {
            return self.flash(
                tr!(
                    "{network}: адрес сервера начинается с https:// или http://, у Electrum с ssl:// или tcp://",
                    network = pick.coin.label()
                ),
                cx,
            );
        }
        self.servers_choose(url, cx);
    }

    pub(crate) fn servers_overlay(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let pick = self.server_pick.as_ref()?;
        let theme = cx.theme().clone();
        let (coin, test) = (pick.coin, self.config.testnet);
        let default = chains::default_server(coin, test);
        let current = self
            .config
            .servers
            .get(&chains::server_key(coin, test))
            .cloned()
            .unwrap_or_else(|| default.to_string());
        let mut order: Vec<usize> = (0..pick.servers.len()).collect();
        order.sort_by_key(|ix| rank(&pick.servers[*ix].1));
        let fastest = order
            .first()
            .filter(|ix| matches!(pick.servers[**ix].1, Some(Ok(_))))
            .copied();
        let rows = order.into_iter().map(|ix| {
            let (server, reply) = &pick.servers[ix];
            let chosen = *server == current;
            let choose = server.clone();
            let time: AnyElement = match reply {
                None => Skeleton::new()
                    .h_4()
                    .w(px(56.))
                    .rounded_md()
                    .into_any_element(),
                Some(Ok(ms)) => div()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(if Some(ix) == fastest {
                        theme.success
                    } else {
                        theme.muted_foreground
                    })
                    .child(tr!("{n} мс", n = ms))
                    .into_any_element(),
                Some(Err(_)) => div()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(tr!("не отвечает"))
                    .into_any_element(),
            };
            h_flex()
                .id(("server", ix))
                .h(px(44.))
                .flex_shrink_0()
                .px_2()
                .gap_3()
                .rounded_md()
                .cursor_pointer()
                .when(chosen, |d| d.bg(theme.primary.opacity(0.16)))
                .when(!chosen, |d| d.hover(|d| d.bg(theme.secondary)))
                .child(
                    div()
                        .w(px(16.))
                        .flex_shrink_0()
                        .when(chosen, |d| {
                            d.child(
                                Icon::new(IconName::Check)
                                    .small()
                                    .text_color(theme.primary),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_family(theme.mono_font_family.clone())
                        .child(server.clone()),
                )
                .when(server == default, |d| {
                    d.child(ui::badge(tr!("по умолчанию"), theme.muted_foreground))
                })
                .when(Some(ix) == fastest, |d| {
                    d.child(ui::badge(tr!("быстрее всех"), theme.success))
                })
                .child(h_flex().w(px(96.)).flex_shrink_0().justify_end().child(time))
                .on_click(cx.listener(move |this, _, _, cx| this.servers_choose(choose.clone(), cx)))
        });
        Some(
            div()
                .id("servers-shade")
                .absolute()
                .inset_0()
                .flex()
                .items_start()
                .justify_center()
                .bg(theme.background.opacity(0.6))
                // нажатие мимо окна закрывает его без изменений
                .on_click(cx.listener(|this, _, _, cx| {
                    this.server_pick = None;
                    cx.notify();
                }))
                .child(
                    v_flex()
                        .id("servers-box")
                        .mt(px(96.))
                        .w(px(640.))
                        .max_h(px(560.))
                        .overflow_hidden()
                        .rounded_xl()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            v_flex()
                                .flex_shrink_0()
                                .px_4()
                                .pt_3p5()
                                .pb_3()
                                .gap_1()
                                .border_b_1()
                                .border_color(theme.border)
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(tr!("Сервер сети {network}", network = coin.label())),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(tr!("Открытые серверы без ключа и учётной записи. Время ответа замерено тем же путём, каким ходит кошелёк")),
                                ),
                        )
                        .child(
                            v_flex()
                                .id("servers-list")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p_2()
                                .children(rows),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .px_4()
                                .py_3()
                                .gap_2()
                                .border_t_1()
                                .border_color(theme.border)
                                .child(div().flex_1().min_w_0().child(Input::new(&pick.input).small()))
                                .child(
                                    Button::new("servers-own")
                                        .primary()
                                        .small()
                                        .label(tr!("Свой сервер"))
                                        .on_click(cx.listener(|this, _, _, cx| this.servers_own(cx))),
                                )
                                .child(
                                    Button::new("servers-again")
                                        .ghost()
                                        .small()
                                        .icon(IconName::RefreshCw)
                                        .label(tr!("Замерить снова"))
                                        .on_click(cx.listener(|this, _, _, cx| this.servers_ping(cx))),
                                ),
                        )
                        .with_animation(
                            "servers-in",
                            Animation::new(std::time::Duration::from_millis(160))
                                .with_easing(ease_out_quint()),
                            |el, t| el.opacity(t).mt(px(96. - 10. * (1. - t))),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::rank;

    #[test]
    fn fast_servers_come_first_and_dead_ones_last() {
        let mut replies = [Some(Err("x".to_string())), None, Some(Ok(900)), Some(Ok(120))];
        replies.sort_by_key(rank);
        assert_eq!(
            replies,
            [Some(Ok(120)), Some(Ok(900)), None, Some(Err("x".to_string()))]
        );
    }
}
