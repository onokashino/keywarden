//! Что о кошельке видно со стороны: какие адреса блокчейн связал между собой и граф
//! потока монет. Здесь же выгрузка истории в CSV.

use super::*;
use crate::history::{Entry, Flow, Links, NodeKind, Place};
use keywarden_core::wallet_derive;

fn place(p: &Place) -> String {
    format!("{}/{}", p.0, p.1)
}

fn when_block(height: i32) -> String {
    if height > 0 {
        tr!("блок {n}", n = height).to_string()
    } else {
        tr!("ждёт подтверждения").to_string()
    }
}

/// Адрес коротко: начало и конец.
fn short(text: &str) -> String {
    match text.char_indices().nth_back(5) {
        Some((tail, _)) if text.len() > 16 => format!("{}…{}", &text[..8], &text[tail..]),
        _ => text.to_string(),
    }
}

/// Как назвать узлы графа: метка своего адреса и имя получателя (второе значение: это
/// другой свой кошелёк).
struct Names<'a> {
    label: &'a dyn Fn(&Place) -> Option<String>,
    who: &'a dyn Fn(&[u8]) -> (String, bool),
    amount: &'a dyn Fn(u64) -> String,
}

fn links_json(links: &Links, flow: &Flow, names: &Names) -> Value {
    // у адреса с меткой на плашке метка, иначе его место в счёте (0 приём, 1 сдача / номер)
    let name = |p: &Place| (names.label)(p).unwrap_or_else(|| place(p));
    let group = |p: &Place| links.groups.iter().position(|g| g.contains(p));
    let nodes: Vec<Value> = flow
        .nodes
        .iter()
        .map(|node| {
            let body = match &node.kind {
                NodeKind::Address { place, funded } => json!({
                    "kind": "address",
                    "title": name(place),
                    "side": if *funded {
                        tr!("извне").to_string()
                    } else if place.0 == 1 {
                        tr!("сдача").to_string()
                    } else {
                        tr!("остаток").to_string()
                    },
                    "group": group(place),
                }),
                // у связавшей траты место занято пометкой: номер транзакции не пишем
                NodeKind::Spend {
                    txid,
                    height,
                    inputs,
                } => json!({
                    "kind": "spend",
                    "title": if *inputs > 1 {
                        when_block(*height)
                    } else {
                        format!("{} · {}", when_block(*height), short(txid))
                    },
                    "side": if *inputs > 1 {
                        tr!("связала {n}", n = inputs).to_string()
                    } else {
                        String::new()
                    },
                    "warn": *inputs > 1,
                    "txid": txid,
                }),
                NodeKind::Out {
                    script,
                    units,
                    more,
                } => {
                    let (who, own) = (names.who)(script);
                    json!({
                        "kind": "out",
                        "title": if *more > 0 {
                            tr!("{who} и ещё {n}", who = who, n = more).to_string()
                        } else {
                            who
                        },
                        "side": (names.amount)(*units),
                        "own": own,
                    })
                }
            };
            let mut body = body;
            body["col"] = json!(node.col);
            body["row"] = json!(node.row);
            body
        })
        .collect();
    // связь красится по трате: жёлтая у той, что связала адреса
    let edges: Vec<Value> = flow
        .edges
        .iter()
        .map(|(a, b)| {
            let warn = [a, b].into_iter().any(
                |i| matches!(flow.nodes[*i].kind, NodeKind::Spend { inputs, .. } if inputs > 1),
            );
            json!({"from": a, "to": b, "warn": warn})
        })
        .collect();
    json!({
        "alone": links.alone.iter().map(name).collect::<Vec<_>>(),
        "groups": links.groups.len(),
        "largest": links.groups.first().map_or(0, Vec::len),
        "reused": links
            .reused
            .iter()
            .map(|(at, times)| json!({"place": name(at), "times": times}))
            .collect::<Vec<_>>(),
        "nodes": nodes,
        "edges": edges,
        "cols": flow.nodes.iter().map(|n| n.col + 1).max().unwrap_or(0),
        "rows": flow.nodes.iter().map(|n| n.row + 1).max().unwrap_or(0),
    })
}

/// Таблица в CSV: поля с запятой, кавычкой или переводом строки берутся в кавычки. Поле,
/// которое таблицы приняли бы за формулу, получает апостроф впереди: в историю попадают
/// чужие данные (названия токенов), и формуле в них не место.
fn csv(head: &[&str], rows: &[Vec<String>]) -> String {
    let cell = |text: &str| {
        // минус впереди у числа это сумма расхода, у всего остального возможная формула
        let formula = text.starts_with(['=', '+', '@'])
            || text.starts_with('-') && text.parse::<f64>().is_err();
        let text = if formula {
            format!("'{text}")
        } else {
            text.to_string()
        };
        if text.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", text.replace('"', "\"\""))
        } else {
            text
        }
    };
    let mut out = head.join(",");
    out.push('\n');
    for row in rows {
        let cells: Vec<String> = row.iter().map(|c| cell(c)).collect();
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    out
}

