//! Что отправке Bitcoin нужно от сети: монеты кошелька, комиссии, прошлые транзакции и сама
//! отправка. Два вида серверов: Electrum (адрес ssl:// или tcp://) и обозреватель Esplora.

use crate::chains::{self, Found, Net};
use crate::electrum;
use crate::send::{Keys, Plan, Utxo};
use bitcoin::{Transaction, Txid};
use electrum_client::ElectrumApi;
use keywarden_core::tr;
use std::collections::HashMap;
use std::str::FromStr;

/// Всё, что нужно для формы отправки.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub utxos: Vec<Utxo>,
    /// сат за виртуальный байт: не спеша, обычно, быстро
    pub rates: [f64; 3],
    /// первый свободный адрес сдачи
    pub change_index: u32,
}

/// Блоков до подтверждения для трёх скоростей: около суток, часа и двадцати минут.
const TARGETS: [usize; 3] = [144, 6, 2];

fn failed(e: electrum_client::Error) -> String {
    tracing::debug!("Electrum: {e}");
    tr!("сервер Electrum прервал обмен").into()
}

/// Комиссии по возрастанию и не меньше минимальной: серверы иногда отвечают нулём или -1.
fn tidy(mut rates: [f64; 3]) -> [f64; 3] {
    let mut floor = 1.0f64;
    for r in &mut rates {
        *r = if r.is_finite() { r.max(floor) } else { floor };
        floor = *r;
    }
    rates
}

/// Комиссии у обозревателя. Esplora и mempool отдают их по разным адресам; если не ответил
/// ни один, берётся минимальная: перевод всё равно пройдёт, просто не быстро.
fn esplora_rates(net: &dyn Net, server: &str) -> [f64; 3] {
    if let Ok(fees) = chains::get_json(net, "fees", &format!("{server}/fee-estimates")) {
        return TARGETS.map(|n| fees[n.to_string()].as_f64().unwrap_or(0.0));
    }
    match chains::get_json(net, "fees", &format!("{server}/v1/fees/recommended")) {
        Ok(fees) => {
            ["economyFee", "halfHourFee", "fastestFee"].map(|k| fees[k].as_f64().unwrap_or(0.0))
        }
        Err(e) => {
            tracing::debug!("комиссии неизвестны: {e}");
            [0.0; 3]
        }
    }
}

pub fn prepare(
    net: &dyn Net,
    server: &str,
    keys: &Keys,
    found: &Found,
) -> Result<Prepared, String> {
    let funded: Vec<_> = found.addresses.iter().filter(|a| a.units > 0).collect();
    let change_index = found
        .addresses
        .iter()
        .find(|a| a.chain == 1 && !a.used)
        .map_or(0, |a| a.index);
    let (utxos, rates) = if electrum::is_electrum(server) {
        let client = electrum::connect(net, server, 0)?;
        let scripts = funded
            .iter()
            .map(|a| keys.script(a.chain, a.index))
            .collect::<Result<Vec<_>, _>>()?;
        let lists = client
            .batch_script_list_unspent(scripts.iter().map(|s| s.as_script()))
            .map_err(failed)?;
        let utxos = funded
            .iter()
            .zip(lists)
            .flat_map(|(a, list)| {
                list.into_iter().map(|u| Utxo {
                    txid: u.tx_hash,
                    vout: u.tx_pos as u32,
                    value: u.value,
                    chain: a.chain,
                    index: a.index,
                })
            })
            .collect();
        // Electrum отвечает в BTC за килобайт
        let rate = |n| {
            client
                .estimate_fee(n, None)
                .map_or(0.0, |btc| btc * 100_000.0)
        };
        (utxos, TARGETS.map(rate))
    } else {
        let server = server.trim_end_matches('/');
        let mut utxos = vec![];
        for a in &funded {
            let list = chains::get_json(
                net,
                &a.address,
                &format!("{server}/address/{}/utxo", a.address),
            )?;
            for u in list
                .as_array()
                .ok_or(tr!("сервер ответил не так, как ожидалось"))?
            {
                let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
                utxos.push(Utxo {
                    txid: Txid::from_str(u["txid"].as_str().ok_or_else(bad)?).map_err(|_| bad())?,
                    vout: u["vout"].as_u64().ok_or_else(bad)? as u32,
                    value: u["value"].as_u64().ok_or_else(bad)?,
                    chain: a.chain,
                    index: a.index,
                });
            }
        }
        (utxos, esplora_rates(net, server))
    };
    Ok(Prepared {
        utxos,
        rates: tidy(rates),
        change_index,
    })
}

/// Прошлые транзакции монет плана: по ним Keywarden сам проверяет суммы входов.
pub fn previous(
    net: &dyn Net,
    server: &str,
    plan: &Plan,
) -> Result<HashMap<Txid, Transaction>, String> {
    let mut ids: Vec<Txid> = plan.inputs.iter().map(|u| u.txid).collect();
    ids.sort();
    ids.dedup();
    let txs = if electrum::is_electrum(server) {
        electrum::connect(net, server, 0)?
            .batch_transaction_get(ids.iter())
            .map_err(failed)?
    } else {
        let server = server.trim_end_matches('/');
        ids.iter()
            .map(|id| {
                let hex = chains::get_text(net, &id.to_string(), &format!("{server}/tx/{id}/hex"))?;
                bitcoin::consensus::encode::deserialize_hex(hex.trim())
                    .map_err(|_| tr!("сервер ответил не так, как ожидалось").to_string())
            })
            .collect::<Result<Vec<Transaction>, String>>()?
    };
    Ok(ids.into_iter().zip(txs).collect())
}

/// Отправить подписанную транзакцию в сеть. Ответ: её номер.
pub fn broadcast(net: &dyn Net, server: &str, tx: &Transaction) -> Result<Txid, String> {
    if electrum::is_electrum(server) {
        return electrum::connect(net, server, 0)?
            .transaction_broadcast(tx)
            .map_err(|e| {
                tracing::debug!("Electrum отклонил отправку: {e}");
                tr!("сеть не приняла перевод: {reason}", reason = e)
            });
    }
    let server = server.trim_end_matches('/');
    let hex = bitcoin::consensus::encode::serialize_hex(tx);
    let id = chains::post_text(net, "broadcast", &format!("{server}/tx"), &hex)?;
    Txid::from_str(id.trim()).map_err(|_| tr!("сервер ответил не так, как ожидалось").into())
}

#[cfg(test)]
mod tests {
    use super::tidy;

    #[test]
    fn rates_are_sane_whatever_the_server_says() {
        assert_eq!(tidy([0.0, -1.0, f64::NAN]), [1.0, 1.0, 1.0]);
        assert_eq!(tidy([2.0, 1.0, 9.5]), [2.0, 2.0, 9.5]);
        assert_eq!(tidy([1.2, 3.4, 8.0]), [1.2, 3.4, 8.0]);
    }
}
