//! Перевод в Solana и TRON: монета сети и токены с одного адреса одному получателю.
//!
//! Служба собирает перевод (в TRON его собирает узел, а служба сверяет ответ с тем, что
//! просила) и отдаёт Keywarden. Тот разбирает его сам и показывает человеку получателя и
//! сумму в своём окне до подписи.

use super::evm_send::EvmDraft;
use super::*;
use crate::acct_send::{
    TRON_RESERVE, abi_address, check_address, fee, sol_fee, sol_message, tron_raw, tron_token_raw,
    tron_tokens,
};
use crate::chains::decimals;
use crate::tronres::{self, Resources};
use keywarden_core::{evm, sol, tron};

/// Залог пустого счёта Solana, лампортов: с меньшим остатком сеть перевод не примет.
const SOL_ACCOUNT_RENT: u64 = 890_880;

/// Адрес, с которого идёт перевод, и то, что сеть сообщила о нём.
#[derive(Clone)]
pub(super) struct AcctReady {
    pub(super) from: String,
    /// номер адреса: по нему Keywarden находит ключ
    pub(super) index: u32,
    pub(super) balance: u128,
    pub(super) tokens: Vec<(tron::Token, u128)>,
    /// ресурсы адреса TRON: с ними комиссия считается точно
    pub(super) resources: Option<Resources>,
}

/// Что уйдёт получателю из введённого: количество в минимальных единицах и токен (если
/// переводится не монета сети). У Solana `draft.speed` это уровень платы за приоритет.
fn plan(
    coin: Coin,
    ready: &AcctReady,
    draft: &EvmDraft,
) -> Result<(u128, Option<tron::Token>), String> {
    if draft.to.is_empty() || (draft.amount.is_empty() && !draft.all) {
        return Err(tr!("Укажите адрес и сумму").to_string());
    }
    check_address(coin, &draft.to)?;
    let short = || tr!("не хватает средств вместе с комиссией").to_string();
    if draft.asset > 0 {
        let (token, have) = ready.tokens.get(draft.asset - 1).ok_or_else(short)?;
        let to_token = if coin == Coin::Sol {
            matches!((sol::parse_address(&draft.to), sol::parse_address(token.contract)), (Ok(a), Ok(b)) if a == b)
        } else {
            matches!((tron::parse_address(&draft.to), tron::parse_address(token.contract)), (Ok(a), Ok(b)) if a == b)
        };
        if to_token {
            return Err(
                tr!("получатель это адрес самого токена: монеты туда уйдут безвозвратно")
                    .to_string(),
            );
        }
        let value = if draft.all {
            *have
        } else {
            evm::parse_units(&draft.amount, token.decimals)?
        };
        if value == 0 || value > *have {
            return Err(tr!("столько этого токена на адресе нет").to_string());
        }
        return Ok((value, Some(*token)));
    }
    // у TRON с известными ресурсами комиссия считается точно
    let fee = match &ready.resources {
        Some(r) => u128::from(r.burn_for_transfer()),
        None if coin == Coin::Sol => u128::from(sol_fee(draft.speed, false)),
        None => u128::from(fee(coin)),
    };
    let value = if draft.all {
        ready
            .balance
            .checked_sub(fee)
            .filter(|v| *v > 0)
            .ok_or_else(short)?
    } else {
        evm::parse_units(&draft.amount, decimals(coin))?
    };
    if value == 0
        || value
            .checked_add(fee)
            .is_none_or(|total| total > ready.balance)
    {
        return Err(short());
    }
    // сеть не даст оставить на адресе Solana меньше залога счёта: либо залог, либо ноль
    let left = ready.balance - value - fee;
    if coin == Coin::Sol && left != 0 && left < u128::from(SOL_ACCOUNT_RENT) {
        return Err(tr!(
            "На адресе Solana должно остаться не меньше {rent} или ничего: уменьшите сумму или отправьте всё",
            rent = chains::amount(u128::from(SOL_ACCOUNT_RENT), coin, false)
        )
        .to_string());
    }
    Ok((value, None))
}

