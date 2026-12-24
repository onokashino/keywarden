//! Разрешения тратить токены: список для окна, свои контракты для проверки и отзыв.

use super::*;
use crate::approvals;
use keywarden_core::dex::Approval;
use keywarden_core::{evm, tron};

/// Сети, где у токенов бывают разрешения.
fn has_approvals(coin: Coin) -> bool {
    matches!(coin, Coin::Eth | Coin::Bnb | Coin::Tron)
}

/// Адрес контракта сети без служебного байта TRON.
fn contract_of(coin: Coin, text: &str) -> Result<[u8; 20], String> {
    match coin {
        Coin::Tron => {
            let full = tron::parse_address(text.trim())?;
            Ok(full[1..].try_into().expect("20 байт"))
        }
        _ => evm::parse_address(text.trim()),
    }
}

fn contract_text(coin: Coin, a: &[u8; 20]) -> String {
    match coin {
        Coin::Tron => {
            let mut full = [0x41; 21];
            full[1..].copy_from_slice(a);
            tron::address_text(&full)
        }
        _ => evm::address_text(a),
    }
}

/// Токены сети, известные и добавленные: обозначение, знаки после запятой, контракт.
fn tokens_of(coin: Coin, config: &Config) -> Vec<(String, u32, String)> {
    let test = config.testnet;
    let saved = config
        .tokens
        .get(&chains::server_key(coin, test))
        .cloned()
        .unwrap_or_default();
    match coin {
        Coin::Tron => tokens::tron_list(test, &saved)
            .into_iter()
            .map(|t| (t.symbol.to_string(), t.decimals, t.contract.to_string()))
            .collect(),
        _ => tokens::evm_list(evm::chain_id(coin == Coin::Bnb, test), &saved)
            .into_iter()
            .map(|t| (t.symbol.to_string(), t.decimals, t.contract.to_string()))
            .collect(),
    }
}

/// Контракты, разрешения которым проверяются: роутеры обмена сети и вписанные человеком.
/// Имя для окна (у вписанных пусто) и адрес.
fn spenders(coin: Coin, config: &Config) -> Vec<(String, [u8; 20])> {
    use keywarden_core::dex::{ROUTERS, V3S};
    let mut list: Vec<(String, [u8; 20])> = match coin {
        Coin::Eth | Coin::Bnb => {
            let chain = evm::chain_id(coin == Coin::Bnb, config.testnet);
            ROUTERS
                .iter()
                .filter(|r| r.chain == chain)
                .chain(V3S.iter().map(|v| &v.router).filter(|r| r.chain == chain))
                .map(|r| (r.name.to_string(), r.address))
                .collect()
        }
        Coin::Tron if !config.testnet => [keywarden_core::sun::V2, keywarden_core::sun::V3]
            .iter()
            .map(|r| (r.name.to_string(), r.address))
            .collect(),
        _ => vec![],
    };
    let own = config
        .spenders
        .get(&chains::server_key(coin, config.testnet))
        .into_iter()
        .flatten();
    for text in own {
        if let Ok(a) = contract_of(coin, text)
            && !list.iter().any(|(_, b)| *b == a)
        {
            list.push((String::new(), a));
        }
    }
    list
}

