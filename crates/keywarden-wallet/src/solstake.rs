//! Стейкинг Solana: свои счета стейка, валидаторы и три операции (отдать в стейк,
//! остановить, вывести). Счета стейка выводятся из своего адреса, поэтому кошелёк находит
//! их одним запросом, а Keywarden при подписи сам проверяет, что счёт ваш.

use crate::acctui::AcctForm;
use crate::chains::{self, Net};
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
use serde_json::{Value, json};

/// Потолок вычислений операции стейкинга, когда платится приоритет: самая тяжёлая из них
/// (создать счёт и отдать в стейк) тратит около двадцати тысяч единиц.
const UNITS: u32 = 60_000;
/// Сколько валидаторов показывать и сколько крупнейших пропустить: стейк у средних
/// полезнее сети, чем ещё один у самых больших.
const SHOWN: usize = 8;
const SKIP_LARGEST: usize = 25;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    /// стейк включится со следующей эпохи
    Activating,
    Active,
    /// остановлен, монеты освободятся с концом эпохи
    Deactivating,
    /// монеты свободны: можно вывести
    Free,
}

/// Свой счёт стейка.
#[derive(Debug, Clone, PartialEq)]
pub struct Staked {
    pub address: String,
    /// всё, что лежит на счёте, вместе с залогом
    pub lamports: u64,
    pub state: State,
    /// счёт голосования валидатора
    pub voter: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Validator {
    pub vote: String,
    /// сколько процентов награды валидатор оставляет себе
    pub commission: u64,
    pub stake: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Staking {
    pub accounts: Vec<Staked>,
    /// номер для нового счёта стейка, если свободный ещё есть
    pub free: Option<u8>,
    /// меньше этого сеть в стейк не принимает, лампортов
    pub min: u64,
    pub validators: Vec<Validator>,
}

fn bad() -> String {
    tr!("сервер ответил не так, как ожидалось").into()
}

fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

/// Свои счета стейка из ответа `getMultipleAccounts` (по порядку номеров) и первый
/// свободный номер. Счёт, с которого выведено всё, сеть удаляет: его номер снова свободен.
fn accounts_from(reply: &Value, addresses: &[String], epoch: u64) -> (Vec<Staked>, Option<u8>) {
    let mut free = None;
    let mut found = vec![];
    for (at, address) in addresses.iter().enumerate() {
        let account = &reply["value"][at];
        let parsed = &account["data"]["parsed"];
        let Some(lamports) = number(&account["lamports"]).filter(|_| parsed.is_object()) else {
            free = free.or(u8::try_from(at).ok());
            continue;
        };
        let d = &parsed["info"]["stake"]["delegation"];
        let state = match (
            number(&d["activationEpoch"]),
            number(&d["deactivationEpoch"]),
        ) {
            (Some(on), Some(u64::MAX)) if on >= epoch => State::Activating,
            (Some(_), Some(u64::MAX)) => State::Active,
            (Some(_), Some(off)) if off >= epoch => State::Deactivating,
            _ => State::Free,
        };
        found.push(Staked {
            address: address.clone(),
            lamports,
            state,
            voter: d["voter"].as_str().map(str::to_string),
        });
    }
    (found, free)
}

fn validators_from(reply: &Value) -> Vec<Validator> {
    let mut all: Vec<Validator> = reply["current"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            Some(Validator {
                vote: v["votePubkey"].as_str()?.to_string(),
                commission: v["commission"].as_u64()?,
                stake: v["activatedStake"].as_u64()?,
            })
        })
        .collect();
    all.sort_by_key(|v| std::cmp::Reverse(v.stake));
    // в маленькой сети (тестовой) пропускать некого
    let skip = if all.len() > 4 * SKIP_LARGEST {
        SKIP_LARGEST
    } else {
        0
    };
    all.into_iter()
        .skip(skip)
        // кто забирает больше десятой части награды, тому здесь не место
        .filter(|v| v.commission <= 10)
        .take(SHOWN)
        .collect()
}

pub fn load(net: &dyn Net, server: &str, from: &str) -> Result<Staking, String> {
    let owner = sol::parse_address(from)?;
    let addresses: Vec<String> = (0..sol::STAKE_ACCOUNTS)
        .map(|n| sol::address_text(&sol::stake_account(&owner, n)))
        .collect();
    let ask = |method: &str, params: Value| chains::rpc(net, from, server, method, params);
    let epoch = number(&ask("getEpochInfo", json!([]))?["epoch"]).ok_or_else(bad)?;
    let reply = ask(
        "getMultipleAccounts",
        json!([addresses, {"encoding": "jsonParsed"}]),
    )?;
    let (accounts, free) = accounts_from(&reply, &addresses, epoch);
    // без списка валидаторов стейкинг работает: адрес валидатора можно вписать самому
    let validators = ask("getVoteAccounts", json!([]))
        .map(|v| validators_from(&v))
        .unwrap_or_default();
    // минимум задаёт сеть; если сервер его не назвал, берём действующий: 1 SOL
    let min = ask("getStakeMinimumDelegation", json!([]))
        .ok()
        .and_then(|v| number(&v["value"]))
        .unwrap_or(1_000_000_000);
    Ok(Staking {
        accounts,
        free,
        min,
        validators,
    })
}

/// Сообщение операции для подписи (hex). Спрашивает у сети недавний блок.
pub fn message(
    net: &dyn Net,
    server: &str,
    from: &str,
    op: StakeOp,
    level: usize,
) -> Result<String, String> {
    let latest = chains::rpc(
        net,
        from,
        server,
        "getLatestBlockhash",
        json!([{"commitment": "finalized"}]),
    )?;
    let blockhash = sol::parse_address(latest["value"]["blockhash"].as_str().ok_or_else(bad)?)
        .map_err(|_| bad())?;
    let stake = sol::Stake {
        from: sol::parse_address(from)?,
        op,
        blockhash,
        priority: crate::acctui::sol_priority(level, true)
            .map(|p| sol::Priority { units: UNITS, ..p }),
    };
    Ok(data_encoding::HEXLOWER.encode(&stake.message()?))
}

fn sol_text(lamports: u64) -> String {
    keywarden_core::evm::units_text(u128::from(lamports), 9)
}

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

#[cfg(test)]
mod tests {
    use super::{State, accounts_from, message, validators_from};
    use keywarden_core::sol::{self, StakeOp};
    use serde_json::{Value, json};

