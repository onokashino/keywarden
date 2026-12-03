//! Вкладка «Отправить» у сетей с простым переводом монеты со счёта (Solana, TRON): адрес и
//! сумма.
//! Кошелёк готовит перевод, Keywarden разбирает его сам, показывает в своём окне и
//! подписывает, кошелёк отправляет подписанное в сеть.

use crate::chains::{self, Net};
use crate::sendui::Stage;
use crate::tronres::{self, Resources};
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{KeySpec, Request, Response};
use keywarden_core::secret::Secret;
use keywarden_core::swap::Memo;
use keywarden_core::tr;
use keywarden_core::wallet_derive::Coin;
use keywarden_core::{sol, tron};
use keywarden_kit::client::{self, CallError};
use keywarden_kit::ui;
use serde_json::json;

/// Перевод из формы: кому, сколько в минимальных единицах и какой токен (если не монета сети).
type Planned = (String, u128, Option<tron::Token>);

pub(crate) struct AcctForm {
    to: Entity<InputState>,
    amount: Entity<InputState>,
    pub(crate) auth: Entity<InputState>,
    all: bool,
    /// адрес, с которого идёт перевод, и его номер
    pub(crate) from: String,
    index: u32,
    /// сколько на адресе, в минимальных единицах
    pub(crate) balance: Option<Result<u128, String>>,
    /// ресурсы адреса TRON: от них зависит, сколько TRX сгорит на переводе
    pub(crate) resources: Option<Result<Resources, String>>,
    /// голоса адреса TRON, награда и представители сети
    pub(crate) voting: Option<Result<crate::tronres::Voting, String>>,
    /// вкладка «Ресурсы»: сколько TRX заморозить или разморозить и ради какого ресурса
    pub(crate) stake_amount: Entity<InputState>,
    pub(crate) stake_energy: bool,
    /// сейчас подписывается не перевод, а операция с замороженными TRX
    pub(crate) staking: bool,
    /// 0: монета сети; дальше токены по порядку из `tokens`
    asset: usize,
    /// Solana: плата за приоритет, 0 без неё, 1 средняя, 2 высокая
    pub(crate) priority: usize,
    /// Solana: свои счета стейка и валидаторы
    pub(crate) sol_stake: Option<Result<crate::solstake::Staking, String>>,
    /// Solana: адрес валидатора для нового стейка
    pub(crate) stake_to: Entity<InputState>,
    /// известные токены и сколько их на адресе (приходят от сети после открытия формы)
    tokens: Vec<(tron::Token, u128)>,
    pub(crate) stage: Stage,
    pub(crate) error: Option<String>,
    _subs: Vec<Subscription>,
}

/// Знаков после запятой у монеты сети.
fn decimals(coin: Coin) -> u32 {
    if coin == Coin::Sol { 9 } else { 6 }
}

/// Запас на комиссию TRON, sun, пока ресурсы адреса не известны. Столько же сеть берёт за
/// перевод на новый адрес: 1 TRX за его создание и до 0.1 TRX за место в блоке.
const TRON_RESERVE: u64 = 1_100_000;

/// Плата за приоритет Solana по уровню из формы: 0 без неё. Потолок вычислений взят с
/// запасом: перевод монеты тратит их сотни, перевод токена с созданием счёта десятки тысяч.
// ponytail: цены уровней постоянные; если их перестанет хватать, спрашивать у сети
// getRecentPrioritizationFees.
pub(crate) fn sol_priority(level: usize, token: bool) -> Option<sol::Priority> {
    let price = match level {
        1 => 10_000,
        2 => 100_000,
        _ => return None,
    };
    Some(sol::Priority {
        units: if token { 80_000 } else { 1_000 },
        price,
    })
}

/// Комиссия перевода Solana вместе с платой за приоритет, лампортов.
fn sol_fee(level: usize, token: bool) -> u64 {
    sol::FEE + sol_priority(level, token).map_or(0, |p| p.fee().unwrap_or(0))
}

/// Сколько уйдёт на комиссию сверх суммы (у TRON это верхняя оценка).
fn fee(coin: Coin) -> u64 {
    if coin == Coin::Sol {
        sol::FEE
    } else {
        TRON_RESERVE
    }
}

fn check_address(coin: Coin, text: &str) -> Result<(), String> {
    if coin == Coin::Sol {
        sol::parse_address(text).map(|_| ())
    } else {
        tron::parse_address(text).map(|_| ())
    }
}