/// Комиссия словами и, если есть, оговорка к ней.
fn fee_text(
    coin: Coin,
    test: bool,
    ready: &AcctReady,
    level: usize,
    token: bool,
) -> (String, Option<String>) {
    let amount = |units: u64| chains::amount(u128::from(units), coin, test);
    match (coin == Coin::Sol, token, &ready.resources) {
        (true, true, _) => (
            amount(sol_fee(level, true)),
            Some(
                tr!(
                    "новому получателю токена ещё {rent}",
                    rent = amount(sol::TOKEN_ACCOUNT_RENT)
                )
                .to_string(),
            ),
        ),
        (true, false, _) => (amount(sol_fee(level, false)), None),
        (false, true, Some(r)) => {
            let (low, high) = tronres::TOKEN_ENERGY;
            if r.burn_for_token(high) == 0 {
                (amount(0), None)
            } else {
                (
                    tr!(
                        "от {low} до {high}",
                        low = amount(r.burn_for_token(low)),
                        high = amount(r.burn_for_token(high))
                    )
                    .to_string(),
                    None,
                )
            }
        }
        (false, true, None) => (tr!("зависит от ресурсов адреса").to_string(), None),
        (false, false, Some(r)) => (
            amount(r.burn_for_transfer()),
            Some(tr!("новому адресу ещё до 1.1 TRX").to_string()),
        ),
        (false, false, None) => (
            tr!("до {fee}", fee = amount(TRON_RESERVE)).to_string(),
            None,
        ),
    }
}

impl Service {
    pub(super) fn acct_ready(&self, coin: Coin) -> Result<AcctReady, String> {
        self.state()
            .acct
            .get(&coin)
            .cloned()
            .ok_or_else(|| tr!("сначала откройте перевод").to_string())
    }

    /// Спросить у сети остатки токенов и ресурсы адреса: с этого начинается перевод.
    /// `index`: номер адреса, с которого идёт перевод.
    pub(super) fn acct_prepare(&self, coin: Coin, index: u32) -> Result<Value, String> {
        let (_, config, scan) = self.evm_context(coin)?;
        let test = config.testnet;
        let net = &*self.0.tor;
        // баланс адреса уже известен из обхода сети
        let (from, balance) = scan
            .found
            .addresses
            .iter()
            .find(|a| a.chain == 0 && a.index == index)
            .or_else(|| scan.found.addresses.first())
            .map(|a| (a.address.clone(), a.units))
            .ok_or_else(|| tr!("сначала дождитесь баланса сети").to_string())?;
        let (tokens, resources) = if coin == Coin::Tron {
            let saved = config
                .tokens
                .get(&chains::server_key(coin, test))
                .cloned()
                .unwrap_or_default();
            let listed = tokens::tron_list(test, &saved);
            (
                tron_tokens(net, &scan.server, &from, &listed),
                // без ресурсов перевод возможен: комиссия берётся с запасом
                tronres::load(net, &scan.server, &from).ok(),
            )
        } else {
            // Solana: всё, что лежит на адресе; названия есть только у известных
            let finder = indexer(&config, coin);
            let held = tokens::load(net, coin, test, &scan.server, &from, &[], finder.as_deref())
                .unwrap_or_default()
                .into_iter()
                .map(|row| {
                    let token = tron::Token {
                        symbol: tokens::intern(&row.symbol),
                        decimals: row.decimals,
                        contract: tokens::intern(&row.contract),
                    };
                    (token, row.units)
                })
                .collect();
            (held, None)
        };
        let ready = AcctReady {
            from,
            index,
            balance,
            tokens,
            resources,
        };
        let coins = chains::amount(balance, coin, test);
        let unit = chains::amount(0, coin, test)
            .trim_start_matches("0 ")
            .to_string();
        let mut assets = vec![json!({"symbol": unit, "text": coins})];
        assets.extend(ready.tokens.iter().map(|(token, have)| {
            json!({
                "symbol": token.symbol,
                "text": format!("{} {}", evm::units_text(*have, token.decimals), token.symbol),
            })
        }));
        let mut body = json!({
            "kind": "acct",
            "symbol": unit,
            "from": ready.from,
            "assets": assets,
        });
        if coin == Coin::Sol {
            // комиссия перевода монеты на каждом уровне платы за приоритет
            let levels: Vec<String> = (0..3)
                .map(|level| chains::amount(u128::from(sol_fee(level, false)), coin, test))
                .collect();
            body["levels"] = json!(levels);
            body["speed"] = json!(config.sol_priority.min(2));
        }
        self.state().acct.insert(coin, ready);
        Ok(body)
    }

