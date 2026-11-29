//! Ресурсы TRON. Перевод в этой сети тратит не монеты, а ресурсы адреса: пропускную
//! способность (обычные переводы) и энергию (переводы токенов). Немного пропускной
//! способности сеть даёт каждому бесплатно, остальное даёт заморозка TRX. Если ресурса не
//! хватает, сеть сжигает за него TRX. Здесь: сколько ресурсов у адреса, во что обойдётся
//! перевод и подготовка заморозки.

use crate::chains::{self, Net};
use crate::sendui::Stage;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::tr;
use keywarden_core::tron::{self, Stake, StakeKind};
use keywarden_core::wallet_derive::Coin;
use keywarden_kit::ui;
use serde_json::{Value, json};

/// Сколько байт пропускной способности занимает обычный перевод (с запасом).
pub const TRANSFER_BYTES: u64 = 280;
/// И перевод токена: он длиннее.
pub const TOKEN_BYTES: u64 = 360;
/// Энергия перевода USDT: адресату, у которого токен уже есть, и новому адресату.
pub const TOKEN_ENERGY: (u64, u64) = (65_000, 131_000);

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Resources {
    /// сколько осталось и сколько всего на сутки
    pub bandwidth: (u64, u64),
    pub energy: (u64, u64),
    /// заморожено ради энергии и ради пропускной способности, sun
    pub frozen_energy: u64,
    pub frozen_bandwidth: u64,
    /// размораживается: сумма и когда её можно будет забрать (мс)
    pub unfreezing: Vec<(u64, u64)>,
    /// срок вышел: можно забрать прямо сейчас, sun
    pub withdrawable: u64,
    /// сколько sun сеть сжигает за единицу энергии и за байт пропускной способности
    pub energy_price: u64,
    pub bandwidth_price: u64,
}

impl Resources {
    /// Собрать из ответов узла: счёт, его ресурсы и параметры сети. `now`: время, мс.
    pub fn from_replies(account: &Value, resource: &Value, params: &Value, now: u64) -> Self {
        let n = |v: &Value, key: &str| v[key].as_u64().unwrap_or(0);
        // чего в ответе нет, того у адреса ноль
        let left = |limit: u64, used: u64| limit.saturating_sub(used);
        let free = left(n(resource, "freeNetLimit"), n(resource, "freeNetUsed"));
        let staked = left(n(resource, "NetLimit"), n(resource, "NetUsed"));
        let mut r = Self {
            bandwidth: (
                free + staked,
                n(resource, "freeNetLimit") + n(resource, "NetLimit"),
            ),
            energy: (
                left(n(resource, "EnergyLimit"), n(resource, "EnergyUsed")),
                n(resource, "EnergyLimit"),
            ),
            energy_price: 420,
            bandwidth_price: 1_000,
            ..Default::default()
        };
        for f in account["frozenV2"].as_array().into_iter().flatten() {
            match f["type"].as_str() {
                Some("ENERGY") => r.frozen_energy += n(f, "amount"),
                // у пропускной способности тип в ответе не пишется
                None => r.frozen_bandwidth += n(f, "amount"),
                _ => {}
            }
        }
        for u in account["unfrozenV2"].as_array().into_iter().flatten() {
            let (amount, at) = (n(u, "unfreeze_amount"), n(u, "unfreeze_expire_time"));
            if at <= now {
                r.withdrawable += amount;
            } else {
                r.unfreezing.push((amount, at));
            }
        }
        for p in params["chainParameter"].as_array().into_iter().flatten() {
            match (p["key"].as_str(), p["value"].as_u64()) {
                (Some("getEnergyFee"), Some(v)) => r.energy_price = v,
                (Some("getTransactionFee"), Some(v)) => r.bandwidth_price = v,
                _ => {}
            }
        }
        r
    }

    /// Сколько sun сгорит на обычном переводе TRX.
    pub fn burn_for_transfer(&self) -> u64 {
        if self.bandwidth.0 >= TRANSFER_BYTES {
            0
        } else {
            TRANSFER_BYTES * self.bandwidth_price
        }
    }

