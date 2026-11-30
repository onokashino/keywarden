//! История операций Bitcoin, Litecoin и Dogecoin и карта связей между адресами кошелька.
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
    /// куда ушли монеты при трате: скрипты чужих выходов и суммы (у поступления пусто)
    pub outs: Vec<(Vec<u8>, u64)>,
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
            // получатели видны только у своей траты: у поступления чужие выходы это сдача
            // отправителя и другие его платежи, к кошельку они не относятся
            let outs = if spent.is_empty() {
                vec![]
            } else {
                tx.output
                    .iter()
                    .filter(|o| !scripts.contains_key(o.script_pubkey.as_bytes()))
                    .map(|o| (o.script_pubkey.to_bytes(), o.value.to_sat()))
                    .collect()
            };
            Entry {
                txid: tx.compute_txid().to_string(),
                height: *height,
                delta,
                spent,
                received,
                outs,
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
    if crate::btc::is_blockcypher(server) {
        // один запрос на адрес: последние 50 транзакций сразу целиком
        let mut txs: BTreeMap<String, (Transaction, i32)> = BTreeMap::new();
        for a in found.addresses.iter().filter(|a| a.used) {
            let url = format!("{server}/addrs/{}/full?limit=50&includeHex=true", a.address);
            let reply = crate::chains::get_json(net, &a.address, &url)?;
            for t in reply["txs"].as_array().ok_or_else(bad)? {
                let (id, hex) = (t["hash"].as_str(), t["hex"].as_str());
                let (Some(id), Some(hex)) = (id, hex) else {
                    return Err(bad());
                };
                let tx = bitcoin::consensus::encode::deserialize_hex::<Transaction>(hex)
                    .map_err(|_| bad())?;
                if tx.compute_txid().to_string() != id {
                    return Err(bad());
                }
                let height = t["block_height"].as_i64().unwrap_or(0).max(0) as i32;
                txs.insert(id.to_string(), (tx, height));
            }
        }
        let txs: Vec<_> = txs.into_values().collect();
        return Ok(entries(&txs, scripts));
    }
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

/// Узел графа потока монет.
#[derive(Debug, Clone, PartialEq)]
pub enum NodeKind {
    /// свой адрес; `funded`: на него приходило извне (а не только сдача)
    Address { place: Place, funded: bool },
    /// трата; `inputs`: со скольких своих адресов она взяла монеты
    Spend {
        txid: String,
        height: i32,
        inputs: usize,
    },
    /// куда ушло: скрипт получателя и сумма; `more`: сколько ещё получателей свёрнуто сюда
    Out {
        script: Vec<u8>,
        units: u64,
        more: usize,
    },
}

/// Узел и его клетка на холсте: столбец слева направо по ходу денег, строка сверху вниз.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub kind: NodeKind,
    pub col: usize,
    pub row: usize,
}

/// Граф потока: адрес -> трата -> получатель или сдача (новый узел адреса) -> следующая трата.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Flow {
    pub nodes: Vec<Node>,
    /// связи: из какого узла в какой
    pub edges: Vec<(usize, usize)>,
}

/// Разложить траты кошелька в граф. Деньги текут слева направо, поэтому вернувшийся остаток
/// это новый узел того же адреса правее траты, а не стрелка назад.
pub fn flow(history: &[Entry]) -> Flow {
    const OUTS: usize = 3;
    let mut f = Flow::default();
    let mut free: Vec<usize> = vec![];
    // последний узел каждого адреса: с него пойдёт следующая трата
    let mut at: HashMap<Place, usize> = HashMap::new();
    let funded: std::collections::HashSet<Place> = history
        .iter()
        .filter(|e| e.spent.is_empty())
        .flat_map(|e| e.received.iter().copied())
        .collect();
    let mut add = |f: &mut Flow, kind: NodeKind, col: usize, least: usize| {
        if free.len() <= col {
            free.resize(col + 1, 0);
        }
        let row = free[col].max(least);
        free[col] = row + 1;
        f.nodes.push(Node { kind, col, row });
        f.nodes.len() - 1
    };
    let mut spends: Vec<&Entry> = history.iter().filter(|e| !e.spent.is_empty()).collect();
    spends.sort_by_key(|e| if e.height <= 0 { i32::MAX } else { e.height });
    for e in spends {
        let inputs: Vec<usize> = e
            .spent
            .iter()
            .map(|p| match at.get(p) {
                Some(i) => *i,
                None => {
                    let kind = NodeKind::Address {
                        place: *p,
                        funded: funded.contains(p),
                    };
                    let i = add(&mut f, kind, 0, 0);
                    at.insert(*p, i);
                    i
                }
            })
            .collect();
        let col = inputs.iter().map(|i| f.nodes[*i].col).max().unwrap_or(0) + 1;
        let top = inputs.iter().map(|i| f.nodes[*i].row).min().unwrap_or(0);
        let spend = add(
            &mut f,
            NodeKind::Spend {
                txid: e.txid.clone(),
                height: e.height,
                inputs: e.spent.len(),
            },
            col,
            top,
        );
        f.edges.extend(inputs.iter().map(|i| (*i, spend)));
        let row = f.nodes[spend].row;
        // остаток, вернувшийся на свой адрес: новый узел, цепочка идёт дальше с него
        for p in &e.received {
            let kind = NodeKind::Address {
                place: *p,
                funded: false,
            };
            let i = add(&mut f, kind, col + 1, row);
            at.insert(*p, i);
            f.edges.push((spend, i));
        }
        // получатели: самые крупные, остальные одним узлом
        let mut outs = e.outs.clone();
        outs.sort_by_key(|o| std::cmp::Reverse(o.1));
        let rest = outs.split_off(outs.len().min(OUTS));
        for (n, (script, units)) in outs.into_iter().enumerate() {
            let more = if n + 1 == OUTS { rest.len() } else { 0 };
            let units = units
                + if more > 0 {
                    rest.iter().map(|o| o.1).sum()
                } else {
                    0
                };
            let kind = NodeKind::Out {
                script,
                units,
                more,
            };
            let i = add(&mut f, kind, col + 1, row);
            f.edges.push((spend, i));
        }
    }
    f
}

#[cfg(test)]
mod tests {
    use super::{Entry, Links, NodeKind, entries, flow, links};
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
        // получатель траты виден, у поступлений получателей нет
        assert_eq!(h[0].outs, [(script(8).to_bytes(), 60_000)]);
        assert!(h[1..].iter().all(|e| e.outs.is_empty()));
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
    fn flow_runs_left_to_right_from_addresses_through_the_spend() {
        let f = flow(&sample());
        // два адреса слева, трата правее, получатель и сдача ещё правее
        let cols: Vec<usize> = f.nodes.iter().map(|n| n.col).collect();
        assert_eq!(cols, [0, 0, 1, 2, 2]);
        assert!(matches!(f.nodes[2].kind, NodeKind::Spend { inputs: 2, .. }));
        assert!(matches!(
            f.nodes[3].kind,
            NodeKind::Address {
                place: (1, 0),
                funded: false
            }
        ));
        assert!(matches!(
            f.nodes[4].kind,
            NodeKind::Out {
                units: 60_000,
                more: 0,
                ..
            }
        ));
        assert_eq!(f.edges, [(0, 2), (1, 2), (2, 3), (2, 4)]);
        // в одном столбце узлы не накладываются
        assert_ne!(f.nodes[0].row, f.nodes[1].row);
        assert_ne!(f.nodes[3].row, f.nodes[4].row);
        // без трат графа нет
        assert_eq!(flow(&sample()[1..]).nodes.len(), 0);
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