    /// Показать окну, во что выльется перевод, ничего не отправляя.
    pub(super) fn acct_plan(&self, coin: Coin, draft: &EvmDraft) -> Result<Value, String> {
        let (_, config, _) = self.evm_context(coin)?;
        let test = config.testnet;
        let ready = self.acct_ready(coin)?;
        let (value, token) = plan(coin, &ready, draft)?;
        let sent = match token {
            Some(t) => format!("{} {}", evm::units_text(value, t.decimals), t.symbol),
            None => chains::amount(value, coin, test),
        };
        let (fee, note) = fee_text(coin, test, &ready, draft.speed, token.is_some());
        Ok(json!({"sent": sent, "fee": fee, "note": note}))
    }

    /// Собрать перевод и отдать его Keywarden на подпись.
    pub(super) fn acct_submit(&self, coin: Coin, draft: &EvmDraft) -> Result<Value, String> {
        let (_, config, scan) = self.evm_context(coin)?;
        let test = config.testnet;
        let ready = self.acct_ready(coin)?;
        let (value, token) = plan(coin, &ready, draft)?;
        let (net, server, from, to) = (&*self.0.tor, &scan.server, &ready.from, &draft.to);
        self.stage(coin, tr!("Собираю перевод").to_string());
        let short = || tr!("не хватает средств вместе с комиссией").to_string();
        let coins = u64::try_from(value).map_err(|_| short());
        let balance = u64::try_from(ready.balance).unwrap_or(u64::MAX);
        let message = if coin == Coin::Sol {
            let token = token.map(|t| (t.contract, t.decimals));
            sol_message(net, server, from, to, coins?, token, draft.speed)?
        } else {
            // ресурсы восстанавливаются и тратятся: перед переводом они спрашиваются заново
            let r = tronres::load(net, server, from)?;
            match token {
                None => {
                    let fee = if tronres::is_new(net, server, from, to)? {
                        TRON_RESERVE
                    } else {
                        r.burn_for_transfer()
                    };
                    let amount = if draft.all {
                        balance.saturating_sub(fee)
                    } else {
                        coins?
                    };
                    if amount == 0 || amount.saturating_add(fee) > balance {
                        return Err(short());
                    }
                    tron_raw(net, server, from, to, amount)?
                }
                Some(t) => {
                    let parameter = format!("{}{value:064x}", abi_address(to)?);
                    let energy = tronres::token_energy(net, server, from, t.contract, &parameter)?;
                    // без TRX на комиссию сеть отменит перевод, а комиссию всё равно возьмёт
                    let burn = r.burn_for_token(energy);
                    if burn > balance {
                        return Err(tr!(
                            "не хватает TRX на комиссию: нужно около {fee}",
                            fee = chains::amount(u128::from(burn), coin, test)
                        )
                        .to_string());
                    }
                    // потолок с запасом: расход энергии может немного вырасти к моменту отправки
                    let limit = (energy * r.energy_price * 6 / 5).max(1_000_000);
                    tron_token_raw(net, server, from, to, t.contract, value, limit)?
                }
            }
        };
        self.acct_sign(coin, message)
    }