/// Перевод TRX: данные транзакции для подписи (hex). Собирает их узел сети, но верить ему
/// на слово нельзя: ответ разбирается и сверяется с тем, что просили.
pub(crate) fn tron_raw(
    net: &dyn Net,
    server: &str,
    from: &str,
    to: &str,
    amount: u64,
) -> Result<String, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let reply = chains::post_json(
        net,
        from,
        &format!("{}/wallet/createtransaction", server.trim_end_matches('/')),
        json!({"owner_address": from, "to_address": to, "amount": amount, "visible": true}),
    )?;
    if let Some(error) = reply["Error"].as_str() {
        tracing::debug!("TRON: {error}");
        return Err(tr!("сеть отклонила запрос: {reason}", reason = error));
    }
    let hex = reply["raw_data_hex"].as_str().ok_or_else(bad)?;
    let raw = data_encoding::HEXLOWER_PERMISSIVE
        .decode(hex.as_bytes())
        .map_err(|_| bad())?;
    let t = tron::Transfer::parse(&raw)?;
    if t.from != tron::parse_address(from)?
        || t.to != tron::parse_address(to)?
        || t.amount != amount
    {
        return Err(tr!("сервер собрал не тот перевод: отправка остановлена").into());
    }
    Ok(hex.to_lowercase())
}

/// Аргументы вызова контракта: адрес (без служебного байта) и число, по 32 байта.
fn abi_address(address: &str) -> Result<String, String> {
    let a = tron::parse_address(address)?;
    Ok(format!(
        "{}{}",
        "0".repeat(24),
        data_encoding::HEXLOWER.encode(&a[1..])
    ))
}

/// Балансы известных токенов на адресе. Токен, о котором сеть не ответила, не предлагается.
fn tron_tokens(
    net: &dyn Net,
    server: &str,
    from: &str,
    listed: &[tron::Token],
) -> Vec<(tron::Token, u128)> {
    let Ok(owner) = abi_address(from) else {
        return vec![];
    };
    let url = format!(
        "{}/wallet/triggerconstantcontract",
        server.trim_end_matches('/')
    );
    listed
        .iter()
        .filter_map(|token| {
            let reply = chains::post_json(
                net,
                from,
                &url,
                json!({
                    "owner_address": from,
                    "contract_address": token.contract,
                    "function_selector": "balanceOf(address)",
                    "parameter": owner,
                    "visible": true,
                }),
            )
            .ok()?;
            let word = reply["constant_result"][0].as_str()?;
            let tail = &word[word.len().saturating_sub(32)..];
            Some((*token, u128::from_str_radix(tail, 16).ok()?))
        })
        .collect()
}

/// Перевод токена TRC-20: данные транзакции для подписи (hex). Как и перевод монеты, их
/// собирает узел, а ответ разбирается и сверяется с тем, что просили.
pub(crate) fn tron_token_raw(
    net: &dyn Net,
    server: &str,
    from: &str,
    to: &str,
    contract: &str,
    amount: u128,
    fee_limit: u64,
) -> Result<String, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let reply = chains::post_json(
        net,
        from,
        &format!(
            "{}/wallet/triggersmartcontract",
            server.trim_end_matches('/')
        ),
        json!({
            "owner_address": from,
            "contract_address": contract,
            "function_selector": "transfer(address,uint256)",
            "parameter": format!("{}{amount:064x}", abi_address(to)?),
            "fee_limit": fee_limit,
            "call_value": 0,
            "visible": true,
        }),
    )?;
    if reply["result"]["result"].as_bool() != Some(true) {
        let reason = reply["result"]["message"].as_str().unwrap_or_default();
        tracing::debug!("TRON: {reply}");
        return Err(tr!("сеть отклонила запрос: {reason}", reason = reason));
    }
    let hex = reply["transaction"]["raw_data_hex"]
        .as_str()
        .ok_or_else(bad)?;
    let raw = data_encoding::HEXLOWER_PERMISSIVE
        .decode(hex.as_bytes())
        .map_err(|_| bad())?;
    let t = tron::TokenTransfer::parse(&raw)?;
    if t.from != tron::parse_address(from)?
        || t.to != tron::parse_address(to)?
        || t.contract != tron::parse_address(contract)?
        || t.amount != amount
        || t.fee_limit > fee_limit
    {
        return Err(tr!("сервер собрал не тот перевод: отправка остановлена").into());
    }
    Ok(hex.to_lowercase())
}

/// Вписать пометку обмена в перевод, собранный узлом. Данные транзакции кошелёк пишет сам:
/// так же, как их потом разберёт Keywarden.
pub(crate) fn with_memo(hex: &str, memo: Memo, token: bool) -> Result<String, String> {
    let raw = data_encoding::HEXLOWER
        .decode(hex.as_bytes())
        .map_err(|e| e.to_string())?;
    let raw = if token {
        let mut t = tron::TokenTransfer::parse(&raw)?;
        t.memo = Some(memo);
        t.raw()
    } else {
        let mut t = tron::Transfer::parse(&raw)?;
        t.memo = Some(memo);
        t.raw()
    };
    Ok(data_encoding::HEXLOWER.encode(&raw))
}

