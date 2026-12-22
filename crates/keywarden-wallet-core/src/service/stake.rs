//! Стейкинг: заморозка TRX ради ресурсов и голоса в TRON, счета стейка в Solana.
//! Операцию собирает служба, показывает и подписывает Keywarden, как обычный перевод.

use super::*;
use crate::solstake::{self, Staking};
use crate::tronres::{self, Resources, TOKEN_ENERGY, Voting};
use keywarden_core::sol::{self, StakeOp};
use keywarden_core::tron::StakeKind;

/// Адрес коротко: начало и конец.
fn short(address: &str) -> String {
    match address.char_indices().nth_back(5) {
        Some((tail, _)) if address.len() > 16 => format!("{}…{}", &address[..8], &address[tail..]),
        _ => address.to_string(),
    }
}

/// Сколько TRX уйдёт в операцию с заморозкой (sun). `frozen`: сколько заморожено ради
/// выбранного ресурса.
fn tron_amount(
    kind: StakeKind,
    text: &str,
    frozen: u64,
    r: &Resources,
    balance: u128,
) -> Result<u64, String> {
    let short = || tr!("не хватает средств вместе с комиссией").to_string();
    let amount = match kind {
        StakeKind::Withdraw => 0,
        _ => keywarden_core::evm::parse_units(text.trim(), 6)
            .and_then(|v| u64::try_from(v).map_err(|_| tr!("слишком много").to_string()))?,
    };
    // сама операция тоже занимает место в блоке: на него должно остаться
    let fee = u128::from(r.burn_for_transfer());
    match kind {
        StakeKind::Freeze if amount < 1_000_000 => {
            Err(tr!("Заморозить можно от 1 TRX").to_string())
        }
        StakeKind::Unfreeze if amount == 0 || amount > frozen => {
            Err(tr!("Столько ради этого ресурса не заморожено").to_string())
        }
        // свободными TRX платится только заморозка; остальным хватит комиссии
        StakeKind::Freeze if u128::from(amount) + fee > balance => Err(short()),
        _ if fee > balance => Err(short()),
        _ => Ok(amount),
    }
}

/// Новый стейк Solana из полей формы: валидатор и сумма.
fn sol_delegate(
    staking: &Staking,
    vote: &str,
    amount: &str,
    balance: u128,
) -> Result<StakeOp, String> {
    let number = staking.free.ok_or_else(|| {
        tr!("Свободных счетов стейка не осталось: выведите один из остановленных").to_string()
    })?;
    let vote = sol::parse_address(vote.trim())
        .map_err(|_| tr!("Укажите адрес валидатора или выберите из списка").to_string())?;
    let amount = keywarden_core::evm::parse_units(&amount.trim().replace(',', "."), 9)
        .ok()
        .and_then(|v| u64::try_from(v).ok())
        .ok_or_else(|| tr!("Укажите сумму числом").to_string())?;
    if amount < staking.min {
        return Err(tr!(
            "Слишком мало: сеть принимает в стейк не меньше {min} SOL",
            min = solstake::sol_text(staking.min)
        )
        .to_string());
    }
    // сверх суммы на счёт стейка кладётся его залог
    let lamports = amount
        .checked_add(sol::STAKE_RENT)
        .ok_or_else(|| tr!("Укажите сумму числом").to_string())?;
    // на адресе должно остаться на комиссии: иначе стейк будет нечем остановить
    if balance < u128::from(lamports) + 2_000_000 {
        return Err(tr!("Столько на адресе нет: оставьте немного на комиссии").to_string());
    }
    Ok(StakeOp::Delegate {
        number,
        lamports,
        vote,
    })
}

fn tron_json(r: &Resources, voting: &Result<Voting, String>, test: bool) -> Value {
    let trx = |sun: u64| chains::amount(u128::from(sun), Coin::Tron, test);
    let left = |(now, all): (u64, u64)| tr!("{left} из {all}", left = now, all = all).to_string();
    let (low, high) = (
        r.burn_for_token(TOKEN_ENERGY.0),
        r.burn_for_token(TOKEN_ENERGY.1),
    );
    let unfreezing: Vec<Value> = r
        .unfreezing
        .iter()
        .map(|(amount, at)| json!({"amount": trx(*amount), "when": when((*at / 1000) as i64)}))
        .collect();
    let mut body = json!({
        "kind": "tron",
        "bandwidth": left(r.bandwidth),
        "bandwidth_note": match r.burn_for_transfer() {
            0 => tr!("хватает на перевод TRX: комиссии не будет").to_string(),
            fee => tr!("на перевод TRX не хватает: сгорит {fee}", fee = trx(fee)).to_string(),
        },
        "energy": left(r.energy),
        "energy_note": if high == 0 {
            tr!("хватает на перевод токена: комиссии не будет").to_string()
        } else {
            tr!(
                "перевод токена сожжёт от {low} до {high}",
                low = trx(low),
                high = trx(high)
            )
            .to_string()
        },
        "frozen": trx(r.frozen_energy + r.frozen_bandwidth),
        "frozen_note": tr!(
            "ради энергии {energy}, ради пропускной способности {bandwidth}",
            energy = trx(r.frozen_energy),
            bandwidth = trx(r.frozen_bandwidth)
        )
        .to_string(),
        "unfreezing": unfreezing,
        "withdrawable": if r.withdrawable > 0 { trx(r.withdrawable) } else { String::new() },
    });
    match voting {
        Ok(v) => {
            let witnesses: Vec<Value> = v
                .witnesses
                .iter()
                .map(|w| {
                    json!({
                        "address": w.address,
                        "name": if w.site.is_empty() { short(&w.address) } else { w.site.clone() },
                        "votes": w.votes,
                        "mine": v.votes.iter().find(|(a, _)| *a == w.address).map(|(_, n)| *n),
                    })
                })
                .collect();
            body["voting"] = json!({
                "power": v.power,
                "used": v.used,
                "reward": trx(v.reward),
                "can_claim": v.reward > 0,
                "witnesses": witnesses,
            });
        }
        Err(e) => body["voting_error"] = json!(e),
    }
    body
}

