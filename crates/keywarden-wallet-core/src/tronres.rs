//! Ресурсы TRON. Перевод в этой сети тратит не монеты, а ресурсы адреса: пропускную
//! способность (обычные переводы) и энергию (переводы токенов). Немного пропускной
//! способности сеть даёт каждому бесплатно, остальное даёт заморозка TRX. Если ресурса не
//! хватает, сеть сжигает за него TRX. Здесь: сколько ресурсов у адреса, во что обойдётся
//! перевод и подготовка заморозки.

use crate::chains::{self, Net};
use keywarden_core::tr;
use keywarden_core::tron::{self, Stake, StakeKind};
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
    /// сколько sun сеть берёт за пометку в транзакции (с ней идёт обмен)
    pub memo_fee: u64,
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
            memo_fee: 1_000_000,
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
                (Some("getMemoFee"), Some(v)) => r.memo_fee = v,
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

/// Представитель сети, за которого можно голосовать.
#[derive(Debug, Clone, PartialEq)]
pub struct Witness {
    pub address: String,
    /// сколько голосов у него сейчас
    pub votes: u64,
    /// сайт, который он сам о себе указал: единственное, что о нём сообщает сеть
    pub site: String,
}

/// Голоса адреса и награда за них.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Voting {
    /// сколько голосов даёт замороженный TRX и сколько из них уже отдано
    pub power: u64,
    pub used: u64,
    /// за кого отданы: адрес и число голосов
    pub votes: Vec<(String, u64)>,
    /// награда, которую можно забрать, sun
    pub reward: u64,
    /// первые по числу голосов представители
    pub witnesses: Vec<Witness>,
}

/// Сколько представителей показывать: первые 27 по голосам производят блоки и платят награду.
const WITNESSES: usize = 27;

fn voting_from(resource: &Value, account: &Value, reward: &Value, list: &Value) -> Voting {
    let num = |v: &Value| v.as_u64().unwrap_or(0);
    let mut witnesses: Vec<Witness> = list["witnesses"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| {
            let hex = w["address"].as_str()?;
            let bytes = data_encoding::HEXLOWER_PERMISSIVE
                .decode(hex.as_bytes())
                .ok()?;
            // сайт пишет сам представитель: только печатные знаки и не длиннее строки
            let site: String = w["url"]
                .as_str()
                .unwrap_or_default()
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_end_matches('/')
                .chars()
                .filter(|c| c.is_ascii_graphic())
                .take(40)
                .collect();
            Some(Witness {
                address: tron::address_text(&<[u8; 21]>::try_from(bytes).ok()?),
                votes: num(&w["voteCount"]),
                site,
            })
        })
        .collect();
    witnesses.sort_by_key(|w| std::cmp::Reverse(w.votes));
    witnesses.truncate(WITNESSES);
    Voting {
        power: num(&resource["tronPowerLimit"]),
        used: num(&resource["tronPowerUsed"]),
        votes: account["votes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| {
                Some((
                    v["vote_address"].as_str()?.to_string(),
                    num(&v["vote_count"]),
                ))
            })
            .collect(),
        reward: num(&reward["reward"]),
        witnesses,
    }
}

/// Голоса адреса, награда и список представителей.
pub fn voting(net: &dyn Net, server: &str, address: &str) -> Result<Voting, String> {
    let base = server.trim_end_matches('/');
    let ask = |path: &str| {
        chains::post_json(
            net,
            address,
            &format!("{base}/wallet/{path}"),
            json!({"address": address, "visible": true}),
        )
    };
    Ok(voting_from(
        &ask("getaccountresource")?,
        &ask("getaccount")?,
        &ask("getReward")?,
        // список общий для всех, адрес в запросе ни к чему
        &chains::post_json(
            net,
            "witnesses",
            &format!("{base}/wallet/listwitnesses"),
            json!({}),
        )?,
    ))
}

