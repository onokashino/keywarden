//! Подпись транзакций Ethereum и BNB Smart Chain для приложения-кошелька.
//!
//! Как и с Bitcoin, кошельку здесь не верят: транзакция разбирается заново, и человек видит
//! в окне подтверждения то, что будет подписано. Вызов контракта, который нельзя показать
//! понятно (всё, кроме перевода токена), не подписывается совсем.

use crate::confirm::{Decision, Prompt};
use crate::state::{Daemon, Reply};
use keywarden_core::evm::{self, Tx};
use keywarden_core::ipc::{ErrorCode, Response};
use keywarden_core::tr;
use keywarden_core::wallet_derive::{self, Coin, Script};

fn invalid(message: impl Into<String>) -> Response {
    Response::error(ErrorCode::Invalid, message)
}

/// Название монеты сети: в тестовой сети с приставкой «t».
fn unit(bnb: bool, test: bool) -> String {
    format!(
        "{}{}",
        if test { "t" } else { "" },
        if bnb { "BNB" } else { "ETH" }
    )
}

/// Что делает транзакция, словами для окна подтверждения. Ошибка: такое не подписывается.
pub fn describe(tx: &Tx, bnb: bool, test: bool, from: &[u8; 20]) -> Result<String, String> {
    let unit = unit(bnb, test);
    if tx.chain_id != evm::chain_id(bnb, test) {
        return Err(tr!("транзакция для другой сети").into());
    }
    let fee = tx
        .max_fee()
        .ok_or(tr!("комиссия в транзакции больше, чем бывает"))?;
    let mut lines = vec![];
    let mut spend = tx.value.checked_add(fee);
    match tx.token_transfer() {
        _ if tx.data.is_empty() => lines.push(tr!(
            "{amount} на {to}",
            amount = format!("{} {unit}", evm::units_text(tx.value, 18)),
            to = evm::address_text(&tx.to)
        )),
        // перевод токена вместе с монетой сети это не обычный перевод: не подписываем
        Some(_) if tx.value != 0 => {
            return Err(tr!("перевод токена не должен нести монету сети").into());
        }
        Some(t) => {
            lines.push(match evm::token_by_contract(tx.chain_id, &tx.to) {
                Some(token) => tr!(
                    "{amount} на {to}",
                    amount = format!(
                        "{} {}",
                        evm::units_text(t.amount, token.decimals),
                        token.symbol
                    ),
                    to = evm::address_text(&t.to)
                ),
                None => tr!(
                    "Токен по контракту {contract}: {amount} минимальных единиц на {to}",
                    contract = evm::address_text(&tx.to),
                    amount = t.amount,
                    to = evm::address_text(&t.to)
                ),
            });
            spend = Some(fee);
        }
        None => {
            return Err(tr!(
                "вызовы контрактов не подписываются: показать, что они делают, нельзя"
            )
            .into());
        }
    }
    lines.push(tr!("С адреса {from}", from = evm::address_text(from)));
    lines.push(tr!(
        "Комиссия сети до {fee}",
        fee = format!("{} {unit}", evm::units_text(fee, 18))
    ));
    if tx.data.is_empty() {
        let spend = spend.ok_or(tr!("сумма в транзакции больше, чем бывает"))?;
        lines.push(tr!(
            "Всего спишется до {spend}",
            spend = format!("{} {unit}", evm::units_text(spend, 18))
        ));
    }
    Ok(lines.join("\n"))
}