/// Перевод SOL или токена (`token`: его адрес и число знаков): сообщение для подписи (hex).
/// Спрашивает у сети недавний блок.
fn sol_message(
    net: &dyn Net,
    server: &str,
    from: &str,
    to: &str,
    lamports: u64,
    token: Option<(&str, u32)>,
    level: usize,
) -> Result<String, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let latest = chains::rpc(
        net,
        from,
        server,
        "getLatestBlockhash",
        json!([{"commitment": "finalized"}]),
    )?;
    let blockhash = sol::parse_address(latest["value"]["blockhash"].as_str().ok_or_else(bad)?)
        .map_err(|_| bad())?;
    let (from, to) = (sol::parse_address(from)?, sol::parse_address(to)?);
    let priority = sol_priority(level, token.is_some());
    let message = match token {
        Some((mint, decimals)) => sol::TokenTransfer {
            from,
            to,
            mint: sol::parse_address(mint)?,
            amount: lamports,
            decimals: u8::try_from(decimals).map_err(|_| bad())?,
            blockhash,
            priority,
        }
        .message()?,
        None => sol::Transfer {
            from,
            to,
            lamports,
            blockhash,
            priority,
        }
        .message(),
    };
    Ok(data_encoding::HEXLOWER.encode(&message))
}

/// Проверка перевода сетью без отправки: сеть сама скажет, пройдёт ли он (диагностика).
pub(crate) fn sol_simulate(
    net: &dyn Net,
    server: &str,
    from: &str,
    to: &str,
    lamports: u64,
    token: Option<(&str, u32)>,
    level: usize,
) -> Result<String, String> {
    let message = sol_message(net, server, from, to, lamports, token, level)?;
    let message = data_encoding::HEXLOWER
        .decode(message.as_bytes())
        .map_err(|e| e.to_string())?;
    // подпись пустая: сеть её при такой проверке не сверяет
    let mut tx = vec![1];
    tx.extend_from_slice(&[0; 64]);
    tx.extend_from_slice(&message);
    let reply = chains::rpc(
        net,
        from,
        server,
        "simulateTransaction",
        json!([data_encoding::BASE64.encode(&tx), {"encoding": "base64", "sigVerify": false}]),
    )?;
    Ok(match &reply["value"]["err"] {
        serde_json::Value::Null => "ok".into(),
        e => e.to_string(),
    })
}

impl WalletWindow {
    pub(crate) fn acct_server(&self) -> String {
        let (coin, test) = (self.coin, self.config.testnet);
        self.config
            .servers
            .get(&chains::server_key(coin, test))
            .cloned()
            .unwrap_or_else(|| chains::default_server(coin, test).into())
    }

