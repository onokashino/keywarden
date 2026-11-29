//! История операций Bitcoin и Litecoin и карта связей между адресами кошелька.
//!
//! История собирается из транзакций самого кошелька: сколько пришло на его адреса и сколько
//! с них ушло. Карта связей показывает то же глазами постороннего наблюдателя: блокчейн
//! открыт, и по нему видно, какие адреса тратились вместе, то есть принадлежат одному
//! человеку. Новый адрес ни с чем не связан, пока его монеты не потратили вместе с другими.

use crate::chains::{Found, Net, Query};
use crate::electrum;
use bitcoin::{Transaction, Txid};
use electrum_client::ElectrumApi;
use keywarden_core::tr;
use keywarden_core::wallet_derive::parse_xpub;
use std::collections::{BTreeMap, HashMap};
use std::str::FromStr;

/// Адрес кошелька в его счёте: 0 приём или 1 сдача, и номер.
pub type Place = (u32, u32);

/// Одна транзакция с точки зрения кошелька.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub txid: String,
    /// высота блока; 0 и меньше: ещё не подтверждена
    pub height: i32,
    /// на сколько изменился баланс: плюс пришло, минус ушло (вместе с комиссией)
    pub delta: i64,
    /// с каких своих адресов транзакция тратит и на какие платит
    pub spent: Vec<Place>,
    pub received: Vec<Place>,
}

/// Собрать историю из транзакций кошелька. `scripts`: скрипт выхода -> свой адрес.
pub fn entries(txs: &[(Transaction, i32)], scripts: &HashMap<Vec<u8>, Place>) -> Vec<Entry> {
    let by_id: HashMap<Txid, &Transaction> =
        txs.iter().map(|(t, _)| (t.compute_txid(), t)).collect();
    let mut out: Vec<Entry> = txs
        .iter()
        .map(|(tx, height)| {
            let mut delta = 0i64;
            let mut received = vec![];
            for o in &tx.output {
                if let Some(place) = scripts.get(o.script_pubkey.as_bytes()) {
                    delta += o.value.to_sat() as i64;
                    received.push(*place);
                }
            }
            let mut spent = vec![];
            for i in &tx.input {
                // свой вход это выход одной из своих же транзакций: чужие нам не нужны
                let prev = by_id
                    .get(&i.previous_output.txid)
                    .and_then(|t| t.output.get(i.previous_output.vout as usize));
                if let Some((o, place)) =
                    prev.and_then(|o| scripts.get(o.script_pubkey.as_bytes()).map(|p| (o, p)))
                {
                    delta -= o.value.to_sat() as i64;
                    spent.push(*place);
                }
            }
            spent.sort_unstable();
            spent.dedup();
            received.sort_unstable();
            received.dedup();
            Entry {
                txid: tx.compute_txid().to_string(),
                height: *height,
                delta,
                spent,
                received,
            }
        })
        .collect();
    // новые сверху; неподтверждённые выше всех
    out.sort_by_key(|e| std::cmp::Reverse(if e.height <= 0 { i32::MAX } else { e.height }));
    out
}

/// Транзакции кошелька с сервера Electrum и история из них.
pub fn load(net: &dyn Net, q: &Query, found: &Found) -> Result<Vec<Entry>, String> {
    let key = parse_xpub(q.xpub.ok_or(tr!("неожиданный ответ Keywarden"))?)?;
    let mut scripts = HashMap::new();
    let mut heights: BTreeMap<String, i32> = BTreeMap::new();
    for a in &found.addresses {
        scripts.insert(
            key.script_pubkey(q.kind, a.chain, a.index)?,
            (a.chain, a.index),
        );
        for (txid, height) in &a.txs {
            heights.insert(txid.clone(), *height);
        }
    }
    if !electrum::is_electrum(q.server) {
        return explorer(net, q.server, found, &scripts);
    }
    if heights.is_empty() {
        return Ok(vec![]);
    }
    let ids: Vec<Txid> = heights
        .keys()
        .filter_map(|t| Txid::from_str(t).ok())
        .collect();
    let failed = |e: electrum_client::Error| {
        tracing::debug!("Electrum: {e}");
        tr!("сервер Electrum прервал обмен").to_string()
    };
    let txs = electrum::connect(net, q.server, 0)?
        .batch_transaction_get(ids.iter())
        .map_err(failed)?;
    let txs: Vec<(Transaction, i32)> = txs
        .into_iter()
        .map(|t| {
            let height = heights
                .get(&t.compute_txid().to_string())
                .copied()
                .unwrap_or(0);
            (t, height)
        })
        .collect();
    Ok(entries(&txs, &scripts))
}