fn move_rows(moves: &[activity::Move]) -> Vec<Vec<String>> {
    moves
        .iter()
        .map(|m| {
            let date = chrono::DateTime::from_timestamp(m.time, 0)
                .filter(|_| m.time > 0)
                .map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
                .unwrap_or_default();
            let amount = activity::amount(m.delta.unsigned_abs(), m.decimals, "");
            vec![
                date,
                m.txid.clone(),
                m.asset.clone(),
                format!("{}{}", if m.delta < 0 { "-" } else { "" }, amount.trim()),
                m.peer.clone(),
                if m.failed { "failed" } else { "ok" }.to_string(),
            ]
        })
        .collect()
}

fn entry_rows(entries: &[Entry], coin: Coin, test: bool) -> Vec<Vec<String>> {
    entries
        .iter()
        .map(|e| {
            let amount = chains::amount(e.delta.unsigned_abs().into(), coin, test);
            let (number, asset) = amount.split_once(' ').unwrap_or((&amount, ""));
            vec![
                if e.height > 0 {
                    e.height.to_string()
                } else {
                    String::new()
                },
                e.txid.clone(),
                asset.to_string(),
                format!("{}{number}", if e.delta < 0 { "-" } else { "" }),
                String::new(),
                if e.height > 0 { "ok" } else { "pending" }.to_string(),
            ]
        })
        .collect()
}

impl Service {
    /// Адреса других своих кошельков в этой сети: по ним граф узнаёт перевод самому себе.
    /// Берутся первые адреса счёта каждого кошелька, без запросов в сеть.
    fn elsewhere(&self, coin: Coin, config: &Config, wallet: &str) -> HashMap<String, String> {
        let test = config.testnet;
        let mut found = HashMap::new();
        let Ok(list) = self.wallets() else {
            return found;
        };
        for other in list["wallets"].as_array().into_iter().flatten() {
            let (Some(id), Some(title)) = (other["id"].as_str(), other["title"].as_str()) else {
                continue;
            };
            if id == wallet {
                continue;
            }
            let prefs = config.coin(id, coin.id());
            let kind = chains::script(coin, &prefs.script);
            let request = Request::WalletAccount {
                id: id.into(),
                coin: coin.id().into(),
                network: if test { "testnet" } else { "bitcoin" }.into(),
                script: chains::script_id(kind).into(),
                account: prefs.account,
            };
            let Ok(Response::WalletAccount {
                xpub: Some(xpub), ..
            }) = (self.0.daemon)(&request)
            else {
                continue;
            };
            let Ok(key) = wallet_derive::parse_xpub(&xpub) else {
                continue;
            };
            // ponytail: первые 40 адресов приёма и 20 сдачи; перевод на более дальний адрес
            // своего кошелька граф покажет как чужой. Если станет мешать: брать адреса из
            // обхода сети того кошелька.
            for (chain, count) in [(0u32, 40u32), (1, 20)] {
                for index in 0..count {
                    if let Ok(address) = key.address_on(coin, kind, chain, index, test) {
                        found.insert(address, title.to_string());
                    }
                }
            }
        }
        found
    }

    /// Связи адресов и граф потока монет по уже загруженной истории сети.
    pub(super) fn links(&self, coin: Coin) -> Result<Value, String> {
        let (wallet, config, scan) = self.evm_context(coin)?;
        let test = config.testnet;
        let (entries, labels, contacts) = {
            let state = self.state();
            (
                state.history.get(&coin).cloned(),
                state.labels.clone(),
                self.contacts(coin, "")["contacts"].clone(),
            )
        };
        let entries = entries.ok_or_else(|| tr!("сначала откройте операции сети").to_string())?;
        let elsewhere = self.elsewhere(coin, &config, &wallet);
        let net = label_net(coin, test);
        let label = |p: &Place| {
            let address = scan
                .found
                .addresses
                .iter()
                .find(|a| (a.chain, a.index) == *p)?;
            labels.get(&(net.clone(), address.address.clone())).cloned()
        };
        // кому ушли монеты, человеческими словами: свой кошелёк, адресат или адрес коротко
        let who = |script: &[u8]| {
            let Some(address) = wallet_derive::script_address(coin, test, script) else {
                return (tr!("нестандартный выход").to_string(), false);
            };
            if let Some(title) = elsewhere.get(&address) {
                return (tr!("кошелёк «{title}»", title = title).to_string(), true);
            }
            let known = contacts
                .as_array()
                .into_iter()
                .flatten()
                .find(|c| c["address"] == address.as_str())
                .and_then(|c| c["name"].as_str());
            (known.map_or_else(|| short(&address), String::from), false)
        };
        let amount = |units: u64| chains::amount(u128::from(units), coin, test);
        Ok(links_json(
            &history::links(&entries),
            &history::flow(&entries),
            &Names {
                label: &label,
                who: &who,
                amount: &amount,
            },
        ))
    }

