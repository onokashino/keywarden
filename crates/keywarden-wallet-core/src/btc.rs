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

/// Блокчейн Dogecoin отдаёт BlockCypher: у него свой вид запросов и ответов.
pub fn is_blockcypher(server: &str) -> bool {
    server.contains("blockcypher.com")
}

/// Комиссия Dogecoin не торгуется: сеть советует 0.01 DOGE за килобайт (1000 за байт),
/// меньше десятой доли от этого узлы не передают.
const DOGE_RATES: [f64; 3] = [500.0, 1000.0, 2000.0];

fn failed(e: electrum_client::Error) -> String {
    tracing::debug!("Electrum: {e}");
    tr!("сервер Electrum прервал обмен").into()
}

/// Дороже этого байт не стоил ни в одной из сетей (у Dogecoin обычные 1000-2000):
/// выше это ошибка или обман сервера.
const MAX_RATE: f64 = 5000.0;

/// Комиссии по возрастанию, не меньше минимальной и не выше `MAX_RATE`: серверы иногда
/// отвечают нулём или -1, а сломанный сервер может назвать что угодно.
fn tidy(mut rates: [f64; 3]) -> [f64; 3] {
    let mut floor = 1.0f64;
    for r in &mut rates {
        *r = if r.is_finite() {
            r.max(floor).min(MAX_RATE)
        } else {
            floor
        };
        floor = *r;
    }
    rates
}

/// Средняя (медианная) цена байта в следующем блоке по очереди сети. `histogram`: пары
/// «цена, сколько байт ждёт по этой цене». В блок входит около миллиона байт самых дорогих
/// транзакций; если очередь меньше блока, считается по всей очереди.
fn next_block(histogram: &[(f64, u64)]) -> Option<f64> {
    const BLOCK: u64 = 1_000_000;
    let mut by_price = histogram.to_vec();
    by_price.sort_by(|a, b| b.0.total_cmp(&a.0));
    let total: u64 = by_price.iter().map(|h| h.1).sum();
    let half = total.min(BLOCK) / 2;
    let mut seen = 0;
    by_price.into_iter().find_map(|(price, size)| {
        seen += size;
        (seen >= half && size > 0).then_some(price)
    })
}

/// Комиссии сейчас, сат за байт: чтобы попасть в блок за сутки, за час и в следующий блок.
/// Последнее считается по настоящей очереди сети, а не по оценке сервера. Если сервер не
/// ответил, берётся минимальная: перевод всё равно пройдёт, просто не быстро.
pub fn rates(net: &dyn Net, server: &str) -> [f64; 3] {
    if is_blockcypher(server) {
        return DOGE_RATES;
    }
    let found = if electrum::is_electrum(server) {
        electrum::connect(net, server, 0).ok().map(|client| {
            // Electrum отвечает в BTC за килобайт
            let rate = |n| {
                client
                    .estimate_fee(n, None)
                    .map_or(0.0, |btc| btc * 100_000.0)
            };
            let histogram: Vec<(f64, u64)> = client
                .raw_call("mempool.get_fee_histogram", [])
                .ok()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            [
                rate(144),
                rate(6),
                next_block(&histogram).unwrap_or_else(|| rate(2)),
            ]
        })
    } else {
        let server = server.trim_end_matches('/');
        let get = |path: &str| chains::get_json(net, "fees", &format!("{server}{path}")).ok();
        // у серверов вида mempool очередь разложена по будущим блокам; у Esplora только оценки
        let next = get("/v1/fees/mempool-blocks").and_then(|v| v[0]["medianFee"].as_f64());
        match (get("/v1/fees/recommended"), get("/fee-estimates")) {
            (Some(f), _) if f["economyFee"].is_number() => Some([
                f["economyFee"].as_f64().unwrap_or(0.0),
                f["hourFee"].as_f64().unwrap_or(0.0),
                next.or(f["fastestFee"].as_f64()).unwrap_or(0.0),
            ]),
            (_, Some(f)) => Some(["144", "6", "1"].map(|n| f[n].as_f64().unwrap_or(0.0))),
            _ => None,
        }
    };
    if found.is_none() {
        tracing::debug!("комиссии неизвестны");
    }
    tidy(found.unwrap_or([0.0; 3]))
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
    let utxos: Vec<Utxo> = if electrum::is_electrum(server) {
        let client = electrum::connect(net, server, 0)?;
        let scripts = funded
            .iter()
            .map(|a| keys.script(a.chain, a.index))
            .collect::<Result<Vec<_>, _>>()?;
        let lists = client
            .batch_script_list_unspent(scripts.iter().map(|s| s.as_script()))
            .map_err(failed)?;
        funded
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
            .collect()
    } else if is_blockcypher(server) {
        let server = server.trim_end_matches('/');
        let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
        let mut utxos = vec![];
        for a in &funded {
            let reply = chains::get_json(
                net,
                &a.address,
                &format!("{server}/addrs/{}?unspentOnly=true&limit=200", a.address),
            )?;
            // подтверждённые и ещё не подтверждённые монеты лежат в разных списках
            for u in ["txrefs", "unconfirmed_txrefs"]
                .iter()
                .flat_map(|k| reply[k].as_array().into_iter().flatten())
            {
                // -1: запись о трате, а не о монете
                let Some(vout) = u["tx_output_n"].as_i64().filter(|n| *n >= 0) else {
                    continue;
                };
                utxos.push(Utxo {
                    txid: Txid::from_str(u["tx_hash"].as_str().ok_or_else(bad)?)
                        .map_err(|_| bad())?,
                    vout: vout as u32,
                    value: u["value"].as_u64().ok_or_else(bad)?,
                    chain: a.chain,
                    index: a.index,
                });
            }
        }
        utxos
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
        utxos
    };
    Ok(Prepared {
        utxos,
        rates: rates(net, server),
        change_index,
    })
}