/// То же у обозревателя Esplora: он не помнит транзакции при обходе адресов, поэтому
/// список спрашивается по каждому адресу с операциями (последние 25), а сами транзакции
/// по одной.
fn explorer(
    net: &dyn Net,
    server: &str,
    found: &Found,
    scripts: &HashMap<Vec<u8>, Place>,
) -> Result<Vec<Entry>, String> {
    let server = server.trim_end_matches('/');
    let bad = || tr!("сервер ответил не так, как ожидалось").to_string();
    let mut heights: BTreeMap<String, i32> = BTreeMap::new();
    for a in found.addresses.iter().filter(|a| a.used) {
        let url = format!("{server}/address/{}/txs", a.address);
        let list = crate::chains::get_json(net, &a.address, &url)?;
        for t in list.as_array().ok_or_else(bad)? {
            let height = t["status"]["block_height"].as_i64().unwrap_or(0) as i32;
            heights.insert(t["txid"].as_str().ok_or_else(bad)?.to_string(), height);
        }
    }
    // ponytail: транзакции спрашиваются по одной; у кошелька с сотнями операций это минуты.
    // Если станет мешать: сервер Electrum отдаёт их одним запросом.
    let mut txs = vec![];
    for (id, height) in &heights {
        let hex = crate::chains::get_text(net, id, &format!("{server}/tx/{id}/hex"))?;
        // транзакции особого вида (скрытые суммы Litecoin) не разбираются: в истории их нет
        let Ok(tx) = bitcoin::consensus::encode::deserialize_hex::<Transaction>(hex.trim()) else {
            tracing::debug!("транзакция {id} не разобрана");
            continue;
        };
        // чужая транзакция под видом своей исказила бы историю
        if tx.compute_txid().to_string() != *id {
            return Err(bad());
        }
        txs.push((tx, *height));
    }
    Ok(entries(&txs, scripts))
}

/// Событие, после которого наблюдатель знает, что адреса принадлежат одному человеку.
#[derive(Debug, Clone, PartialEq)]
pub struct Join {
    pub txid: String,
    pub height: i32,
    /// адреса, которые эта транзакция связала между собой
    pub places: Vec<Place>,
}

/// Что о кошельке видно со стороны.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Links {
    /// группы адресов, связанных между собой (в каждой не меньше двух)
    pub groups: Vec<Vec<Place>>,
    /// адреса с операциями, которые ни с чем не связаны
    pub alone: Vec<Place>,
    /// когда и чем связи появились, от старых к новым
    pub joins: Vec<Join>,
    /// адреса, принимавшие больше одного раза: все их поступления связаны между собой
    pub reused: Vec<(Place, usize)>,
}