    /// Записать историю сети в CSV в папку загрузок. Файл открывается таблицами.
    pub(super) fn export_csv(&self, coin: Coin) -> Result<Value, String> {
        let (rows, test) = {
            let state = self.state();
            let test = state.config.testnet;
            let rows = match (state.moves.get(&coin), state.history.get(&coin)) {
                (Some(moves), _) => move_rows(moves),
                (None, Some(entries)) => entry_rows(entries, coin, test),
                (None, None) => vec![],
            };
            (rows, test)
        };
        if rows.is_empty() {
            return Err(tr!("Сохранять нечего: история пуста").to_string());
        }
        // у сетей с обходом адресов сервер сообщает блок, а не время
        let first = if chains::many_addresses(coin) {
            "block"
        } else {
            "date_utc"
        };
        let head = [
            first,
            "transaction",
            "asset",
            "amount",
            "counterparty",
            "status",
        ];
        let text = csv(&head, &rows);
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(std::env::temp_dir);
        let name = format!(
            "keywarden-{}{}-{}.csv",
            coin.id(),
            if test { "-testnet" } else { "" },
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        let path = dir.join(name);
        // история это учёт без секретов, но чужим пользователям компьютера её видеть незачем
        keywarden_core::vault::write_private(&path, text.as_bytes())
            .map_err(|e| tr!("Файл не записан: {e}", e = e).to_string())?;
        let shown = path.to_string_lossy().to_string();
        let shown = match dirs::home_dir() {
            Some(home) => shown.replacen(&*home.to_string_lossy(), "~", 1),
            None => shown,
        };
        Ok(json!({"path": shown}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(txid: &str, height: i32, delta: i64, spent: &[Place], received: &[Place]) -> Entry {
        Entry {
            txid: txid.into(),
            height,
            delta,
            spent: spent.to_vec(),
            received: received.to_vec(),
            outs: if spent.is_empty() {
                vec![]
            } else {
                vec![(vec![0x51], 700)]
            },
        }
    }

    #[test]
    fn csv_quotes_what_needs_it_and_defuses_formulas() {
        let rows = vec![vec![
            "2026-01-02".to_string(),
            "ab,cd".to_string(),
            "=SUM(A1)".to_string(),
            "-0.5".to_string(),
        ]];
        let text = csv(&["date", "tx", "asset", "amount"], &rows);
        assert_eq!(
            text,
            "date,tx,asset,amount\n2026-01-02,\"ab,cd\",'=SUM(A1),-0.5\n"
        );
        assert_eq!(csv(&["a"], &[vec!["-2+3".to_string()]]), "a\n'-2+3\n");
    }

    #[test]
    fn history_rows_keep_the_sign_and_the_block() {
        let rows = entry_rows(
            &[
                entry("aa", 800_000, -150_000, &[(0, 0)], &[]),
                entry("bb", 0, 5_000, &[], &[(0, 1)]),
            ],
            Coin::Btc,
            false,
        );
        assert_eq!(rows[0][0], "800000");
        assert_eq!(
            (rows[0][2].as_str(), rows[0][3].as_str()),
            ("BTC", "-0.0015")
        );
        assert_eq!((rows[1][0].as_str(), rows[1][5].as_str()), ("", "pending"));
    }

    #[test]
    fn graph_names_labels_and_marks_the_joining_spend() {
        // два поступления на разные адреса и одна трата, взявшая монеты с обоих
        let history = [
            entry("in1", 10, 1_000, &[], &[(0, 0)]),
            entry("in2", 11, 2_000, &[], &[(0, 1)]),
            entry("out", 12, -3_000, &[(0, 0), (0, 1)], &[]),
        ];
        let label = |p: &Place| (*p == (0, 0)).then(|| "зарплата".to_string());
        let who = |_: &[u8]| ("Биржа".to_string(), false);
        let amount = |units: u64| format!("{units} сат");
        let body = links_json(
            &history::links(&history),
            &history::flow(&history),
            &Names {
                label: &label,
                who: &who,
                amount: &amount,
            },
        );
        assert_eq!(
            (body["groups"].clone(), body["largest"].clone()),
            (json!(1), json!(2))
        );
        let nodes = body["nodes"].as_array().unwrap();
        let titles: Vec<&str> = nodes.iter().filter_map(|n| n["title"].as_str()).collect();
        assert!(titles.contains(&"зарплата") && titles.contains(&"0/1"));
        let spend = nodes.iter().find(|n| n["kind"] == "spend").unwrap();
        assert_eq!(spend["warn"], true);
        let out = nodes.iter().find(|n| n["kind"] == "out").unwrap();
        assert_eq!(
            (out["title"].clone(), out["side"].clone()),
            (json!("Биржа"), json!("700 сат"))
        );
        // обе связи с этой тратой жёлтые
        assert!(
            body["edges"]
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e["warn"] == true)
        );
        assert_eq!(
            short("bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"),
            "bc1qcr8t…306fyu"
        );
    }
}
