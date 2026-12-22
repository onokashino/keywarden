//! Bitcoin и Litecoin через сервер Electrum: один сеанс через Tor вместо десятков запросов
//! к обозревателю. Обход адресов занимает секунды; этот же сеанс даёт монеты для траты,
//! комиссии и отправку транзакции.
//!
//! Цена скорости: сервер видит все адреса кошелька в одном сеансе и может связать их между
//! собой (IP он по-прежнему не видит). Кому это важно, ставит свой сервер или обозреватель
//! (адрес https://...): тот спрашивается по одному адресу на цепочку.

use crate::chains::{Address, Found, Net, Progress, Query};
use electrum_client::bitcoin::ScriptBuf;
use electrum_client::{Client, ConfigBuilder, ElectrumApi, Socks5Config};
use keywarden_core::tr;
use keywarden_core::wallet_derive::parse_xpub;
use std::time::Duration;

/// Адреса за один запрос: столько же, сколько подряд пустых нужно для конца обхода.
const BATCH: u32 = 20;

pub fn is_electrum(server: &str) -> bool {
    server.starts_with("ssl://") || server.starts_with("tcp://")
}

/// Сеанс с сервером через свою цепочку Tor. `attempt`: номер попытки, у каждой цепочка новая.
pub fn connect(net: &dyn Net, server: &str, attempt: u32) -> Result<Client, String> {
    let socks = net
        .socks(&format!("{server}#{attempt}"))
        .ok_or(tr!("нет связи через Tor"))?;
    let host = server.split("://").nth(1).unwrap_or(server);
    let config = ConfigBuilder::new()
        .socks5(Some(Socks5Config::with_credentials(
            socks.addr, socks.user, socks.pass,
        )))
        .timeout(Some(Duration::from_secs(30)))
        .retry(1)
        // у onion-адреса подлинность сервера удостоверяет сам адрес
        .validate_domain(!host.contains(".onion"))
        .build();
    crate::journal::note(
        crate::journal::Level::Info,
        format!("Electrum session {host}"),
    );
    Client::from_config(server, config).map_err(|e| {
        tracing::debug!("Electrum {server}: {e}");
        tr!("сервер Electrum не отвечает").to_string()
    })
}

fn failed(e: electrum_client::Error) -> String {
    tracing::debug!("Electrum: {e}");
    tr!("сервер Electrum прервал обмен").into()
}

/// Обход адресов аккаунта (приём и сдача) до двадцати подряд неиспользованных.
fn walk(client: &Client, q: &Query, done: &Progress) -> Result<Found, String> {
    let key = parse_xpub(q.xpub.ok_or(tr!("сервер ответил не так, как ожидалось"))?)?;
    let mut found = Found::default();
    for chain in 0..2 {
        let mut unused = 0;
        let mut start = 0;
        while unused < BATCH {
            let batch: Vec<(u32, String, ScriptBuf)> = (start..start + BATCH)
                .map(|i| {
                    Ok((
                        i,
                        key.address_on(q.coin, q.kind, chain, i, q.test)?,
                        ScriptBuf::from_bytes(key.script_pubkey(q.kind, chain, i)?),
                    ))
                })
                .collect::<Result<_, String>>()?;
            let scripts = || batch.iter().map(|(_, _, s)| s.as_script());
            let history = client.batch_script_get_history(scripts()).map_err(failed)?;
            let balances = client.batch_script_get_balance(scripts()).map_err(failed)?;
            if history.len() != batch.len() || balances.len() != batch.len() {
                return Err(tr!("сервер ответил не так, как ожидалось").into());
            }
            for (((index, address, _), txs), balance) in
                batch.into_iter().zip(history).zip(balances)
            {
                let used = !txs.is_empty();
                unused = if used { 0 } else { unused + 1 };
                // неподтверждённое тоже показываем; у некоторых серверов оно со знаком минус
                let units =
                    (balance.confirmed as i128 + balance.unconfirmed as i128).max(0) as u128;
                found.units += units;
                let a = Address {
                    chain,
                    index,
                    address,
                    units,
                    used,
                    txs: txs
                        .iter()
                        .map(|t| (t.tx_hash.to_string(), t.height))
                        .collect(),
                };
                done.note(&a);
                found.addresses.push(a);
                done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            start += BATCH;
        }
    }
    Ok(found)
}

/// Баланс и адреса кошелька через Electrum. Несколько попыток, каждая новой цепочкой Tor.
pub fn scan(net: &dyn Net, q: &Query, done: &Progress) -> Result<Found, String> {
    let mut last = String::new();
    for attempt in 0..3 {
        done.store(0, std::sync::atomic::Ordering::Relaxed);
        match connect(net, q.server, attempt).and_then(|c| walk(&c, q, done)) {
            Ok(found) => return Ok(found),
            Err(e) => last = e,
        }
    }
    // сервер по умолчанию молчит: спрашиваем обозреватель, чтобы человек не остался без баланса
    if let Some(spare) = crate::chains::fallback_server(q.coin, q.test, q.server) {
        tracing::debug!("Electrum молчит, спрашиваю {spare}");
        done.store(0, std::sync::atomic::Ordering::Relaxed);
        return crate::chains::find(
            net,
            &Query {
                server: spare,
                ..*q
            },
            done,
        );
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::is_electrum;

    #[test]
    fn server_kind_by_scheme() {
        assert!(is_electrum("ssl://electrum.blockstream.info:50002"));
        assert!(is_electrum("tcp://abc.onion:110"));
        assert!(!is_electrum("https://blockstream.info/api"));
    }
}