    #[test]
    fn own_stake_accounts_and_their_states() {
        let stake = |on: &str, off: &str| {
            json!({"lamports": 1_002_282_880u64, "data": {"parsed": {"type": "delegated", "info": {
                "stake": {"delegation": {"voter": "Vote111", "stake": "1000000000",
                    "activationEpoch": on, "deactivationEpoch": off}}}}}})
        };
        let max = u64::MAX.to_string();
        let reply = json!({"value": [
            stake("500", &max),
            stake("400", &max),
            Value::Null,
            stake("400", "500"),
            stake("400", "450"),
            // счёт создан, но в стейк не отдан: монеты свободны
            {"lamports": 5_000_000, "data": {"parsed": {"type": "initialized", "info": {}}}},
        ]});
        let addresses: Vec<String> = (0..6).map(|n| format!("a{n}")).collect();
        let (found, free) = accounts_from(&reply, &addresses, 500);
        assert_eq!(free, Some(2));
        let states: Vec<State> = found.iter().map(|a| a.state).collect();
        assert_eq!(
            states,
            [
                State::Activating,
                State::Active,
                State::Deactivating,
                State::Free,
                State::Free
            ]
        );
        assert_eq!(found[2].address, "a3");
        assert_eq!(found[0].voter.as_deref(), Some("Vote111"));
        assert_eq!(found[4].voter, None);
    }

    #[test]
    fn validators_skip_the_largest_and_the_greedy() {
        let list: Vec<Value> = (0..120u64)
            .map(|n| {
                json!({"votePubkey": format!("v{n}"), "activatedStake": 1000 - n,
                    "commission": if n == 26 { 100 } else { 5 }})
            })
            .collect();
        let found = validators_from(&json!({"current": list}));
        let names: Vec<&str> = found.iter().map(|v| v.vote.as_str()).collect();
        assert_eq!(
            names,
            ["v25", "v27", "v28", "v29", "v30", "v31", "v32", "v33"]
        );
        // в маленькой сети показываются и крупнейшие
        let few = validators_from(&json!({"current": list[..30]}));
        assert_eq!(few[0].vote, "v0");
    }

    struct Direct;
    impl crate::chains::Net for Direct {
        fn agent(&self, _: &str) -> Option<ureq::Agent> {
            Some(ureq::agent())
        }
        fn socks(&self, _: &str) -> Option<crate::tor::Socks> {
            None
        }
    }