    pub(crate) fn open_acct(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.acct.is_some() {
            return;
        }
        // перевод идёт с адреса, выбранного для получения (по умолчанию первый)
        let index = self.receive_at.unwrap_or(0);
        let Some(from) = self
            .network(self.coin)
            .and_then(|n| self.listed(n))
            .and_then(|list| list.get(index as usize).cloned())
        else {
            return;
        };
        let to = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Адрес получателя")));
        let amount = cx.new(|cx| InputState::new(window, cx).placeholder("0.1"));
        let auth = cx.new(|cx| InputState::new(window, cx).masked(true));
        let stake_amount = cx.new(|cx| InputState::new(window, cx).placeholder("100"));
        let stake_to =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("Адрес валидатора")));
        let subs = vec![
            cx.subscribe(&to, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&amount, |this, _, ev: &InputEvent, cx| {
                if let (InputEvent::Change, Some(form)) = (ev, &mut this.acct) {
                    form.all = false;
                }
                cx.notify();
            }),
            cx.subscribe_in(&auth, window, |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.acct_auth(cx);
                }
            }),
        ];
        if self.section == 2 {
            to.update(cx, |i, cx| i.focus(window, cx));
            self.input_focused = true;
        }
        // баланс адреса уже известен из обхода сети
        let balance = match self.network(self.coin).map(|n| &n.balance) {
            Some(Balance::Ready(f)) => f
                .addresses
                .iter()
                .find(|a| a.address == from)
                .map(|a| Ok(a.units)),
            _ => None,
        };
        self.acct = Some(AcctForm {
            to,
            amount,
            auth,
            all: false,
            from,
            index,
            balance,
            resources: None,
            voting: None,
            stake_amount,
            stake_energy: true,
            staking: false,
            sol_stake: None,
            stake_to,
            asset: 0,
            priority: self.config.sol_priority.min(2),
            tokens: vec![],
            stage: Stage::Edit,
            error: None,
            _subs: subs,
        });
        if self.coin == Coin::Tron {
            self.acct_tokens(cx);
            self.load_resources(cx);
        } else {
            self.acct_tokens(cx);
        }
        cx.notify();
    }

    /// Балансы известных токенов TRON на адресе отправителя.
    fn acct_tokens(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.acct else { return };
        let (server, tor, from, epoch) = (
            self.acct_server(),
            self.tor.clone(),
            form.from.clone(),
            self.epoch,
        );
        let listed = crate::tokens::tron_list(self.config.testnet, &self.saved_tokens());
        let (coin, test) = (self.coin, self.config.testnet);
        let finder = self.indexer(coin);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let tokens = cx
                .background_spawn(async move {
                    if coin == Coin::Tron {
                        return tron_tokens(&*tor, &server, &from, &listed);
                    }
                    // Solana: всё, что лежит на адресе; названия есть только у известных
                    crate::tokens::load(&*tor, coin, test, &server, &from, &[], finder.as_deref())
                        .unwrap_or_default()
                        .into_iter()
                        .map(|r| {
                            let token = tron::Token {
                                symbol: crate::tokens::intern(&r.symbol),
                                decimals: r.decimals,
                                contract: crate::tokens::intern(&r.contract),
                            };
                            (token, r.units)
                        })
                        .collect()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let (true, Some(form)) = (this.epoch == epoch, &mut this.acct) {
                    form.tokens = tokens;
                    cx.notify();
                }
            });
        }));
    }

    /// Что уйдёт получателю из введённого: адрес, количество в минимальных единицах и токен
    /// (если переводится не монета сети).
    fn acct_plan(&self, form: &AcctForm, cx: &App) -> Option<Result<Planned, String>> {
        let Some(Ok(balance)) = &form.balance else {
            return None;
        };
        let to = form.to.read(cx).value().trim().to_string();
        let amount = form.amount.read(cx).value().trim().to_string();
        if to.is_empty() || (amount.is_empty() && !form.all) {
            return None;
        }
        Some((|| {
            check_address(self.coin, &to)?;
            let short = || tr!("не хватает средств вместе с комиссией").to_string();
            if form.asset > 0 {
                let (token, have) = form.tokens.get(form.asset - 1).ok_or_else(short)?;
                let value = if form.all {
                    *have
                } else {
                    keywarden_core::evm::parse_units(&amount, token.decimals)?
                };
                if value == 0 || value > *have {
                    return Err(tr!("столько этого токена на адресе нет").into());
                }
                return Ok((to, value, Some(*token)));
            }
            // у TRON с известными ресурсами комиссия считается точно
            let fee = match &form.resources {
                Some(Ok(r)) => u128::from(r.burn_for_transfer()),
                _ if self.coin == Coin::Sol => u128::from(sol_fee(form.priority, false)),
                _ => u128::from(fee(self.coin)),
            };
            let value = if form.all {
                balance
                    .checked_sub(fee)
                    .filter(|v| *v > 0)
                    .ok_or_else(short)?
            } else {
                keywarden_core::evm::parse_units(&amount, decimals(self.coin))?
            };
            if value == 0 || value + fee > *balance {
                return Err(short());
            }
            Ok((to, value, None))
        })())
    }

    fn acct_submit(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.acct else { return };
        if !matches!(form.stage, Stage::Edit) {
            return;
        }
        let (to, value, token) = match self.acct_plan(form, cx) {
            Some(Ok(p)) => p,
            Some(Err(e)) => return self.acct_fail(e, cx),
            None => return self.acct_fail(tr!("Укажите адрес и сумму").into(), cx),
        };
        let (server, tor, from, epoch, coin) = (
            self.acct_server(),
            self.tor.clone(),
            form.from.clone(),
            self.epoch,
            self.coin,
        );
        let (all, test, level) = (form.all, self.config.testnet, form.priority);
        let balance = match &form.balance {
            Some(Ok(b)) => u64::try_from(*b).unwrap_or(u64::MAX),
            _ => 0,
        };
        if let Some(form) = &mut self.acct {
            form.staking = false;
        }
        self.acct_stage(Stage::Busy(tr!("Собираю перевод").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let message = cx
                .background_spawn(async move {
                    let short = || tr!("не хватает средств вместе с комиссией").to_string();
                    let coins = u64::try_from(value).map_err(|_| short());
                    if coin == Coin::Sol {
                        let token = token.map(|t| (t.contract, t.decimals));
                        return sol_message(&*tor, &server, &from, &to, coins?, token, level);
                    }
                    // ресурсы восстанавливаются и тратятся: перед переводом они спрашиваются заново
                    let r = tronres::load(&*tor, &server, &from)?;
                    let Some(t) = token else {
                        let fee = if tronres::is_new(&*tor, &server, &from, &to)? {
                            TRON_RESERVE
                        } else {
                            r.burn_for_transfer()
                        };
                        let amount = if all {
                            balance.saturating_sub(fee)
                        } else {
                            coins?
                        };
                        if amount == 0 || amount.saturating_add(fee) > balance {
                            return Err(short());
                        }
                        return tron_raw(&*tor, &server, &from, &to, amount);
                    };
                    let parameter = format!("{}{value:064x}", abi_address(&to)?);
                    let energy =
                        tronres::token_energy(&*tor, &server, &from, t.contract, &parameter)?;
                    // без TRX на комиссию сеть отменит перевод, а комиссию всё равно возьмёт
                    let burn = r.burn_for_token(energy);
                    if burn > balance {
                        return Err(tr!(
                            "не хватает TRX на комиссию: нужно около {fee}",
                            fee = chains::amount(u128::from(burn), coin, test)
                        ));
                    }
                    // потолок с запасом: расход энергии может немного вырасти к моменту отправки
                    let limit = (energy * r.energy_price * 6 / 5).max(1_000_000);
                    tron_token_raw(&*tor, &server, &from, &to, t.contract, value, limit)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match message {
                    Ok(m) => this.acct_sign(m, cx),
                    Err(e) => this.acct_fail(e, cx),
                }
            });
        }));
    }

    /// Обмен из TRON через THORChain: перевод TRX или USDT (`token`) на адрес хранилища с
    /// пометкой, что и куда вернуть. `units`: сумма в минимальных единицах, у обоих 10^-6.
    pub(crate) fn tron_swap(
        &mut self,
        inbound: String,
        units: u64,
        memo: Memo,
        token: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = &mut self.acct else { return };
        if !matches!(form.stage, Stage::Edit) {
            return;
        }
        form.staking = false;
        let from = form.from.clone();
        let usdt = keywarden_core::swap::TRON_USDT;
        let have = form
            .tokens
            .iter()
            .find(|(t, _)| t.contract == usdt)
            .map(|(_, have)| *have);
        let balance = match &form.balance {
            Some(Ok(b)) => u64::try_from(*b).unwrap_or(u64::MAX),
            _ => 0,
        };
        let (server, tor, epoch) = (self.acct_server(), self.tor.clone(), self.epoch);
        let test = self.config.testnet;
        self.section = 2;
        self.acct_stage(Stage::Busy(tr!("Собираю обмен").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let message = cx
                .background_spawn(async move {
                    let r = tronres::load(&*tor, &server, &from)?;
                    if !token {
                        // запас с верхом: пометка платная, а место в блоке с ней дороже
                        let fee = r.memo_fee + TRON_RESERVE;
                        if units == 0 || units.saturating_add(fee) > balance {
                            return Err(tr!("не хватает средств вместе с комиссией").to_string());
                        }
                        let raw = tron_raw(&*tor, &server, &from, &inbound, units)?;
                        return with_memo(&raw, memo, false);
                    }
                    if have.is_some_and(|have| u128::from(units) > have) {
                        return Err(tr!("столько этого токена на адресе нет").into());
                    }
                    let parameter = format!("{}{units:064x}", abi_address(&inbound)?);
                    let energy = tronres::token_energy(&*tor, &server, &from, usdt, &parameter)?;
                    let burn = r.burn_for_token(energy) + r.memo_fee;
                    if burn > balance {
                        return Err(tr!(
                            "не хватает TRX на комиссию: нужно около {fee}",
                            fee = chains::amount(u128::from(burn), Coin::Tron, test)
                        ));
                    }
                    let limit = (energy * r.energy_price * 6 / 5).max(1_000_000);
                    let amount = u128::from(units);
                    let raw = tron_token_raw(&*tor, &server, &from, &inbound, usdt, amount, limit)?;
                    with_memo(&raw, memo, true)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match message {
                    Ok(m) => this.acct_sign(m, cx),
                    Err(e) => this.acct_fail(e, cx),
                }
            });
        }));
    }

    /// Обмен внутри TRON на SunSwap по оценке: разрешение роутеру, если его ещё нет, иначе
    /// сам обмен. `to`: кому придёт результат; `bps`: допуск курса.
    pub(crate) fn tron_dex(
        &mut self,
        q: crate::dex::Quote,
        to: [u8; 20],
        bps: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = &mut self.acct else { return };
        if !matches!(form.stage, Stage::Edit) {
            return;
        }
        form.staking = false;
        let from = form.from.clone();
        let (server, tor, epoch) = (self.acct_server(), self.tor.clone(), self.epoch);
        self.section = 2;
        if q.amount_in > q.have {
            return self.acct_fail(tr!("Для обмена столько на адресе нет").into(), cx);
        }
        self.acct_stage(Stage::Busy(tr!("Собираю обмен").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let message = cx
                .background_spawn(async move {
                    let now = chrono::Utc::now().timestamp().max(0) as u64;
                    let (contract, value, data) = crate::sun::call(&q, to, bps, now);
                    // сколько TRX на адресе и чем он заплатит за выполнение
                    let r = tronres::load(&*tor, &server, &from)?;
                    let balance = crate::sun::balance(&*tor, &server, &from)?;
                    let energy =
                        crate::sun::energy(&*tor, &server, &from, &contract, value, &data)?;
                    let burn = r.burn_for_token(energy);
                    if burn.saturating_add(value) > balance {
                        return Err(tr!(
                            "не хватает TRX на комиссию: нужно около {fee}",
                            fee = chains::amount(u128::from(burn), Coin::Tron, false)
                        ));
                    }
                    // потолок с запасом: расход энергии может немного вырасти к моменту отправки
                    let limit = (energy * r.energy_price * 6 / 5).max(1_000_000);
                    crate::sun::raw(&*tor, &server, &from, &contract, value, &data, limit)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                match message {
                    Ok(m) => this.acct_sign(m, cx),
                    Err(e) => this.acct_fail(e, cx),
                }
            });
        }));
    }

    pub(crate) fn acct_sign(&mut self, message: String, cx: &mut Context<Self>) {
        let (Some(id), Some(form)) = (self.selected.clone(), &self.acct) else {
            return;
        };
        let req = if self.coin == Coin::Sol {
            // у Solana каждый адрес это отдельный счёт: его номер и есть номер адреса
            Request::SolSign {
                id,
                test: self.config.testnet,
                account: form.index,
                message: message.clone(),
            }
        } else {
            Request::TronSign {
                account: self.config.coin(&id, self.coin.id()).account,
                id,
                test: self.config.testnet,
                index: form.index,
                raw: message.clone(),
            }
        };
        self.acct_stage(Stage::Busy(tr!("Подтвердите в окне Keywarden").into()), cx);
        self.tasks
            .push(client::call(cx, req, move |this, res, cx| match res {
                Ok(Response::SolSigned { raw } | Response::TronSigned { raw }) => {
                    this.acct_broadcast(raw, cx)
                }
                Ok(_) => this.acct_fail(tr!("неожиданный ответ Keywarden").into(), cx),
                Err(CallError::NeedsAuth(_)) => {
                    this.acct_stage(Stage::NeedAuth(message.clone()), cx)
                }
                Err(e) => this.acct_fail(e.message(), cx),
            }));
    }

    pub(crate) fn acct_auth(&mut self, cx: &mut Context<Self>) {
        let pin_set = self.prefs.as_ref().is_some_and(|p| p.pin_set);
        let Some(form) = &mut self.acct else { return };
        let Stage::NeedAuth(message) = &form.stage else {
            return;
        };
        let text = form.auth.read(cx).value().to_string();
        if text.is_empty() {
            return;
        }
        let message = message.clone();
        let secret = Secret::new(text);
        let req = if pin_set {
            Request::Elevate {
                pin: Some(secret),
                key: None,
            }
        } else {
            Request::Elevate {
                pin: None,
                key: Some(KeySpec {
                    password: Some(secret),
                    ..Default::default()
                }),
            }
        };
        self.tasks
            .push(client::call(cx, req, move |this, res, cx| match res {
                Ok(_) => this.acct_sign(message.clone(), cx),
                Err(e) => {
                    if let Some(form) = &mut this.acct {
                        form.error = Some(e.message());
                    }
                    cx.notify();
                }
            }));
    }

    fn acct_broadcast(&mut self, raw: String, cx: &mut Context<Self>) {
        let Some(form) = &self.acct else { return };
        let (server, tor, from, coin, staking) = (
            self.acct_server(),
            self.tor.clone(),
            form.from.clone(),
            self.coin,
            form.staking,
        );
        self.acct_stage(Stage::Busy(tr!("Отправляю в сеть").into()), cx);
        self.tasks.push(cx.spawn(async move |this, cx| {
            let sent = cx
                .background_spawn(async move {
                    if coin == Coin::Sol {
                        return chains::rpc(
                            &*tor,
                            &from,
                            &server,
                            "sendTransaction",
                            json!([raw, {"encoding": "base64"}]),
                        )
                        .map(|v| v.as_str().unwrap_or_default().to_string());
                    }
                    let reply = chains::post_json(
                        &*tor,
                        &from,
                        &format!("{}/wallet/broadcasthex", server.trim_end_matches('/')),
                        json!({"transaction": raw}),
                    )?;
                    if reply["result"].as_bool() != Some(true) {
                        // причина приходит в hex
                        let reason = reply["message"]
                            .as_str()
                            .and_then(|m| {
                                data_encoding::HEXLOWER_PERMISSIVE.decode(m.as_bytes()).ok()
                            })
                            .and_then(|b| String::from_utf8(b).ok())
                            .or_else(|| reply["code"].as_str().map(String::from))
                            .unwrap_or_default();
                        return Err(tr!("сеть не приняла перевод: {reason}", reason = reason));
                    }
                    Ok(reply["txid"].as_str().unwrap_or_default().to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| match sent {
                Ok(_) if staking => {
                    this.acct_stage(Stage::Edit, cx);
                    this.flash(
                        if coin == Coin::Sol {
                            tr!("Отправлено: стейк обновится через несколько секунд")
                        } else {
                            tr!("Отправлено: ресурсы обновятся через несколько секунд")
                        },
                        cx,
                    );
                    this.fetch(coin, true, cx);
                    this.reload_resources_soon(cx);
                }
                Ok(id) => {
                    this.acct_stage(Stage::Done(id), cx);
                    this.flash(tr!("Перевод отправлен"), cx);
                    this.fetch(coin, true, cx);
                }
                Err(e) => this.acct_fail(e, cx),
            });
        }));
    }

    pub(crate) fn acct_stage(&mut self, stage: Stage, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.acct {
            form.stage = stage;
            form.error = None;
        }
        cx.notify();
    }

    pub(crate) fn acct_fail(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.acct {
            form.stage = Stage::Edit;
            form.error = Some(error);
        }
        cx.notify();
    }

    /// Поле для PIN или мастер-пароля, когда Keywarden просит подтвердить, что это вы.
    pub(crate) fn acct_auth_row(&self, form: &AcctForm, cx: &mut Context<Self>) -> Div {
        ui::row(
            tr!("PIN или мастер-пароль"),
            h_flex()
                .gap_2()
                .child(div().flex_1().min_w_0().child(Input::new(&form.auth)))
                .child(
                    Button::new("acct-auth")
                        .primary()
                        .label(tr!("Подтвердить"))
                        .on_click(cx.listener(|this, _, _, cx| this.acct_auth(cx))),
                ),
            cx.theme(),
        )
    }

    pub(crate) fn acct_panel(&self, n: &Network, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let test = self.config.testnet;
        let panel = ui::panel(&theme).child(ui::section(
            tr!("Отправить"),
            tr!("Перевод показывает и подписывает Keywarden: сверьте в его окне адрес и сумму"),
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
        let Some(form) = &self.acct else {
            return panel.child(note(tr!("Готовлю форму").into()));
        };
        if let Stage::Done(id) = &form.stage {
            let copy = id.clone();
            return panel
                .child(ui::row(
                    tr!("Отправлено"),
                    div()
                        .text_sm()
                        .font_family(theme.mono_font_family.clone())
                        .child(id.clone()),
                    &theme,
                ))
                .child(
                    ui::footer(&theme)
                        .child(div().flex_1())
                        .child(
                            Button::new("acct-copy-id")
                                .outline()
                                .icon(IconName::Copy)
                                .label(tr!("Скопировать номер"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    this.flash(tr!("Номер перевода скопирован"), cx);
                                })),
                        )
                        .child(
                            Button::new("acct-again")
                                .primary()
                                .label(tr!("Новый перевод"))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.acct = None;
                                    this.open_acct(w, cx);
                                })),
                        ),
                );
        }
        let balance = match &form.balance {
            Some(Ok(b)) => *b,
            _ => {
                return panel.child(note(
                    tr!("Сначала дождитесь баланса: по нему видно, что можно потратить").into(),
                ));
            }
        };
        let planned = self.acct_plan(form, cx);
        let busy = matches!(form.stage, Stage::Busy(_) | Stage::NeedAuth(_));
        let summary = match &planned {
            Some(Ok((_, value, Some(token)))) => Some(format!(
                "{} · {}",
                tr!(
                    "получателю {amount}",
                    amount = format!(
                        "{} {}",
                        keywarden_core::evm::units_text(*value, token.decimals),
                        token.symbol
                    )
                ),
                match &form.resources {
                    _ if n.coin == Coin::Sol => format!(
                        "{} · {}",
                        tr!(
                            "комиссия {fee}",
                            fee = chains::amount(
                                u128::from(sol_fee(form.priority, true)),
                                n.coin,
                                test
                            )
                        ),
                        tr!(
                            "новому получателю токена ещё {rent}",
                            rent =
                                chains::amount(u128::from(sol::TOKEN_ACCOUNT_RENT), n.coin, test)
                        )
                    ),
                    Some(Ok(r)) => {
                        let fee = |energy| {
                            chains::amount(u128::from(r.burn_for_token(energy)), n.coin, test)
                        };
                        if r.burn_for_token(tronres::TOKEN_ENERGY.1) == 0 {
                            tr!("комиссия {fee}", fee = fee(0))
                        } else {
                            tr!(
                                "комиссия от {low} до {high}",
                                low = fee(tronres::TOKEN_ENERGY.0),
                                high = fee(tronres::TOKEN_ENERGY.1)
                            )
                        }
                    }
                    _ => tr!("комиссия зависит от ресурсов адреса").to_string(),
                },
            )),
            Some(Ok((_, value, None))) => Some(format!(
                "{} · {}",
                tr!(
                    "получателю {amount}",
                    amount = chains::amount(*value, n.coin, test)
                ),
                if n.coin == Coin::Sol {
                    tr!(
                        "комиссия {fee}",
                        fee =
                            chains::amount(u128::from(sol_fee(form.priority, false)), n.coin, test)
                    )
                } else if let Some(Ok(r)) = &form.resources {
                    format!(
                        "{} · {}",
                        tr!(
                            "комиссия {fee}",
                            fee = chains::amount(u128::from(r.burn_for_transfer()), n.coin, test)
                        ),
                        tr!("новому адресу ещё до 1.1 TRX")
                    )
                } else {
                    tr!(
                        "комиссия до {fee}",
                        fee = chains::amount(u128::from(TRON_RESERVE), n.coin, test)
                    )
                },
            )),
            _ => None,
        };
        let trouble = form.error.clone().or(match &planned {
            Some(Err(e)) => Some(e.clone()),
            _ => None,
        });
        let panel = panel
            .child(ui::row(
                tr!("С адреса"),
                v_flex()
                    .child(
                        div()
                            .text_sm()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(form.from.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr!(
                                "на нём {amount}",
                                amount = chains::amount(balance, n.coin, test)
                            )),
                    ),
                &theme,
            ))
            .when(!form.tokens.is_empty(), |p| {
                let mut assets = vec![(None, chains::amount(balance, n.coin, test))];
                assets.extend(form.tokens.iter().map(|(t, have)| {
                    (
                        None,
                        format!(
                            "{} {}",
                            keywarden_core::evm::units_text(*have, t.decimals),
                            t.symbol
                        ),
                    )
                }));
                p.child(ui::row(
                    tr!("Что"),
                    crate::shell::hug(ui::segmented(
                        "acct-asset",
                        assets,
                        form.asset,
                        cx,
                        |this, ix, _, cx| {
                            if let Some(form) = &mut this.acct {
                                form.asset = ix;
                                form.all = false;
                            }
                            cx.notify();
                        },
                    )),
                    &theme,
                ))
            })
            .child(ui::row(tr!("Кому"), Input::new(&form.to), &theme))
            .children(self.contacts_row(n.coin, &form.to, cx))
            .child(ui::row(
                tr!("Сумма"),
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&form.amount)))
                    .child(
                        Button::new("acct-all")
                            .when(form.all, |b| b.primary())
                            .when(!form.all, |b| b.outline())
                            .label(tr!("Всё"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(form) = &mut this.acct {
                                    form.all = !form.all;
                                }
                                cx.notify();
                            })),
                    ),
                &theme,
            ))
            .when(n.coin == Coin::Sol, |p| {
                p.child(ui::row(
                    tr!("Приоритет"),
                    crate::shell::hug(ui::segmented(
                        "acct-priority",
                        vec![
                            (None, tr!("Без доплаты").to_string()),
                            (None, tr!("Выше").to_string()),
                            (None, tr!("Высокий").to_string()),
                        ],
                        form.priority,
                        cx,
                        |this, ix, _, cx| {
                            if let Some(form) = &mut this.acct {
                                form.priority = ix;
                            }
                            cx.notify();
                        },
                    )),
                    &theme,
                ))
            })
            .when_some(summary, |p, text| {
                p.child(ui::row(
                    tr!("Итого"),
                    div()
                        .text_sm()
                        .font_family(theme.mono_font_family.clone())
                        .child(text),
                    &theme,
                ))
            })
            .when(matches!(form.stage, Stage::NeedAuth(_)), |p| {
                p.child(self.acct_auth_row(form, cx))
            });
        let status = match (&form.stage, trouble) {
            (Stage::Busy(what), _) => Some((what.clone(), theme.muted_foreground)),
            (Stage::NeedAuth(_), None) => Some((
                tr!("Keywarden просит подтвердить, что это вы").to_string(),
                theme.muted_foreground,
            )),
            (_, Some(e)) => Some((e, theme.danger)),
            _ => None,
        };
        panel.child(
            ui::footer(&theme)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .when_some(status, |d, (text, color)| {
                            d.child(div().text_xs().text_color(color).child(text))
                        }),
                )
                .child(
                    Button::new("acct-submit")
                        .primary()
                        .icon(IconName::ExternalLink)
                        .label(tr!("Отправить"))
                        .loading(matches!(form.stage, Stage::Busy(_)))
                        .disabled(busy || !matches!(planned, Some(Ok(_))))
                        .on_click(cx.listener(|this, _, _, cx| this.acct_submit(cx))),
                ),
        )
    }
}