    /// Сколько sun сгорит на переводе токена, которому нужно `energy` единиц энергии.
    /// Энергия частично покрывается своей: сжигается только нехватка.
    pub fn burn_for_token(&self, energy: u64) -> u64 {
        let bytes = if self.bandwidth.0 >= TOKEN_BYTES {
            0
        } else {
            TOKEN_BYTES * self.bandwidth_price
        };
        bytes + energy.saturating_sub(self.energy.0) * self.energy_price
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn load(net: &dyn Net, server: &str, address: &str) -> Result<Resources, String> {
    let server = server.trim_end_matches('/');
    let ask = |path: &str| {
        chains::post_json(
            net,
            address,
            &format!("{server}/wallet/{path}"),
            json!({"address": address, "visible": true}),
        )
    };
    let account = ask("getaccount")?;
    let resource = ask("getaccountresource")?;
    // параметры сети меняются редко; без них берутся привычные цены
    let params = ask("getchainparameters").unwrap_or(Value::Null);
    Ok(Resources::from_replies(
        &account,
        &resource,
        &params,
        now_ms(),
    ))
}

/// Сколько энергии нужно на этот перевод токена: сеть выполняет его «вхолостую» и считает.
pub fn token_energy(
    net: &dyn Net,
    server: &str,
    from: &str,
    contract: &str,
    parameter: &str,
) -> Result<u64, String> {
    let reply = chains::post_json(
        net,
        from,
        &format!(
            "{}/wallet/triggerconstantcontract",
            server.trim_end_matches('/')
        ),
        json!({
            "owner_address": from,
            "contract_address": contract,
            "function_selector": "transfer(address,uint256)",
            "parameter": parameter,
            "visible": true,
        }),
    )?;
    reply["energy_used"]
        .as_u64()
        .filter(|e| *e > 0)
        .ok_or_else(|| tr!("сервер ответил не так, как ожидалось").to_string())
}

/// Заморозка, разморозка или возврат: данные транзакции для подписи (hex). Собирает их узел,
/// ответ разбирается и сверяется с тем, что просили.
pub fn stake_raw(
    net: &dyn Net,
    server: &str,
    from: &str,
    kind: StakeKind,
    amount: u64,
    energy: bool,
) -> Result<String, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let resource = if energy { "ENERGY" } else { "BANDWIDTH" };
    let (path, body) = match kind {
        StakeKind::Freeze => (
            "freezebalancev2",
            json!({"owner_address": from, "frozen_balance": amount, "resource": resource, "visible": true}),
        ),
        StakeKind::Unfreeze => (
            "unfreezebalancev2",
            json!({"owner_address": from, "unfreeze_balance": amount, "resource": resource, "visible": true}),
        ),
        StakeKind::Withdraw => (
            "withdrawexpireunfreeze",
            json!({"owner_address": from, "visible": true}),
        ),
    };
    let reply = chains::post_json(
        net,
        from,
        &format!("{}/wallet/{path}", server.trim_end_matches('/')),
        body,
    )?;
    if let Some(error) = reply["Error"].as_str() {
        tracing::debug!("TRON: {error}");
        return Err(tr!("сеть отклонила запрос: {reason}", reason = error));
    }
    let hex = reply["raw_data_hex"].as_str().ok_or_else(bad)?;
    let raw = data_encoding::HEXLOWER_PERMISSIVE
        .decode(hex.as_bytes())
        .map_err(|_| bad())?;
    let t = Stake::parse(&raw)?;
    let wanted = kind == StakeKind::Withdraw || (t.amount == amount && t.energy == energy);
    if t.kind != kind || t.from != tron::parse_address(from)? || !wanted {
        return Err(tr!("сервер собрал не ту операцию: отправка остановлена").into());
    }
    Ok(hex.to_lowercase())
}

/// Адреса ещё нет в сети: первый перевод на него стоит дороже (сеть берёт плату за создание).
pub fn is_new(net: &dyn Net, server: &str, from: &str, to: &str) -> Result<bool, String> {
    let reply = chains::post_json(
        net,
        from,
        &format!("{}/wallet/getaccount", server.trim_end_matches('/')),
        json!({"address": to, "visible": true}),
    )?;
    Ok(reply.get("address").is_none())
}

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
    }

    /// Операция попадает в блок через несколько секунд: тогда и ресурсы станут другими.
    pub(crate) fn reload_resources_soon(&mut self, cx: &mut Context<Self>) {
        self.tasks.push(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(5))
                .await;
            let _ = this.update(cx, |this, cx| this.load_resources(cx));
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
                .small()
                .icon(IconName::RefreshCw)
                .label(tr!("Обновить"))
                .on_click(cx.listener(|this, _, _, cx| this.load_resources(cx)))
        };
        let Some(form) = &self.acct else {
            return panel.child(note(tr!("Готовлю форму").into()));
        };
        let r = match &form.resources {
            None => return panel.child(note(tr!("Спрашиваю сеть").into())),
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
                                .small()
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

#[cfg(test)]
mod tests {
    use super::Resources;
    use serde_json::json;

    fn sample() -> Resources {
        Resources::from_replies(
            &json!({
                "frozenV2": [{"amount": 5_000_000}, {"type": "ENERGY", "amount": 100_000_000}, {"type": "TRON_POWER"}],
                "unfrozenV2": [
                    {"unfreeze_amount": 7, "unfreeze_expire_time": 500},
                    {"type": "ENERGY", "unfreeze_amount": 9, "unfreeze_expire_time": 2_000},
                ],
            }),
            &json!({"freeNetLimit": 600, "freeNetUsed": 100, "NetLimit": 50, "EnergyLimit": 70_000, "EnergyUsed": 10_000}),
            &json!({"chainParameter": [{"key": "getEnergyFee", "value": 100}, {"key": "getTransactionFee", "value": 1000}]}),
            1_000,
        )
    }

    #[test]
    fn replies_become_resources() {
        let r = sample();
        assert_eq!(r.bandwidth, (550, 650));
        assert_eq!(r.energy, (60_000, 70_000));
        assert_eq!(
            (r.frozen_energy, r.frozen_bandwidth),
            (100_000_000, 5_000_000)
        );
        // срок первой разморозки вышел, вторая ещё ждёт
        assert_eq!(r.withdrawable, 7);
        assert_eq!(r.unfreezing, [(9, 2_000)]);
        assert_eq!((r.energy_price, r.bandwidth_price), (100, 1_000));
        // у нового адреса ответ пустой: только бесплатная пропускная способность
        let fresh =
            Resources::from_replies(&json!({}), &json!({"freeNetLimit": 600}), &json!(null), 0);
        assert_eq!((fresh.bandwidth, fresh.energy), ((600, 600), (0, 0)));
        assert_eq!(fresh.energy_price, 420);
    }

    #[test]
    fn burn_covers_only_what_is_missing() {
        let r = sample();
        assert_eq!(r.burn_for_transfer(), 0);
        // энергии 60 000 из нужных 65 000: сгорает нехватка в 5 000
        assert_eq!(r.burn_for_token(65_000), 500_000);
        assert_eq!(r.burn_for_token(60_000), 0);
        let empty = Resources {
            energy_price: 100,
            bandwidth_price: 1_000,
            ..Default::default()
        };
        assert_eq!(empty.burn_for_transfer(), 280_000);
        assert_eq!(empty.burn_for_token(131_000), 360_000 + 13_100_000);
    }
}
