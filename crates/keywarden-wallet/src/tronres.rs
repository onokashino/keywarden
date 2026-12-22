//! Ресурсы TRON. Перевод в этой сети тратит не монеты, а ресурсы адреса: пропускную
//! способность (обычные переводы) и энергию (переводы токенов). Немного пропускной
//! способности сеть даёт каждому бесплатно, остальное даёт заморозка TRX. Если ресурса не
//! хватает, сеть сжигает за него TRX. Здесь: сколько ресурсов у адреса, во что обойдётся
//! перевод и подготовка заморозки.

use crate::chains;
use crate::sendui::Stage;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_core::tron::StakeKind;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;
pub(crate) use keywarden_wallet_core::tronres::*;

impl WalletWindow {
    pub(crate) fn load_resources(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.acct else { return };
        let (server, tor, from, epoch) = (
            self.acct_server(),
            self.tor.clone(),
            form.from.clone(),
            self.epoch,
        );
        self.tasks.push(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { load(&*tor, &server, &from) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let (true, Some(form)) = (this.epoch == epoch, &mut this.acct) {
                    form.resources = Some(found);
                    cx.notify();
                }
            });
        }));
        self.load_voting(cx);
    }

    /// Голоса, награда и представители: отдельным запросом, ресурсы его не ждут.
    fn load_voting(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.acct else { return };
        let (server, tor, from, epoch) = (
            self.acct_server(),
            self.tor.clone(),
            form.from.clone(),
            self.epoch,
        );
        self.tasks.push(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { voting(&*tor, &server, &from) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let (true, Some(form)) = (this.epoch == epoch, &mut this.acct) {
                    form.voting = Some(found);
                    cx.notify();
                }
            });
        }));
    }

    /// Отдать все голоса одному представителю (`to`) или, без него, забрать награду.
    fn vote(&mut self, to: Option<String>, cx: &mut Context<Self>) {
        let Some(form) = &self.acct else { return };
        let (Stage::Edit, Some(Ok(v))) = (&form.stage, &form.voting) else {
            return;
        };
        let votes = match to {
            Some(to) if v.power > 0 => vec![(to, v.power)],
            Some(_) => {
                return self.acct_fail(
                    tr!("Голосов нет: их даёт замороженный TRX, один голос за один TRX").into(),
                    cx,
                );
            }
            None => vec![],
        };
        let (server, tor, from, epoch) = (
            self.acct_server(),
            self.tor.clone(),
            form.from.clone(),
            self.epoch,
        );
        if let Some(form) = &mut self.acct {
            form.staking = true;
        }
        self.acct_stage(Stage::Busy(tr!("Собираю операцию").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let raw = cx
                .background_spawn(async move { vote_raw(&*tor, &server, &from, &votes) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match raw {
                    Ok(raw) => this.acct_sign(raw, cx),
                    Err(e) => this.acct_fail(e, cx),
                }
            });
        }));
    }

    /// Карточка «Голоса и награда»: что даёт замороженный TRX сверх ресурсов.
    pub(crate) fn voting_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let test = self.config.testnet;
        let panel = ui::panel(&theme).child(ui::section(
            tr!("Голоса и награда"),
            tr!("Замороженный TRX даёт голоса: один за один TRX. За голоса представители сети платят награду, её можно забирать раз в сутки"),
            &theme,
        ));
        let note = |text: String, color: Hsla| {
            div()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(theme.table_row_border)
                .text_sm()
                .text_color(color)
                .child(text)
        };
        let Some(form) = &self.acct else {
            return panel;
        };
        let v = match &form.voting {
            None => {
                return panel.child(ui::loading(tr!("Спрашиваю сеть о голосах"), 4, &theme));
            }
            Some(Err(e)) => return panel.child(note(e.clone(), theme.danger)),
            Some(Ok(v)) => v,
        };
        let busy = !matches!(form.stage, Stage::Edit) || self.watching(Coin::Tron);
        let mine = |address: &str| v.votes.iter().find(|(a, _)| a == address).map(|(_, n)| *n);
        panel
            .child(ui::row(
                tr!("Голоса"),
                div()
                    .text_sm()
                    .font_family(theme.mono_font_family.clone())
                    .child(tr!(
                        "отдано {used} из {power}",
                        used = v.used,
                        power = v.power
                    )),
                &theme,
            ))
            .child(ui::row(
                tr!("Награда"),
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(self.money(u128::from(v.reward), Coin::Tron)),
                    )
                    .when(v.reward > 0, |d| {
                        d.child(
                            Button::new("claim-reward")
                                .outline()
                                .label(tr!("Забрать"))
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| this.vote(None, cx))),
                        )
                    }),
                &theme,
            ))
            .children(v.witnesses.iter().enumerate().map(|(ix, w)| {
                let to = w.address.clone();
                h_flex()
                    .id(("witness", ix))
                    .h(px(40.))
                    .flex_shrink_0()
                    .gap_3()
                    .px_4()
                    .border_t_1()
                    .border_color(theme.table_row_border)
                    .child(
                        div()
                            .w(px(28.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child((ix + 1).to_string()),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(
                        if w.site.is_empty() {
                            crate::shell::short(&w.address)
                        } else {
                            w.site.clone()
                        },
                    ))
                    .when_some(mine(&w.address), |d, n| {
                        d.child(ui::badge(tr!("ваших голосов: {n}", n = n), theme.primary))
                    })
                    .child(
                        div()
                            .w(px(150.))
                            .flex_shrink_0()
                            .text_right()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(tr!("голосов: {n}", n = w.votes)),
                    )
                    .child(
                        Button::new(("vote", ix))
                            .ghost()
                            .small()
                            .label(tr!("Отдать все голоса"))
                            .disabled(busy || v.power == 0)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.vote(Some(to.clone()), cx)),
                            ),
                    )
            }))
            .when(test, |p| {
                p.child(note(
                    tr!("В Testnet награда не настоящая, как и монеты").into(),
                    theme.muted_foreground,
                ))
            })
    }

    /// Операция попадает в блок через несколько секунд: тогда и ресурсы станут другими.
    pub(crate) fn reload_resources_soon(&mut self, cx: &mut Context<Self>) {
        self.tasks.push(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(5))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.coin == Coin::Sol {
                    this.load_sol_stake(cx)
                } else {
                    this.load_resources(cx)
                }
            });
        }));
    }

    fn stake(&mut self, kind: StakeKind, cx: &mut Context<Self>) {
        let Some(form) = &self.acct else { return };
        let (Stage::Edit, Some(Ok(r)), Some(Ok(balance))) =
            (&form.stage, &form.resources, &form.balance)
        else {
            return;
        };
        let energy = form.stake_energy;
        let text = form.stake_amount.read(cx).value().trim().to_string();
        let amount = match kind {
            StakeKind::Withdraw => Ok(0),
            _ => keywarden_core::evm::parse_units(&text, 6)
                .and_then(|v| u64::try_from(v).map_err(|_| tr!("слишком много").to_string())),
        };
        let frozen = if energy {
            r.frozen_energy
        } else {
            r.frozen_bandwidth
        };
        // сама операция тоже занимает место в блоке: на него должно остаться
        let fee = u128::from(r.burn_for_transfer());
        let amount = amount.and_then(|a| match kind {
            StakeKind::Freeze if a < 1_000_000 => Err(tr!("Заморозить можно от 1 TRX").into()),
            StakeKind::Unfreeze if a == 0 || a > frozen => {
                Err(tr!("Столько ради этого ресурса не заморожено").into())
            }
            // свободными TRX платится только заморозка; остальным хватит комиссии
            StakeKind::Freeze if u128::from(a) + fee > *balance => {
                Err(tr!("не хватает средств вместе с комиссией").into())
            }
            _ if fee > *balance => Err(tr!("не хватает средств вместе с комиссией").into()),
            _ => Ok(a),
        });
        let amount = match amount {
            Ok(a) => a,
            Err(e) => return self.acct_fail(e, cx),
        };
        let (server, tor, from, epoch) = (
            self.acct_server(),
            self.tor.clone(),
            form.from.clone(),
            self.epoch,
        );
        if let Some(form) = &mut self.acct {
            form.staking = true;
        }
        self.acct_stage(Stage::Busy(tr!("Собираю операцию").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let raw = cx
                .background_spawn(
                    async move { stake_raw(&*tor, &server, &from, kind, amount, energy) },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match raw {
                    Ok(raw) => this.acct_sign(raw, cx),
                    Err(e) => this.acct_fail(e, cx),
                }
            });
        }));
    }

    pub(crate) fn resources_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let test = self.config.testnet;
        let trx = move |sun: u64| chains::amount(u128::from(sun), Coin::Tron, test);
        let panel = ui::panel(&theme).child(ui::section(
            tr!("Ресурсы"),
            tr!(
                "Переводы тратят пропускную способность, переводы токенов ещё и энергию. Чего не хватает, сеть берёт в TRX"
            ),
            &theme,
        ));
        let note = |text: String| {
            div()
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(theme.table_row_border)
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let refresh = |cx: &mut Context<Self>| {
            Button::new("res-refresh")
                .outline()
                .icon(IconName::RefreshCw)
                .label(tr!("Обновить"))
                .on_click(cx.listener(|this, _, _, cx| this.load_resources(cx)))
        };
        let Some(form) = &self.acct else {
            return panel.child(note(tr!("Готовлю форму").into()));
        };
        let r = match &form.resources {
            None => return panel.child(ui::loading(tr!("Спрашиваю сеть"), 3, &theme)),
            Some(Err(e)) => {
                return panel
                    .child(note(e.clone()))
                    .child(ui::footer(&theme).child(refresh(cx)));
            }
            Some(Ok(r)) => r,
        };
        // значение и пояснение под ним
        let pair = |main: String, sub: String| {
            v_flex().child(div().text_sm().child(main)).child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(sub),
            )
        };
        let left = |(now, all): (u64, u64)| tr!("{left} из {all}", left = now, all = all);
        let (low, high) = (
            r.burn_for_token(TOKEN_ENERGY.0),
            r.burn_for_token(TOKEN_ENERGY.1),
        );
        let busy = !matches!(form.stage, Stage::Edit);
        let panel = panel
            .child(ui::row(
                tr!("Пропускная способность"),
                pair(
                    left(r.bandwidth),
                    match r.burn_for_transfer() {
                        0 => tr!("хватает на перевод TRX: комиссии не будет").into(),
                        fee => tr!("на перевод TRX не хватает: сгорит {fee}", fee = trx(fee)),
                    },
                ),
                &theme,
            ))
            .child(ui::row(
                tr!("Энергия"),
                pair(
                    left(r.energy),
                    if high == 0 {
                        tr!("хватает на перевод токена: комиссии не будет").into()
                    } else {
                        tr!(
                            "перевод токена сожжёт от {low} до {high}",
                            low = trx(low),
                            high = trx(high)
                        )
                    },
                ),
                &theme,
            ))
            .child(ui::row(
                tr!("Заморожено"),
                pair(
                    trx(r.frozen_energy + r.frozen_bandwidth),
                    tr!(
                        "ради энергии {energy}, ради пропускной способности {bandwidth}",
                        energy = trx(r.frozen_energy),
                        bandwidth = trx(r.frozen_bandwidth)
                    ),
                ),
                &theme,
            ))
            .when(!r.unfreezing.is_empty(), |p| {
                p.child(ui::row(
                    tr!("Размораживается"),
                    v_flex().children(r.unfreezing.iter().map(|(amount, at)| {
                        let day = chrono::DateTime::from_timestamp_millis(*at as i64)
                            .map(|t| {
                                t.with_timezone(&chrono::Local)
                                    .format("%d.%m.%Y")
                                    .to_string()
                            })
                            .unwrap_or_default();
                        div().text_sm().child(tr!(
                            "{amount}, можно забрать {day}",
                            amount = trx(*amount),
                            day = day
                        ))
                    })),
                    &theme,
                ))
            })
            .when(r.withdrawable > 0, |p| {
                p.child(ui::row(
                    tr!("Можно забрать"),
                    h_flex()
                        .gap_3()
                        .child(div().text_sm().child(trx(r.withdrawable)))
                        .child(
                            Button::new("res-withdraw")
                                .primary()
                                .label(tr!("Забрать"))
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.stake(StakeKind::Withdraw, cx)
                                })),
                        ),
                    &theme,
                ))
            })
            .child(ui::row(
                tr!("Ресурс"),
                crate::shell::hug(ui::segmented(
                    "res-kind",
                    vec![
                        (None, tr!("Энергия").to_string()),
                        (None, tr!("Пропускная способность").to_string()),
                    ],
                    usize::from(!form.stake_energy),
                    cx,
                    |this, ix, _, cx| {
                        if let Some(form) = &mut this.acct {
                            form.stake_energy = ix == 0;
                        }
                        cx.notify();
                    },
                )),
                &theme,
            ))
            .child(ui::row(
                tr!("Сколько TRX"),
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&form.stake_amount)),
                    )
                    .child(
                        Button::new("res-freeze")
                            .primary()
                            .label(tr!("Заморозить"))
                            .disabled(busy)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.stake(StakeKind::Freeze, cx)),
                            ),
                    )
                    .child(
                        Button::new("res-unfreeze")
                            .outline()
                            .label(tr!("Разморозить"))
                            .disabled(busy)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.stake(StakeKind::Unfreeze, cx)),
                            ),
                    ),
                &theme,
            ))
            .when(matches!(form.stage, Stage::NeedAuth(_)), |p| {
                p.child(self.acct_auth_row(form, cx))
            });
        let status = match (&form.stage, &form.error) {
            (Stage::Busy(what), _) => (what.clone(), theme.muted_foreground),
            (_, Some(e)) => (e.clone(), theme.danger),
            (Stage::NeedAuth(_), None) => (
                tr!("Keywarden просит подтвердить, что это вы").to_string(),
                theme.muted_foreground,
            ),
            _ => (
                tr!(
                    "Замороженные TRX остаются вашими и дают ресурсы каждый день. Разморозка занимает 14 дней"
                )
                .to_string(),
                theme.muted_foreground,
            ),
        };
        panel.child(
            ui::footer(&theme)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(status.1)
                        .child(status.0),
                )
                .child(refresh(cx)),
        )
    }
}