/// Голосование (`votes`: адрес и число голосов) или, если голосов нет, сбор награды: данные
/// для подписи (hex). Их собирает узел, ответ разбирается и сверяется с тем, что просили.
pub fn vote_raw(
    net: &dyn Net,
    server: &str,
    from: &str,
    votes: &[(String, u64)],
) -> Result<String, String> {
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let (path, body) = if votes.is_empty() {
        (
            "withdrawbalance",
            json!({"owner_address": from, "visible": true}),
        )
    } else {
        let list: Vec<Value> = votes
            .iter()
            .map(|(to, count)| json!({"vote_address": to, "vote_count": count}))
            .collect();
        (
            "votewitnessaccount",
            json!({"owner_address": from, "votes": list, "visible": true}),
        )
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
    let t = tron::Vote::parse(&raw)?;
    let mut wanted = vec![];
    for (to, count) in votes {
        wanted.push((tron::parse_address(to)?, *count));
    }
    if t.from != tron::parse_address(from)? || t.votes != wanted {
        return Err(tr!("сервер собрал не ту операцию: отправка остановлена").into());
    }
    Ok(hex.to_lowercase())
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

#[cfg(test)]
mod voting_tests {
    // не `use super::*`: вместе с ним приходит #[test] из gpui и подменяет обычный
    use super::voting_from;
    use serde_json::json;

    #[test]
    fn voting_state_is_read_and_witness_names_are_cleaned() {
        let list = json!({"witnesses": [
            {"address": "4162398d516b555ac64af24416e05c199c01823048", "voteCount": 5, "url": "https://a.example/"},
            {"address": "41c189fa6fc9ed7a3580c3fe291915d5c6a6259be7", "voteCount": 9,
             "url": "http://evil\u{202e}.example/\npath"},
            {"address": "zz", "voteCount": 100},
        ]});
        let v = voting_from(
            &json!({"tronPowerLimit": 20000, "tronPowerUsed": 150}),
            &json!({"votes": [{"vote_address": "TTcYhypP8m4phDhN6oRexz2174zAerjEWP", "vote_count": 150}]}),
            &json!({"reward": 7}),
            &list,
        );
        assert_eq!((v.power, v.used, v.reward), (20000, 150, 7));
        assert_eq!(
            v.votes,
            vec![("TTcYhypP8m4phDhN6oRexz2174zAerjEWP".to_string(), 150)]
        );
        // по убыванию голосов; запись с негодным адресом отброшена
        assert_eq!(v.witnesses.len(), 2);
        assert_eq!(v.witnesses[0].address, "TTcYhypP8m4phDhN6oRexz2174zAerjEWP");
        assert_eq!(v.witnesses[0].site, "evil.example/path");
        assert_eq!(v.witnesses[1].site, "a.example");
    }
}

#[cfg(test)]
mod live {
    // не `use super::*`: вместе с ним приходит #[test] из gpui и подменяет обычный
    use super::{vote_raw, voting};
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

    /// Настоящая нода строит голосование, а разбор принимает его байт в байт:
    /// `cargo test -p keywarden-wallet tronres::live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn node_built_vote_is_parsed_and_matches() {
        let server = "https://api.trongrid.io";
        // чужой адрес со свободными голосами: подписи здесь нет, только сборка
        let from = "TTcYhypP8m4phDhN6oRexz2174zAerjEWP";
        let v = voting(&Direct, server, from).unwrap();
        println!(
            "power {} used {} reward {} witnesses {}",
            v.power,
            v.used,
            v.reward,
            v.witnesses.len()
        );
        assert!(v.power > 0 && v.witnesses.len() > 20);
        let to = v.witnesses[0].address.clone();
        std::thread::sleep(std::time::Duration::from_secs(2));
        let raw = vote_raw(&Direct, server, from, &[(to, 3)]).unwrap();
        assert!(!raw.is_empty());
        // сбор награды: у этого адреса она есть, поэтому нода операцию строит
        std::thread::sleep(std::time::Duration::from_secs(2));
        assert!(!vote_raw(&Direct, server, from, &[]).unwrap().is_empty());
    }
}