impl Service {
    /// Разрешения адреса номер `index`: каждый токен против каждого контракта из
    /// `spenders`. Нулевые не показываются.
    pub(super) fn approvals(&self, coin: Coin, index: u32) -> Result<Value, String> {
        if !has_approvals(coin) {
            return Err(tr!("в этой сети у токенов нет разрешений").to_string());
        }
        let (_, config, scan) = self.evm_context(coin)?;
        let from = scan
            .found
            .addresses
            .iter()
            .find(|a| a.index == index)
            .or(scan.found.addresses.first())
            .map(|a| a.address.clone())
            .ok_or_else(|| tr!("сначала дождитесь баланса сети").to_string())?;
        let (net, server) = (&*self.0.tor, &scan.server);
        let spenders = spenders(coin, &config);
        let mut items = vec![];
        let mut failed = 0;
        for (symbol, decimals, contract) in tokens_of(coin, &config) {
            let Ok(token) = contract_of(coin, &contract) else {
                continue;
            };
            for (name, spender) in &spenders {
                let found = if coin == Coin::Tron {
                    crate::sun::allowance(net, server, &from, &token, spender)
                } else {
                    approvals::evm_allowance(net, server, &from, &token, spender)
                };
                match found {
                    Ok(Some(0)) => {}
                    Ok(amount) => items.push(json!({
                        "symbol": symbol,
                        "token": contract,
                        "spender": contract_text(coin, spender),
                        "name": name,
                        "unlimited": amount.is_none(),
                        "amount": amount.map_or_else(
                            || tr!("без предела").to_string(),
                            |n| format!("{} {symbol}", evm::units_text(n, decimals)),
                        ),
                    })),
                    Err(e) => {
                        failed += 1;
                        tracing::debug!("разрешение не спрошено: {e}");
                    }
                }
            }
        }
        let own = config
            .spenders
            .get(&chains::server_key(coin, config.testnet))
            .cloned()
            .unwrap_or_default();
        Ok(json!({"from": from, "items": items, "failed": failed, "own": own}))
    }

    /// Запомнить или забыть контракт, разрешения которому проверять.
    pub(super) fn watch_spender(&self, coin: Coin, text: &str, on: bool) -> Result<Value, String> {
        let address = contract_text(coin, &contract_of(coin, text)?);
        let mut state = self.state();
        let key = chains::server_key(coin, state.config.testnet);
        let list = state.config.spenders.entry(key).or_default();
        list.retain(|a| *a != address);
        if on {
            list.push(address);
        }
        state.config.save();
        Ok(json!({"ok": true}))
    }

    /// Отозвать разрешение: `approve(контракт, 0)` от адреса номер `index`. Подписывает и
    /// показывает Keywarden; отзыв только убавляет права, поэтому годится любой контракт.
    pub(super) fn revoke(
        &self,
        coin: Coin,
        index: u32,
        token: &str,
        spender: &str,
    ) -> Result<Value, String> {
        let token = contract_of(coin, token)?;
        let data = Approval {
            spender: contract_of(coin, spender)?,
            amount: 0,
        }
        .data();
        match coin {
            Coin::Tron => {
                self.acct_prepare(coin, index)?;
                let from = self.acct_ready(coin)?.from;
                self.tron_call(coin, &from, &token, 0, &data)
            }
            Coin::Eth | Coin::Bnb => {
                self.evm_prepare(coin, index)?;
                let (_, config, scan) = self.evm_context(coin)?;
                let from = self.evm_ready(coin)?.from;
                self.stage(coin, tr!("Собираю отзыв разрешения").to_string());
                let tx = evm::Tx {
                    nonce: 0,
                    gas_price: 0,
                    gas: 0,
                    to: token,
                    value: 0,
                    data,
                    chain_id: evm::chain_id(coin == Coin::Bnb, config.testnet),
                };
                let tx = crate::dex::finish(&*self.0.tor, &scan.server, &from, tx)?;
                self.evm_sign(coin, &tx)
            }
            _ => Err(tr!("в этой сети у токенов нет разрешений").to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routers_and_own_contracts_are_checked_once() {
        let mut config = Config::default();
        let uni = keywarden_core::dex::ROUTERS[0].address;
        config.spenders.insert(
            chains::server_key(Coin::Eth, false),
            vec![
                evm::address_text(&uni),
                "0x1111111111111111111111111111111111111111".into(),
                "не адрес".into(),
            ],
        );
        let list = spenders(Coin::Eth, &config);
        // роутер, вписанный ещё раз, не дублируется; мусор пропускается
        assert_eq!(list.iter().filter(|(_, a)| *a == uni).count(), 1);
        assert!(
            list.iter()
                .any(|(name, a)| name.is_empty() && *a == [0x11; 20])
        );
        assert!(list.iter().all(|(_, a)| *a != [0; 20]));
        // в тестовой сети TRON роутеров нет
        let test = Config {
            testnet: true,
            ..Config::default()
        };
        assert!(spenders(Coin::Tron, &test).is_empty());
        assert!(!spenders(Coin::Tron, &Config::default()).is_empty());
    }
}