    /// Попросить Keywarden подписать: он покажет своё окно с получателем и суммой.
    pub(super) fn acct_sign(&self, coin: Coin, message: String) -> Result<Value, String> {
        let (wallet, config, _) = self.evm_context(coin)?;
        let ready = self.acct_ready(coin)?;
        self.stage(
            coin,
            tr!("Подтвердите перевод в окне Keywarden").to_string(),
        );
        let request = if coin == Coin::Sol {
            // у Solana каждый адрес это отдельный счёт: его номер и есть номер адреса
            Request::SolSign {
                id: wallet,
                test: config.testnet,
                account: ready.index,
                message: message.clone(),
            }
        } else {
            Request::TronSign {
                account: config.coin(&wallet, coin.id()).account,
                id: wallet,
                test: config.testnet,
                index: ready.index,
                raw: message.clone(),
            }
        };
        match (self.0.daemon)(&request) {
            Ok(Response::SolSigned { raw } | Response::TronSigned { raw }) => {
                self.acct_broadcast(coin, &raw)
            }
            Ok(_) => Err(tr!("неожиданный ответ Keywarden").to_string()),
            // сначала PIN или мастер-пароль: собранный перевод ждёт
            Err(refusal) if refusal.needs_auth => {
                self.state().pending.insert(coin, message);
                Ok(json!({"need_auth": true, "pin": self.pin_set()}))
            }
            Err(refusal) => Err(refusal.message),
        }
    }

    fn acct_broadcast(&self, coin: Coin, raw: &str) -> Result<Value, String> {
        let (_, _, scan) = self.evm_context(coin)?;
        let ready = self.acct_ready(coin)?;
        let net = &*self.0.tor;
        self.stage(coin, tr!("Отправляю в сеть").to_string());
        // «такая транзакция уже есть»: её приняли раньше (ответ потерялся), это успех
        let txid = if coin == Coin::Sol {
            let own = data_encoding::BASE64
                .decode(raw.as_bytes())
                .ok()
                .and_then(|b| sol::signed_id(&b));
            match chains::rpc_once(
                net,
                &ready.from,
                &scan.server,
                "sendTransaction",
                json!([raw, {"encoding": "base64"}]),
            ) {
                Ok(v) => v.as_str().unwrap_or_default().to_string(),
                Err(e) if e.contains("already been processed") && own.is_some() => {
                    own.unwrap_or_default()
                }
                Err(e) => return Err(e),
            }
        } else {
            let reply = chains::post_json_once(
                net,
                &ready.from,
                &format!("{}/wallet/broadcasthex", scan.server.trim_end_matches('/')),
                json!({"transaction": raw}),
            )?;
            let own = data_encoding::HEXLOWER_PERMISSIVE
                .decode(raw.as_bytes())
                .ok()
                .and_then(|b| tron::signed_id(&b));
            if reply["code"].as_str() == Some("DUP_TRANSACTION_ERROR")
                && let Some(own) = own
            {
                own
            } else if reply["result"].as_bool() == Some(true) {
                reply["txid"].as_str().unwrap_or_default().to_string()
            } else {
                return Err(tr!(
                    "сеть не приняла перевод: {reason}",
                    reason = refusal_reason(&reply)
                )
                .to_string());
            }
        };
        // остаток изменился: прежний ответ сети для нового перевода уже не годится
        self.state().acct.remove(&coin);
        self.refresh(Some(coin));
        Ok(json!({"txid": txid}))
    }
}