fn sol_json(staking: &Staking, test: bool) -> Value {
    let unit = if test { "tSOL" } else { "SOL" };
    let accounts: Vec<Value> = staking
        .accounts
        .iter()
        .map(|s| {
            let (state, action) = match s.state {
                solstake::State::Activating => (tr!("включается"), "stop"),
                solstake::State::Active => (tr!("работает"), "stop"),
                solstake::State::Deactivating => (tr!("останавливается"), ""),
                solstake::State::Free => (tr!("свободен"), "withdraw"),
            };
            json!({
                "address": s.address,
                "short": short(&s.address),
                "amount": format!("{} {unit}", solstake::sol_text(s.lamports)),
                "state": state.to_string(),
                "working": s.state == solstake::State::Active,
                "action": action,
                "voter": s.voter.as_deref().map(short),
            })
        })
        .collect();
    let validators: Vec<Value> = staking
        .validators
        .iter()
        .map(|v| {
            json!({
                "vote": v.vote,
                "short": short(&v.vote),
                "commission": v.commission,
                "stake": format!("{} {unit}", v.stake / 1_000_000_000),
            })
        })
        .collect();
    json!({
        "kind": "sol",
        "accounts": accounts,
        "free": staking.free.is_some(),
        "min": format!("{} {unit}", solstake::sol_text(staking.min)),
        "validators": validators,
    })
}

impl Service {
    /// Что у адреса в стейке и что с этим можно сделать. `index`: номер адреса.
    pub(super) fn stake_load(&self, coin: Coin, index: u32) -> Result<Value, String> {
        if !matches!(coin, Coin::Sol | Coin::Tron) {
            return Err(tr!("в этой сети стейкинга нет").to_string());
        }
        // тот же адрес и остаток, что у перевода: ими же операция потом подписывается
        self.acct_prepare(coin, index)?;
        let ready = self.acct_ready(coin)?;
        let (_, config, scan) = self.evm_context(coin)?;
        let (net, test) = (&*self.0.tor, config.testnet);
        let mut body = if coin == Coin::Tron {
            let r = match ready.resources {
                Some(r) => r,
                None => tronres::load(net, &scan.server, &ready.from)?,
            };
            // голоса отдельным запросом: без них ресурсы всё равно видны
            let voting = tronres::voting(net, &scan.server, &ready.from);
            tron_json(&r, &voting, test)
        } else {
            let staking = solstake::load(net, &scan.server, &ready.from)?;
            let body = sol_json(&staking, test);
            self.state().staking = Some(staking);
            body
        };
        body["from"] = json!(ready.from);
        body["balance"] = json!(chains::amount(ready.balance, coin, test));
        Ok(body)
    }