/// Разобрать историю на связи. Правило то же, что у любого анализа блокчейна: адреса,
/// которые тратятся в одной транзакции, считаются общими; сдача связывает новый адрес со
/// старыми.
pub fn links(history: &[Entry]) -> Links {
    let mut parent: HashMap<Place, Place> = HashMap::new();
    fn root(parent: &mut HashMap<Place, Place>, p: Place) -> Place {
        let up = *parent.entry(p).or_insert(p);
        if up == p {
            return p;
        }
        let r = root(parent, up);
        parent.insert(p, r);
        r
    }
    let mut receipts: HashMap<Place, usize> = HashMap::new();
    let mut joins = vec![];
    // от старых к новым: связь появляется в тот момент, когда транзакция попала в сеть
    let mut order: Vec<&Entry> = history.iter().collect();
    order.sort_by_key(|e| if e.height <= 0 { i32::MAX } else { e.height });
    for e in order {
        for p in &e.received {
            root(&mut parent, *p);
            *receipts.entry(*p).or_default() += 1;
        }
        if e.spent.is_empty() {
            continue;
        }
        // вместе тратятся входы; сдача (свой адрес сдачи в выходах) уходит в ту же группу
        let mut together: Vec<Place> = e.spent.clone();
        together.extend(e.received.iter().filter(|p| p.0 == 1));
        let mut roots: Vec<Place> = together.iter().map(|p| root(&mut parent, *p)).collect();
        roots.sort_unstable();
        roots.dedup();
        if roots.len() > 1 {
            together.sort_unstable();
            together.dedup();
            joins.push(Join {
                txid: e.txid.clone(),
                height: e.height,
                places: together.clone(),
            });
        }
        for p in &together[1..] {
            let (a, b) = (root(&mut parent, together[0]), root(&mut parent, *p));
            parent.insert(b, a);
        }
    }
    let mut by_root: BTreeMap<Place, Vec<Place>> = BTreeMap::new();
    let places: Vec<Place> = parent.keys().copied().collect();
    for p in places {
        by_root.entry(root(&mut parent, p)).or_default().push(p);
    }
    let mut out = Links {
        joins,
        ..Default::default()
    };
    for (_, mut group) in by_root {
        group.sort_unstable();
        if group.len() > 1 {
            out.groups.push(group);
        } else {
            out.alone.push(group[0]);
        }
    }
    out.groups.sort_by_key(|g| std::cmp::Reverse(g.len()));
    out.reused = receipts.into_iter().filter(|(_, n)| *n > 1).collect();
    out.reused.sort_unstable();
    out
}

/// Одно событие графа: транзакция и дорожки адресов, которых она коснулась.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphRow {
    pub txid: String,
    pub height: i32,
    pub delta: i64,
    /// номера дорожек: куда пришло и откуда ушло
    pub received: Vec<usize>,
    pub spent: Vec<usize>,
    /// дорожки, которые эта транзакция показала наблюдателю вместе (траты и сдача)
    pub together: Vec<usize>,
}

/// Граф связей для рисования: дорожка на адрес, события сверху вниз от старых к новым.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Graph {
    /// адрес и номер его группы; `None`: ни с чем не связан
    pub lanes: Vec<(Place, Option<usize>)>,
    pub rows: Vec<GraphRow>,
}