    fn simulate(server: &str, from: &str, op: StakeOp, level: usize) -> Value {
        let message = message(&Direct, server, from, op, level).unwrap();
        let message = data_encoding::HEXLOWER.decode(message.as_bytes()).unwrap();
        // подпись пустая: сеть её при такой проверке не сверяет
        let mut tx = vec![1];
        tx.extend_from_slice(&[0; 64]);
        tx.extend_from_slice(&message);
        crate::chains::rpc(
            &Direct,
            from,
            server,
            "simulateTransaction",
            json!([data_encoding::BASE64.encode(&tx), {"encoding": "base64", "sigVerify": false}]),
        )
        .unwrap()["value"]
            .clone()
    }

    /// Живая сеть: `cargo test -p keywarden-wallet solstake -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn the_real_network_accepts_every_staking_operation() {
        let server = "https://api.mainnet-beta.solana.com";
        // чужой адрес: подпись при такой проверке сеть не сверяет
        let from = "F1guLKi5uwqD2iaTupsoHnwBmSVbLhovmdSvER6XrMVB";
        let staking = super::load(&Direct, server, from).unwrap();
        println!(
            "{:?} free={:?} min={}",
            staking.accounts, staking.free, staking.min
        );
        assert_eq!(staking.validators.len(), 8);
        assert_eq!(staking.min, 1_000_000_000);
        let vote = sol::parse_address(&staking.validators[0].vote).unwrap();
        // остановка и вывод: на настоящих чужих счетах стейка, от имени их владельцев
        let ask = |method: &str, params: Value| {
            crate::chains::rpc(&Direct, from, server, method, params).unwrap()
        };
        let epoch = ask("getEpochInfo", json!([]))["epoch"].as_u64().unwrap();
        let found = ask(
            "getProgramAccounts",
            json!(["Stake11111111111111111111111111111111111111", {"encoding": "jsonParsed",
                "filters": [{"memcmp": {"offset": 124, "bytes": staking.validators[0].vote}}]}]),
        );
        let (mut stopped, mut withdrawn, mut delegated) = (false, false, false);
        for a in found.as_array().unwrap() {
            let info = &a["account"]["data"]["parsed"]["info"];
            let auth = &info["meta"]["authorized"];
            let (Some(staker), Some(withdrawer)) =
                (auth["staker"].as_str(), auth["withdrawer"].as_str())
            else {
                continue;
            };
            let stake = sol::parse_address(a["pubkey"].as_str().unwrap()).unwrap();
            let off: u64 = info["stake"]["delegation"]["deactivationEpoch"]
                .as_str()
                .and_then(|e| e.parse().ok())
                .unwrap_or(0);
            let balance = |who: &str| ask("getBalance", json!([who]))["value"].as_u64();
            let funded = |who: &str| balance(who) > Some(10_000);
            // новый стейк: от имени любого адреса, у которого хватает монет
            if !delegated && balance(staker) > Some(2_000_000_000) {
                for level in [0, 2] {
                    let op = StakeOp::Delegate {
                        number: 0,
                        lamports: staking.min + sol::STAKE_RENT,
                        vote,
                    };
                    let v = simulate(server, staker, op, level);
                    println!(
                        "delegate level={level}: {} units={}",
                        v["err"], v["unitsConsumed"]
                    );
                    assert!(v["err"].is_null(), "{v}");
                }
                delegated = true;
            }
            if off == u64::MAX && !stopped && funded(staker) {
                let v = simulate(server, staker, StakeOp::Deactivate { stake }, 0);
                println!("deactivate: {} units={}", v["err"], v["unitsConsumed"]);
                assert!(v["err"].is_null(), "{v}");
                stopped = true;
            }
            if off < epoch && !withdrawn && funded(withdrawer) {
                let lamports = a["account"]["lamports"].as_u64().unwrap();
                let v = simulate(server, withdrawer, StakeOp::Withdraw { stake, lamports }, 0);
                println!("withdraw: {} units={}", v["err"], v["unitsConsumed"]);
                assert!(v["err"].is_null(), "{v}");
                withdrawn = true;
            }
            if stopped && withdrawn && delegated {
                break;
            }
        }
        assert!(
            stopped,
            "не нашлось работающего стейка для проверки остановки"
        );
        assert!(
            delegated,
            "не нашлось адреса с монетами для проверки нового стейка"
        );
        println!("withdraw checked: {withdrawn}");
    }
}