    /// Собрать операцию стейкинга и отдать её Keywarden на подпись.
    pub(super) fn stake_act(&self, coin: Coin, request: &Value) -> Result<Value, String> {
        let ready = self.acct_ready(coin)?;
        let (_, config, scan) = self.evm_context(coin)?;
        let (net, server, from) = (&*self.0.tor, &scan.server, &ready.from);
        let op = request["op"].as_str().unwrap_or_default();
        let field = |name: &str| request[name].as_str().unwrap_or_default();
        self.stage(coin, tr!("Собираю операцию").to_string());
        let unknown = || tr!("неизвестная команда").to_string();
        let raw = if coin == Coin::Tron {
            match op {
                "claim" => tronres::vote_raw(net, server, from, &[])?,
                "vote" => {
                    let power = tronres::voting(net, server, from)?.power;
                    if power == 0 {
                        return Err(tr!(
                            "Голосов нет: их даёт замороженный TRX, один голос за один TRX"
                        )
                        .to_string());
                    }
                    tronres::vote_raw(net, server, from, &[(field("to").to_string(), power)])?
                }
                _ => {
                    let kind = match op {
                        "freeze" => StakeKind::Freeze,
                        "unfreeze" => StakeKind::Unfreeze,
                        "withdraw" => StakeKind::Withdraw,
                        _ => return Err(unknown()),
                    };
                    let energy = request["energy"].as_bool().unwrap_or(true);
                    // ресурсы восстанавливаются и тратятся: перед операцией они спрашиваются заново
                    let r = tronres::load(net, server, from)?;
                    let frozen = if energy {
                        r.frozen_energy
                    } else {
                        r.frozen_bandwidth
                    };
                    let amount = tron_amount(kind, field("amount"), frozen, &r, ready.balance)?;
                    tronres::stake_raw(net, server, from, kind, amount, energy)?
                }
            }
        } else {
            let staking = self
                .state()
                .staking
                .clone()
                .ok_or_else(|| tr!("сначала откройте стейкинг").to_string())?;
            // сумму счёта стейка берём из ответа сети, а не из окна
            let own = |address: &str| {
                staking
                    .accounts
                    .iter()
                    .find(|s| s.address == address)
                    .ok_or_else(|| tr!("такого счёта стейка у адреса нет").to_string())
            };
            let op = match op {
                "delegate" => {
                    sol_delegate(&staking, field("vote"), field("amount"), ready.balance)?
                }
                "stop" => StakeOp::Deactivate {
                    stake: sol::parse_address(&own(field("stake"))?.address)?,
                },
                "withdraw" => {
                    let account = own(field("stake"))?;
                    StakeOp::Withdraw {
                        stake: sol::parse_address(&account.address)?,
                        lamports: account.lamports,
                    }
                }
                _ => return Err(unknown()),
            };
            solstake::message(net, server, from, op, config.sol_priority.min(2))?
        };
        self.acct_sign(coin, raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resources() -> Resources {
        Resources {
            bandwidth: (0, 600),
            energy: (0, 0),
            frozen_energy: 50_000_000,
            frozen_bandwidth: 5_000_000,
            energy_price: 100,
            bandwidth_price: 1_000,
            ..Default::default()
        }
    }

    #[test]
    fn freezing_needs_free_trx_and_unfreezing_needs_frozen() {
        let r = resources();
        let fee = u128::from(r.burn_for_transfer());
        assert!(fee > 0);
        let ten = 10_000_000u128;
        assert_eq!(
            tron_amount(StakeKind::Freeze, "5", 0, &r, ten),
            Ok(5_000_000)
        );
        assert!(tron_amount(StakeKind::Freeze, "0.5", 0, &r, ten).is_err());
        // вся сумма в заморозку: на место в блоке не остаётся
        assert!(tron_amount(StakeKind::Freeze, "10", 0, &r, ten).is_err());
        assert_eq!(
            tron_amount(StakeKind::Unfreeze, "50", r.frozen_energy, &r, ten),
            Ok(50_000_000)
        );
        assert!(tron_amount(StakeKind::Unfreeze, "51", r.frozen_energy, &r, ten).is_err());
        // забрать размороженное: сумму называет сеть, нужна только комиссия
        assert_eq!(tron_amount(StakeKind::Withdraw, "", 0, &r, fee), Ok(0));
        assert!(tron_amount(StakeKind::Withdraw, "", 0, &r, fee - 1).is_err());
    }

    #[test]
    fn new_solana_stake_keeps_the_rent_and_the_fees() {
        let vote = "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T";
        let staking = Staking {
            accounts: vec![],
            free: Some(3),
            min: 1_000_000_000,
            validators: vec![],
        };
        let rich = 5_000_000_000u128;
        let Ok(StakeOp::Delegate {
            number, lamports, ..
        }) = sol_delegate(&staking, vote, "1,5", rich)
        else {
            panic!("стейк не собрался");
        };
        assert_eq!((number, lamports), (3, 1_500_000_000 + sol::STAKE_RENT));
        assert!(sol_delegate(&staking, vote, "0.5", rich).is_err());
        assert!(sol_delegate(&staking, "не адрес", "2", rich).is_err());
        // ровно сумма и залог на адресе: на комиссии не остаётся
        let tight = u128::from(1_000_000_000 + sol::STAKE_RENT);
        assert!(sol_delegate(&staking, vote, "1", tight).is_err());
        let full = Staking {
            free: None,
            ..staking
        };
        assert!(sol_delegate(&full, vote, "2", rich).is_err());
    }

    #[test]
    fn window_sees_states_and_what_can_be_done() {
        let staking = Staking {
            accounts: vec![solstake::Staked {
                address: "F1guLKi5uwqD2iaTupsoHnwBmSVbLhovmdSvER6XrMVB".into(),
                lamports: 2_000_000_000,
                state: solstake::State::Free,
                voter: None,
            }],
            free: None,
            min: 1_000_000_000,
            validators: vec![],
        };
        let body = sol_json(&staking, false);
        assert_eq!(body["accounts"][0]["action"], "withdraw");
        assert_eq!(body["accounts"][0]["amount"], "2 SOL");
        assert_eq!(body["accounts"][0]["short"], "F1guLKi5…6XrMVB");
        assert_eq!(body["free"], false);
        let tron = tron_json(&resources(), &Err("нет связи".into()), false);
        assert_eq!(tron["bandwidth"], "0 из 600");
        assert_eq!(tron["voting_error"], "нет связи");
        assert_eq!(tron["withdrawable"], "");
    }
}