/// Прошлые транзакции монет плана: по ним Keywarden сам проверяет суммы входов.
pub fn previous(
    net: &dyn Net,
    server: &str,
    plan: &Plan,
) -> Result<HashMap<Txid, Transaction>, String> {
    transactions(net, server, plan.inputs.iter().map(|u| u.txid).collect())
}

/// Транзакции по номерам, как их отдаёт сервер.
pub fn transactions(
    net: &dyn Net,
    server: &str,
    mut ids: Vec<Txid>,
) -> Result<HashMap<Txid, Transaction>, String> {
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
                let hex = if is_blockcypher(server) {
                    let url = format!("{server}/txs/{id}?includeHex=true&limit=1");
                    chains::get_json(net, &id.to_string(), &url)?["hex"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string()
                } else {
                    chains::get_text(net, &id.to_string(), &format!("{server}/tx/{id}/hex"))?
                };
                bitcoin::consensus::encode::deserialize_hex(hex.trim())
                    .map_err(|_| tr!("сервер ответил не так, как ожидалось").to_string())
            })
            .collect::<Result<Vec<Transaction>, String>>()?
    };
    Ok(ids.into_iter().zip(txs).collect())
}

/// Отправить подписанную транзакцию в сеть. Ответ: её номер.
/// Номер транзакции всегда считается здесь, из подписанной: по нему кошелёк потом узнаёт
/// свой перевод, и сервер не должен его подсказывать.
pub fn broadcast(net: &dyn Net, server: &str, tx: &Transaction) -> Result<Txid, String> {
    let own = tx.compute_txid();
    let said = if electrum::is_electrum(server) {
        electrum::connect(net, server, 0)?
            .transaction_broadcast(tx)
            .map_err(|e| {
                tracing::debug!("Electrum отклонил отправку: {e}");
                tr!("сеть не приняла перевод: {reason}", reason = e)
            })?
    } else {
        let server = server.trim_end_matches('/');
        let hex = bitcoin::consensus::encode::serialize_hex(tx);
        if is_blockcypher(server) {
            let reply = chains::post_json(
                net,
                "broadcast",
                &format!("{server}/txs/push"),
                serde_json::json!({"tx": hex}),
            )?;
            if let Some(error) = reply["error"].as_str() {
                return Err(tr!("сеть не приняла перевод: {reason}", reason = error));
            }
            return Ok(own);
        }
        let id = chains::post_text(net, "broadcast", &format!("{server}/tx"), &hex)?;
        Txid::from_str(id.trim()).map_err(|_| tr!("сервер ответил не так, как ожидалось"))?
    };
    if said != own {
        tracing::warn!("сервер назвал чужой номер отправленной транзакции");
    }
    Ok(own)
}

#[cfg(test)]
mod tests {
    use super::{next_block, tidy};

    #[test]
    fn next_block_price_is_the_median_of_the_dearest_megabyte() {
        // очередь на три блока: в следующий войдут 600 000 байт по 50 и 400 000 по 20
        let queue = [(5.0, 2_000_000), (50.0, 600_000), (20.0, 400_000)];
        assert_eq!(next_block(&queue), Some(50.0));
        // дорогих мало: середина блока приходится на транзакции по 20
        assert_eq!(
            next_block(&[(50.0, 100_000), (20.0, 900_000), (5.0, 9_000_000)]),
            Some(20.0)
        );
        // очередь меньше блока: войдут все, считается по всей очереди
        assert_eq!(next_block(&[(3.0, 10_000), (1.0, 50_000)]), Some(1.0));
        assert_eq!(next_block(&[]), None);
    }

    #[test]
    fn rates_are_sane_whatever_the_server_says() {
        assert_eq!(tidy([0.0, -1.0, f64::NAN]), [1.0, 1.0, 1.0]);
        assert_eq!(tidy([2.0, 1.0, 9.5]), [2.0, 2.0, 9.5]);
        assert_eq!(tidy([1.2, 3.4, 8.0]), [1.2, 3.4, 8.0]);
        assert_eq!(
            tidy([1.0, 2.0, 2_000_000.0]),
            [1.0, 2.0, super::MAX_RATE],
            "абсурдная цена срезана"
        );
    }
}