impl Daemon {
    pub(crate) async fn evm_sign(
        &self,
        id: String,
        coin: String,
        test: bool,
        account: u32,
        index: u32,
        tx: String,
    ) -> Reply<Response> {
        let bnb = match coin.as_str() {
            "eth" => false,
            "bnb" => true,
            _ => return Err(invalid(tr!("отправка в этой сети пока не поддерживается"))),
        };
        let payload = data_encoding::HEXLOWER_PERMISSIVE
            .decode(tx.trim().trim_start_matches("0x").as_bytes())
            .map_err(|_| invalid(tr!("транзакция не разобрана")))?;
        let tx = Tx::parse(&payload).map_err(invalid)?;
        let path = wallet_derive::default_path(Coin::Eth, Script::Legacy, account, index);
        // ключ живёт внутри этой функции и затирается сам
        let key = |s: &crate::wallet_sign::Secrets| s.key(&path, false).map_err(invalid);
        let (seed, title) = self.wallet_secrets(&id, Coin::Eth)?;
        let from = evm::address_of(&*key(&seed)?).map_err(invalid)?;
        drop(seed);
        let text = describe(&tx, bnb, test, &from).map_err(invalid)?;
        // перевод не слабее показа сид-фразы: тоже за PIN или мастер-паролем
        if self.config().wallet_spend_auth {
            self.require_elevation()?;
        }
        let network = match (bnb, test) {
            (false, false) => "Ethereum",
            (false, true) => "Sepolia",
            (true, false) => "BNB Chain",
            (true, true) => "BSC Testnet",
        };
        let prompt = Prompt {
            title: tr!(
                "Отправка {coin} с кошелька «{title}»",
                coin = network,
                title = title
            ),
            text,
            allow_always: false,
            always_minutes: None,
        };
        let command = self.config().confirm_command;
        let decision =
            tokio::task::spawn_blocking(move || crate::confirm::ask(command.as_deref(), &prompt))
                .await
                .unwrap_or(Decision::Deny);
        if decision == Decision::Deny {
            tracing::info!("кошелёк «{title}»: отправка отклонена пользователем");
            return Err(invalid(tr!("Отправка отклонена")));
        }
        // пока окно ждало ответа, базу могли закрыть: ключ читается заново
        let (seed, _) = self.wallet_secrets(&id, Coin::Eth)?;
        let raw = tx.sign(&*key(&seed)?).map_err(invalid)?;
        Ok(Response::EvmSigned {
            raw: format!("0x{}", data_encoding::HEXLOWER.encode(&raw)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transfer() -> Tx {
        Tx {
            nonce: 3,
            gas_price: 20_000_000_000,
            gas: 21_000,
            to: [0x35; 20],
            value: 1_500_000_000_000_000_000,
            data: vec![],
            chain_id: 1,
        }
    }

    #[test]
    fn plain_transfer_shows_amount_fee_and_total() {
        let text = describe(&transfer(), false, false, &[0x11; 20]).unwrap();
        assert!(text.contains("1.5 ETH"), "{text}");
        assert!(text.contains("0.00042 ETH"), "{text}");
        assert!(text.contains("1.50042 ETH"), "{text}");
        assert!(text.contains(&evm::address_text(&[0x35; 20])), "{text}");
    }

    #[test]
    fn another_network_is_refused() {
        // транзакция Ethereum под видом BNB или тестовой сети
        assert!(describe(&transfer(), true, false, &[0x11; 20]).is_err());
        assert!(describe(&transfer(), false, true, &[0x11; 20]).is_err());
        let mut sepolia = transfer();
        sepolia.chain_id = 11_155_111;
        let text = describe(&sepolia, false, true, &[0x11; 20]).unwrap();
        assert!(text.contains("1.5 tETH"), "{text}");
    }

    #[test]
    fn token_transfer_is_named_and_other_calls_are_refused() {
        let mut tx = transfer();
        tx.value = 0;
        tx.to = evm::parse_address("0xdAC17F958D2ee523a2206206994597C13D831ec7").unwrap();
        tx.data = Tx::token_data(&[0x22; 20], 12_500_000);
        let text = describe(&tx, false, false, &[0x11; 20]).unwrap();
        assert!(text.contains("12.5 USDT"), "{text}");
        // получатель токена, а не контракт
        assert!(text.contains(&evm::address_text(&[0x22; 20])), "{text}");
        // неизвестный контракт: имя не выдумывается
        tx.to = [0x77; 20];
        let text = describe(&tx, false, false, &[0x11; 20]).unwrap();
        assert!(
            text.contains("12500000") && !text.contains("USDT"),
            "{text}"
        );
        // токен вместе с монетой сети и произвольный вызов не подписываются
        tx.value = 1;
        assert!(describe(&tx, false, false, &[0x11; 20]).is_err());
        tx.value = 0;
        tx.data = vec![0x09, 0x5e, 0xa7, 0xb3];
        assert!(describe(&tx, false, false, &[0x11; 20]).is_err());
    }

    #[tokio::test]
    async fn daemon_signs_for_the_address_it_derived() {
        use keywarden_core::ipc::Request;
        use keywarden_core::model::{EntryKind, EntryPatch, FieldSet};
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        let dir = tempfile::tempdir().unwrap();
        let d = crate::state::tests::unlocked(dir.path()).await;
        let Response::Created { id } = d
            .handle(Request::Add {
                patch: EntryPatch {
                    kind: Some(EntryKind::CryptoWallet),
                    set: vec![
                        FieldSet::new("Title", "Основной"),
                        FieldSet::new("Seed", phrase),
                    ],
                    ..Default::default()
                },
            })
            .await
        else {
            panic!()
        };
        d.update_config(|c| {
            c.wallet_spend_auth = false;
            c.confirm_command = Some(vec![
                "sh".into(),
                "-c".into(),
                "exit 10".into(),
                "sh".into(),
            ]);
            true
        });
        let tx = transfer();
        let r = d
            .handle(Request::EvmSign {
                id: id.clone(),
                coin: "eth".into(),
                test: false,
                account: 0,
                index: 0,
                tx: data_encoding::HEXLOWER.encode(&tx.payload()),
            })
            .await;
        let Response::EvmSigned { raw } = r else {
            panic!("{r:?}")
        };
        // подписал ключ первого адреса фразы: 0x9858EfFD232B4033E47d90003D41EC34EcaEda94
        let seed = wallet_derive::seed_bytes(phrase, "").unwrap();
        let key = wallet_derive::secret_key(&seed, "m/44'/60'/0'/0/0").unwrap();
        assert_eq!(
            evm::address_text(&evm::address_of(&key).unwrap()),
            "0x9858EfFD232B4033E47d90003D41EC34EcaEda94"
        );
        assert_eq!(
            raw,
            format!(
                "0x{}",
                data_encoding::HEXLOWER.encode(&tx.sign(&key).unwrap())
            )
        );
        // транзакция другой сети не подписывается
        let r = d
            .handle(Request::EvmSign {
                id,
                coin: "bnb".into(),
                test: false,
                account: 0,
                index: 0,
                tx: data_encoding::HEXLOWER.encode(&tx.payload()),
            })
            .await;
        assert!(matches!(r, Response::Error { .. }), "{r:?}");
    }
}
