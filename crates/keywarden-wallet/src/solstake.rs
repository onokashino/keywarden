//! Стейкинг Solana: свои счета стейка, валидаторы и три операции (отдать в стейк,
//! остановить, вывести). Счета стейка выводятся из своего адреса, поэтому кошелёк находит
//! их одним запросом, а Keywarden при подписи сам проверяет, что счёт ваш.

use crate::acctui::AcctForm;
use crate::sendui::Stage;
use crate::shell::short;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::sol::{self, StakeOp};
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;

use keywarden_wallet_core::solstake::State;
pub(crate) use keywarden_wallet_core::solstake::*;

impl WalletWindow {
    pub(crate) fn load_sol_stake(&mut self, cx: &mut Context<Self>) {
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
                    form.sol_stake = Some(found);
                    cx.notify();
                }
            });
        }));
    }

    /// Собрать операцию и отдать на подпись Keywarden.
    fn sol_stake_go(&mut self, op: StakeOp, cx: &mut Context<Self>) {
        let Some(form) = &mut self.acct else { return };
        if !matches!(form.stage, Stage::Edit) {
            return;
        }
        form.staking = true;
        let (from, level) = (form.from.clone(), form.priority);
        let (server, tor, epoch) = (self.acct_server(), self.tor.clone(), self.epoch);
        self.acct_stage(Stage::Busy(tr!("Собираю операцию").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let built = cx
                .background_spawn(async move { message(&*tor, &server, &from, op, level) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match built {
                    Ok(m) => this.acct_sign(m, cx),
                    Err(e) => this.acct_fail(e, cx),
                }
            });
        }));
    }

    /// Новый стейк из полей формы: валидатор и сумма.
    fn sol_stake_new(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.acct else { return };
        let Some(Ok(staking)) = &form.sol_stake else {
            return;
        };
        let planned = (|| {
            let number = staking.free.ok_or_else(|| {
                tr!("Свободных счетов стейка не осталось: выведите один из остановленных")
                    .to_string()
            })?;
            let vote = sol::parse_address(form.stake_to.read(cx).value().trim())
                .map_err(|_| tr!("Укажите адрес валидатора или выберите из списка").to_string())?;
            let text = form.stake_amount.read(cx).value().trim().replace(',', ".");
            let amount = keywarden_core::evm::parse_units(&text, 9)
                .ok()
                .and_then(|v| u64::try_from(v).ok())
                .ok_or_else(|| tr!("Укажите сумму числом").to_string())?;
            if amount < staking.min {
                return Err(tr!(
                    "Слишком мало: сеть принимает в стейк не меньше {min} SOL",
                    min = sol_text(staking.min)
                ));
            }
            // сверх суммы на счёт стейка кладётся его залог
            let lamports = amount
                .checked_add(sol::STAKE_RENT)
                .ok_or_else(|| tr!("Укажите сумму числом").to_string())?;
            // на адресе должно остаться на комиссии: иначе стейк будет нечем остановить
            let need = u128::from(lamports) + 2_000_000;
            if matches!(&form.balance, Some(Ok(have)) if *have < need) {
                return Err(tr!("Столько на адресе нет: оставьте немного на комиссии").into());
            }
            Ok(StakeOp::Delegate {
                number,
                lamports,
                vote,
            })
        })();
        match planned {
            Ok(op) => self.sol_stake_go(op, cx),
            Err(e) => self.acct_fail(e, cx),
        }
    }

    pub(crate) fn sol_stake_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let panel = ui::panel(&theme).child(ui::section(
            tr!("Стейкинг"),
            tr!("Монеты в стейке остаются вашими и приносят награду от валидатора. Остановленный стейк освобождается с концом эпохи, это до двух-трёх дней"),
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
        let staking = match &form.sol_stake {
            None => {
                return panel.child(ui::loading(tr!("Спрашиваю сеть о стейках"), 4, &theme));
            }
            Some(Err(e)) => return panel.child(note(e.clone(), theme.danger)),
            Some(Ok(s)) => s,
        };
        let busy = !matches!(form.stage, Stage::Edit) || self.watching(Coin::Sol);
        let unit = if self.config.testnet { "tSOL" } else { "SOL" };
        let line = || {
            h_flex()
                .min_h(px(40.))
                .flex_shrink_0()
                .gap_3()
                .px_4()
                .border_t_1()
                .border_color(theme.table_row_border)
        };
        let mono = |text: String| {
            div()
                .flex_shrink_0()
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let panel = panel
            .when(staking.accounts.is_empty(), |p| {
                p.child(note(tr!("Стейков пока нет").into(), theme.muted_foreground))
            })
            .children(staking.accounts.iter().enumerate().map(|(ix, a)| {
                let (label, color) = match a.state {
                    State::Activating => (tr!("включается"), theme.muted_foreground),
                    State::Active => (tr!("работает"), theme.success),
                    State::Deactivating => (tr!("останавливается"), theme.muted_foreground),
                    State::Free => (tr!("свободен"), theme.primary),
                };
                let stake = sol::parse_address(&a.address).unwrap_or_default();
                let lamports = a.lamports;
                let action = match a.state {
                    State::Activating | State::Active => {
                        Some((tr!("Остановить"), StakeOp::Deactivate { stake }))
                    }
                    // выводится всё: тогда сеть закрывает счёт и возвращает залог
                    State::Free => Some((tr!("Вывести"), StakeOp::Withdraw { stake, lamports })),
                    State::Deactivating => None,
                };
                line()
                    .id(("sol-stake", ix))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(format!("{} {unit}", sol_text(a.lamports))),
                    )
                    .child(ui::badge(label, color))
                    .when_some(a.voter.as_ref(), |d, voter| {
                        d.child(mono(tr!("валидатор {vote}", vote = short(voter))))
                    })
                    .when_some(action, |d, (label, op)| {
                        d.child(
                            Button::new(("sol-stake-act", ix))
                                .ghost()
                                .small()
                                .label(label)
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.sol_stake_go(op.clone(), cx)
                                })),
                        )
                    })
            }))
            .child(ui::row(
                tr!("Валидатор"),
                Input::new(&form.stake_to),
                &theme,
            ))
            .child(ui::row(
                tr!("Сумма"),
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&form.stake_amount)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(unit),
                    )
                    .child(
                        Button::new("sol-stake-new")
                            .primary()
                            .label(tr!("Отдать в стейк"))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.sol_stake_new(cx))),
                    ),
                &theme,
            ))
            .children(staking.validators.iter().enumerate().map(|(ix, v)| {
                let vote = v.vote.clone();
                line()
                    .id(("sol-validator", ix))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .child(short(&v.vote)),
                    )
                    .child(mono(tr!("комиссия {n}%", n = v.commission)))
                    .child(mono(tr!(
                        "в стейке {amount}",
                        amount = format!("{} {unit}", v.stake / 1_000_000_000)
                    )))
                    .child(
                        Button::new(("sol-validator-pick", ix))
                            .ghost()
                            .small()
                            .label(tr!("Выбрать"))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if let Some(form) = &this.acct {
                                    let to = form.stake_to.clone();
                                    to.update(cx, |i, cx| i.set_value(vote.clone(), w, cx));
                                }
                            })),
                    )
            }))
            .when(matches!(form.stage, Stage::NeedAuth(_)), |p| {
                p.child(self.acct_auth_row(form, cx))
            });
        panel.child(self.sol_stake_footer(form, cx))
    }

    fn sol_stake_footer(&self, form: &AcctForm, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let status = match (&form.stage, &form.error) {
            (Stage::Busy(what), _) => (what.clone(), theme.muted_foreground),
            (_, Some(e)) => (e.clone(), theme.danger),
            (Stage::NeedAuth(_), None) => (
                tr!("Keywarden просит подтвердить, что это вы").to_string(),
                theme.muted_foreground,
            ),
            _ => (
                match &form.sol_stake {
                    Some(Ok(s)) => tr!(
                        "В стейк не меньше {min} SOL, сверх суммы {rent} SOL залога счёта: он вернётся при выводе. Крупнейшие валидаторы в списке пропущены",
                        min = sol_text(s.min),
                        rent = sol_text(sol::STAKE_RENT)
                    ),
                    _ => String::new(),
                },
                theme.muted_foreground,
            ),
        };
        ui::footer(&theme)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(status.1)
                    .child(status.0),
            )
            .child(
                Button::new("sol-stake-refresh")
                    .ghost()
                    .small()
                    .icon(IconName::RefreshCw)
                    .label(tr!("Обновить"))
                    .on_click(cx.listener(|this, _, _, cx| this.load_sol_stake(cx))),
            )
    }
}