#[cfg(test)]
mod live {
    // не `use super::*`: вместе с ним приходит #[test] из gpui и подменяет обычный
    use super::sol_simulate;
    use crate::chains::Net;

    struct Direct;
    impl Net for Direct {
        fn agent(&self, _: &str) -> Option<ureq::Agent> {
            Some(ureq::agent())
        }
        fn socks(&self, _: &str) -> Option<crate::tor::Socks> {
            None
        }
    }

    /// Настоящая сеть проверяет собранные переводы без подписи и без отправки:
    /// `cargo test -p keywarden-wallet acctui::live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn solana_accepts_token_transfers_and_priority() {
        let server = "https://api.mainnet-beta.solana.com";
        // чужой адрес с USDC и SOL: подпись при такой проверке сеть не сверяет
        let from = "F1guLKi5uwqD2iaTupsoHnwBmSVbLhovmdSvER6XrMVB";
        let usdc = Some(("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", 6));
        // получатель без счёта USDC: счёт создаётся тем же переводом
        let fresh = "vines1vzrYbzLMRdu58ou5XTby4qAqVRLmqo36NKPTg";
        for (to, token, level) in [(fresh, usdc, 0), (fresh, usdc, 2), (fresh, None, 1)] {
            let verdict = sol_simulate(&Direct, server, from, to, 1000, token, level).unwrap();
            println!("{to} token={} level={level}: {verdict}", token.is_some());
            assert_eq!(verdict, "ok");
        }
        // неверное число знаков сеть отвергает: поэтому Keywarden может показывать сумму целиком
        let wrong = Some(("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v", 9));
        assert_ne!(
            sol_simulate(&Direct, server, from, fresh, 1000, wrong, 0).unwrap(),
            "ok"
        );
    }
}