/// Почему узел TRON не принял перевод: причина приходит в hex, иначе остаётся код.
fn refusal_reason(reply: &Value) -> String {
    reply["message"]
        .as_str()
        .and_then(|m| data_encoding::HEXLOWER_PERMISSIVE.decode(m.as_bytes()).ok())
        .and_then(|b| String::from_utf8(b).ok())
        .or_else(|| reply["code"].as_str().map(String::from))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOL_TO: &str = "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T";
    const TRON_TO: &str = "TNPdqto8HiuMzoG7Vv9wyyYhWzCojLeHAF";
    const USDT: tron::Token = tron::Token {
        symbol: "USDT",
        decimals: 6,
        contract: "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t",
    };

    fn ready(balance: u128) -> AcctReady {
        AcctReady {
            from: String::new(),
            index: 0,
            balance,
            tokens: vec![(USDT, 5_000_000)],
            resources: None,
        }
    }

    fn draft(to: &str, amount: &str, all: bool, asset: usize) -> EvmDraft {
        EvmDraft {
            to: to.into(),
            amount: amount.into(),
            all,
            asset,
            speed: 0,
            rate: String::new(),
        }
    }

    #[test]
    fn solana_transfer_leaves_room_for_the_fee() {
        let one = 1_000_000_000u128;
        let fee = u128::from(sol::FEE);
        let half = plan(Coin::Sol, &ready(one), &draft(SOL_TO, "0.5", false, 0)).unwrap();
        assert_eq!(half, (one / 2, None));
        let all = plan(Coin::Sol, &ready(one), &draft(SOL_TO, "", true, 0)).unwrap();
        assert_eq!(all.0 + fee, one);
        // плата за приоритет уменьшает то, что можно отправить целиком
        let mut fast = draft(SOL_TO, "", true, 0);
        fast.speed = 2;
        let urgent = plan(Coin::Sol, &ready(one), &fast).unwrap();
        assert!(urgent.0 < all.0);
        // ровно весь остаток суммой: на комиссию уже не хватает
        assert!(plan(Coin::Sol, &ready(one), &draft(SOL_TO, "1", false, 0)).is_err());
        assert!(plan(Coin::Sol, &ready(fee), &draft(SOL_TO, "", true, 0)).is_err());
        // остаток меньше залога счёта сеть не примет: такой перевод не собираем
        assert!(plan(Coin::Sol, &ready(one), &draft(SOL_TO, "0.9995", false, 0)).is_err());
        assert!(
            plan(
                Coin::Sol,
                &ready(536_640),
                &draft(SOL_TO, "0.0001", false, 0)
            )
            .is_err()
        );
    }

    #[test]
    fn tron_transfer_keeps_the_reserve_and_checks_the_token() {
        let ten = 10_000_000u128;
        // ресурсы не известны: в запасе остаётся столько, сколько сеть берёт за новый адрес
        let all = plan(Coin::Tron, &ready(ten), &draft(TRON_TO, "", true, 0)).unwrap();
        assert_eq!(all.0 + u128::from(TRON_RESERVE), ten);
        let token = plan(Coin::Tron, &ready(ten), &draft(TRON_TO, "2.5", false, 1)).unwrap();
        assert_eq!(token, (2_500_000, Some(USDT)));
        let whole = plan(Coin::Tron, &ready(ten), &draft(TRON_TO, "", true, 1)).unwrap();
        assert_eq!(whole.0, 5_000_000);
        // токена больше, чем есть, и токена с таким номером нет
        assert!(plan(Coin::Tron, &ready(ten), &draft(TRON_TO, "6", false, 1)).is_err());
        assert!(plan(Coin::Tron, &ready(ten), &draft(TRON_TO, "1", false, 2)).is_err());
    }

    #[test]
    fn address_of_another_network_is_refused() {
        let ten = 10_000_000u128;
        assert!(plan(Coin::Tron, &ready(ten), &draft(SOL_TO, "1", false, 0)).is_err());
        assert!(plan(Coin::Sol, &ready(ten), &draft(TRON_TO, "0.001", false, 0)).is_err());
        assert!(plan(Coin::Sol, &ready(ten), &draft("", "1", false, 0)).is_err());
    }

    #[test]
    fn fee_is_described_by_what_is_known() {
        let (fee, note) = fee_text(Coin::Sol, false, &ready(0), 0, true);
        assert!(fee.ends_with("SOL") && note.is_some());
        let (fee, note) = fee_text(Coin::Tron, false, &ready(0), 0, false);
        assert!(fee.contains("1.1") && note.is_none());
        // ресурсов хватает: перевод токена ничего не сжигает
        let mut rich = ready(0);
        rich.resources = Some(Resources {
            bandwidth: (5_000, 5_000),
            energy: (500_000, 500_000),
            energy_price: 100,
            bandwidth_price: 1_000,
            ..Default::default()
        });
        assert_eq!(fee_text(Coin::Tron, false, &rich, 0, true).0, "0 TRX");
    }

    #[test]
    fn node_refusal_is_decoded() {
        // "balance is not sufficient" в hex, как его присылает узел
        let reply = json!({"code": "CONTRACT_VALIDATE_ERROR", "message": "62616c616e6365"});
        assert_eq!(refusal_reason(&reply), "balance");
        assert_eq!(refusal_reason(&json!({"code": "SIGERROR"})), "SIGERROR");
    }
}