/// Разложить историю по дорожкам. Адреса одной группы стоят рядом, одиночные в конце.
pub fn graph(history: &[Entry], links: &Links) -> Graph {
    let mut lanes: Vec<(Place, Option<usize>)> = vec![];
    for (i, group) in links.groups.iter().enumerate() {
        lanes.extend(group.iter().map(|p| (*p, Some(i))));
    }
    lanes.extend(links.alone.iter().map(|p| (*p, None)));
    let at: HashMap<Place, usize> = lanes.iter().enumerate().map(|(i, l)| (l.0, i)).collect();
    let pick = |places: &[Place]| -> Vec<usize> {
        let mut v: Vec<usize> = places.iter().filter_map(|p| at.get(p).copied()).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let mut order: Vec<&Entry> = history.iter().collect();
    order.sort_by_key(|e| if e.height <= 0 { i32::MAX } else { e.height });
    let rows = order
        .into_iter()
        .map(|e| {
            let mut shown: Vec<Place> = vec![];
            if !e.spent.is_empty() {
                shown.extend(&e.spent);
                shown.extend(e.received.iter().filter(|p| p.0 == 1));
            }
            GraphRow {
                txid: e.txid.clone(),
                height: e.height,
                delta: e.delta,
                received: pick(&e.received),
                spent: pick(&e.spent),
                together: pick(&shown),
            }
        })
        .collect();
    Graph { lanes, rows }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Links, entries, graph, links};
    use bitcoin::absolute::LockTime;
    use bitcoin::transaction::Version;
    use bitcoin::{Amount, OutPoint, ScriptBuf, Sequence, Transaction, TxIn, TxOut, Witness};
    use std::collections::HashMap;

    fn script(n: u8) -> ScriptBuf {
        ScriptBuf::from_bytes(vec![0x00, 0x14, n, n, n])
    }

    fn tx(inputs: &[(&Transaction, u32)], outputs: &[(u8, u64)]) -> Transaction {
        Transaction {
            version: Version::TWO,
            lock_time: LockTime::ZERO,
            input: inputs
                .iter()
                .map(|(prev, vout)| TxIn {
                    previous_output: OutPoint {
                        txid: prev.compute_txid(),
                        vout: *vout,
                    },
                    script_sig: ScriptBuf::new(),
                    sequence: Sequence::MAX,
                    witness: Witness::new(),
                })
                .collect(),
            output: outputs
                .iter()
                .map(|(n, value)| TxOut {
                    value: Amount::from_sat(*value),
                    script_pubkey: script(*n),
                })
                .collect(),
        }
    }

    /// Свои адреса: приём 0/0, 0/1, 0/2 и сдача 1/0. Скрипты 9 и 8 чужие.
    fn wallet() -> HashMap<Vec<u8>, (u32, u32)> {
        HashMap::from([
            (script(1).into_bytes(), (0, 0)),
            (script(2).into_bytes(), (0, 1)),
            (script(3).into_bytes(), (0, 2)),
            (script(4).into_bytes(), (1, 0)),
        ])
    }

    fn sample() -> Vec<Entry> {
        // чужая транзакция-источник нам не нужна: два поступления на разные адреса
        let outside = tx(&[], &[(9, 1)]);
        let in_a = tx(&[(&outside, 0)], &[(1, 50_000)]);
        let in_b = tx(&[(&outside, 0)], &[(2, 30_000)]);
        let in_c = tx(&[(&outside, 0)], &[(3, 70_000)]);
        // трата двух поступлений вместе: 60 000 чужому, 19 000 сдачи, 1 000 комиссии
        let spend = tx(&[(&in_a, 0), (&in_b, 0)], &[(8, 60_000), (4, 19_000)]);
        entries(
            &[(in_a, 100), (in_b, 101), (in_c, 102), (spend, 0)],
            &wallet(),
        )
    }

    #[test]
    fn history_counts_what_came_and_what_left() {
        let h = sample();
        // неподтверждённая трата сверху, дальше от новых к старым
        assert_eq!(h[0].height, 0);
        assert_eq!(h[0].delta, -61_000);
        assert_eq!(h[0].spent, [(0, 0), (0, 1)]);
        assert_eq!(h[0].received, [(1, 0)]);
        assert_eq!(
            h[1..]
                .iter()
                .map(|e| (e.height, e.delta))
                .collect::<Vec<_>>(),
            [(102, 70_000), (101, 30_000), (100, 50_000)]
        );
        assert_eq!(h.iter().map(|e| e.delta).sum::<i64>(), 89_000);
    }

    #[test]
    fn spending_together_links_addresses_and_fresh_ones_stay_alone() {
        let l = links(&sample());
        // два адреса приёма и адрес сдачи теперь одна группа
        assert_eq!(l.groups, [vec![(0, 0), (0, 1), (1, 0)]]);
        // третье поступление ни с чем не связано
        assert_eq!(l.alone, [(0, 2)]);
        assert_eq!(l.joins.len(), 1);
        assert_eq!(l.joins[0].places, [(0, 0), (0, 1), (1, 0)]);
        assert!(l.reused.is_empty());
    }

    #[test]
    fn graph_puts_a_group_side_by_side_and_draws_the_joining_transaction() {
        let h = sample();
        let g = graph(&h, &links(&h));
        // группа из трёх адресов рядом, одиночный в конце
        assert_eq!(
            g.lanes,
            [
                ((0, 0), Some(0)),
                ((0, 1), Some(0)),
                ((1, 0), Some(0)),
                ((0, 2), None)
            ]
        );
        // сверху вниз от старых к новым: три поступления и трата, связавшая дорожки 0, 1 и 2
        assert_eq!(
            g.rows
                .iter()
                .map(|r| r.received.clone())
                .collect::<Vec<_>>(),
            [vec![0], vec![1], vec![3], vec![2]]
        );
        assert!(g.rows[..3].iter().all(|r| r.together.is_empty()));
        assert_eq!(g.rows[3].spent, [0, 1]);
        assert_eq!(g.rows[3].together, [0, 1, 2]);
    }

    #[test]
    fn reuse_is_reported_and_an_empty_history_has_no_links() {
        let outside = tx(&[], &[(9, 1)]);
        let first = tx(&[(&outside, 0)], &[(1, 10)]);
        let second = tx(&[(&first, 5)], &[(1, 20)]);
        let h = entries(&[(first, 5), (second, 6)], &wallet());
        assert_eq!(links(&h).reused, [((0, 0), 2)]);
        assert_eq!(links(&[]), Links::default());
    }
}
