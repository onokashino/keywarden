//! Подпись переводов TRON для приложения-кошелька. Данные транзакции разбираются здесь
//! заново, и подписываются только перевод монеты сети и перевод токена TRC-20: их можно
//! показать человеку целиком.

use crate::confirm::{Decision, Prompt};
use crate::state::{Daemon, Reply};
use keywarden_core::ipc::{ErrorCode, Response};
use keywarden_core::tron::{self, Action};
use keywarden_core::wallet_derive::{self, Coin, Script};
use keywarden_core::{evm, tr};

fn invalid(message: impl Into<String>) -> Response {
    Response::error(ErrorCode::Invalid, message)
}

/// Что делает перевод, словами для окна подтверждения.
pub fn describe(action: &Action, test: bool) -> String {
    let unit = if test { "tTRX" } else { "TRX" };
    let t = match action {
        Action::Trx(t) => t,
        Action::Stake(t) => {
            let amount = format!("{} {unit}", evm::units_text(u128::from(t.amount), 6));
            let resource = if t.energy {
                tr!("энергии")
            } else {
                tr!("пропускной способности")
            };
            let what = match t.kind {
                tron::StakeKind::Freeze => tr!(
                    "Заморозить {amount} ради {resource}",
                    amount = amount,
                    resource = resource
                ),
                tron::StakeKind::Unfreeze => tr!(
                    "Разморозить {amount} ({resource}): вернутся через 14 дней",
                    amount = amount,
                    resource = resource
                ),
                tron::StakeKind::Withdraw => {
                    tr!("Забрать размороженные TRX, срок которых вышел").to_string()
                }
            };
            return [
                what,
                tr!("Адрес {from}", from = tron::address_text(&t.from)),
                // замороженное никуда не уходит: оно остаётся на этом же адресе
                tr!("Монеты остаются вашими и на этом же адресе").to_string(),
            ]
            .join("\n");
        }
        Action::Vote(t) => {
            let from = tr!("Адрес {from}", from = tron::address_text(&t.from));
            if t.is_claim() {
                return [
                    tr!("Забрать награду за голосование").to_string(),
                    from,
                    tr!("Награда придёт на этот же адрес").to_string(),
                ]
                .join("\n");
            }
            let mut lines: Vec<String> = t
                .votes
                .iter()
                .map(|(to, count)| {
                    tr!(
                        "{count} голосов за {to}",
                        count = count,
                        to = tron::address_text(to)
                    )
                })
                .collect();
            lines.insert(0, tr!("Голосование за представителей сети").to_string());
            lines.push(from);
            // голос не передаёт монеты: замороженное остаётся на адресе
            lines.push(tr!("Монеты остаются вашими и на этом же адресе").to_string());
            lines.push(tr!("Новое голосование заменяет прежнее").to_string());
            return lines.join("\n");
        }
        Action::Token(t) => {
            let what = match tron::token_by_contract(test, &t.contract) {
                Some(token) => tr!(
                    "{amount} на {to}",
                    amount = format!(
                        "{} {}",
                        evm::units_text(t.amount, token.decimals),
                        token.symbol
                    ),
                    to = tron::address_text(&t.to)
                ),
                // имя чужому токену не выдумываем: человек видит контракт и сырое количество
                None => tr!(
                    "Токен по контракту {contract}: {amount} минимальных единиц на {to}",
                    contract = tron::address_text(&t.contract),
                    amount = t.amount,
                    to = tron::address_text(&t.to)
                ),
            };
            return [
                what,
                tr!("С адреса {from}", from = tron::address_text(&t.from)),
                tr!(
                    "Комиссия сети до {fee}",
                    fee = format!("{} {unit}", evm::units_text(u128::from(t.fee_limit), 6))
                ),
            ]
            .join("\n");
        }
    };
    [
        tr!(
            "{amount} на {to}",
            amount = format!("{} {unit}", evm::units_text(u128::from(t.amount), 6)),
            to = tron::address_text(&t.to)
        ),
        tr!("С адреса {from}", from = tron::address_text(&t.from)),
        // комиссия у TRON зависит от запаса ресурсов адреса и заранее точно не известна
        tr!(
            "Комиссию сеть спишет сама: обычно до 1.1 {unit}",
            unit = unit
        ),
    ]
    .join("\n")
}

impl Daemon {
    pub(crate) async fn tron_sign(
        &self,
        id: String,
        test: bool,
        account: u32,
        index: u32,
        raw: String,
    ) -> Reply<Response> {
        let bytes = data_encoding::HEXLOWER_PERMISSIVE
            .decode(raw.trim().as_bytes())
            .map_err(|_| invalid(tr!("транзакция не разобрана")))?;
        let transfer = Action::parse(&bytes).map_err(invalid)?;
        let path = wallet_derive::default_path(Coin::Tron, Script::Legacy, account, index);
        let key = |s: &crate::wallet_sign::Secrets| s.key(&path, false).map_err(invalid);
        let (seed, title) = self.wallet_secrets(&id, Coin::Tron)?;
        // подписывать можно только перевод со своего адреса: проверяем до вопроса человеку
        let own = tron::address_of(&*key(&seed)?).map_err(invalid)?;
        drop(seed);
        if own != *transfer.from() {
            return Err(invalid(tr!(
                "перевод с адреса, которого нет в этом кошельке"
            )));
        }
        if self.config().wallet_spend_auth {
            self.require_elevation()?;
        }
        let prompt = Prompt {
            title: tr!(
                "Отправка {coin} с кошелька «{title}»",
                coin = if test { "TRON Nile" } else { "TRON" },
                title = title
            ),
            text: describe(&transfer, test),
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
        let (seed, _) = self.wallet_secrets(&id, Coin::Tron)?;
        let tx = transfer.sign(&*key(&seed)?).map_err(invalid)?;
        Ok(Response::TronSigned {
            raw: data_encoding::HEXLOWER.encode(&tx),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn daemon_signs_only_from_its_own_address() {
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
        // первый адрес TRON этой фразы
        let from = tron::parse_address("TUEZSdKsoDHQMeZwihtdoBiN46zxhGWYdH").unwrap();
        let mut t = tron::Transfer {
            from,
            to: tron::parse_address("TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7").unwrap(),
            amount: 1_500_000,
            ref_block_bytes: [1, 2],
            ref_block_hash: [9; 8],
            expiration: 1_800_000_060_000,
            timestamp: 1_800_000_000_000,
        };
        let text = describe(&Action::Trx(t.clone()), false);
        assert!(
            text.contains("1.5 TRX на TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7"),
            "{text}"
        );
        let sign = |t: &tron::Transfer| {
            d.handle(Request::TronSign {
                id: id.clone(),
                test: false,
                account: 0,
                index: 0,
                raw: data_encoding::HEXLOWER.encode(&t.raw()),
            })
        };
        let r = sign(&t).await;
        let Response::TronSigned { raw } = r else {
            panic!("{r:?}")
        };
        assert!(raw.contains(&data_encoding::HEXLOWER.encode(&t.raw())));
        // перевод с чужого адреса не подписывается
        t.from[20] ^= 1;
        let r = sign(&t).await;
        assert!(matches!(r, Response::Error { .. }), "{r:?}");
    }

    #[test]
    fn token_transfer_is_named_and_capped() {
        let t = tron::TokenTransfer {
            from: [0x41; 21],
            contract: tron::parse_address("TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t").unwrap(),
            to: tron::parse_address("TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7").unwrap(),
            amount: 12_500_000,
            fee_limit: 30_000_000,
            ref_block_bytes: [1, 2],
            ref_block_hash: [9; 8],
            expiration: 2,
            timestamp: 1,
        };
        let text = describe(&Action::Token(t.clone()), false);
        assert!(
            text.contains("12.5 USDT на TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7"),
            "{text}"
        );
        assert!(text.contains("30 TRX"), "{text}");
        // в тестовой сети этот контракт не известен: имя не показывается
        let text = describe(&Action::Token(t), true);
        assert!(
            text.contains("12500000") && !text.contains("USDT"),
            "{text}"
        );
    }

    #[test]
    fn staking_is_described_as_staying_on_the_address() {
        let t = tron::Stake {
            kind: tron::StakeKind::Freeze,
            from: [0x41; 21],
            amount: 100_000_000,
            energy: true,
            ref_block_bytes: [1, 2],
            ref_block_hash: [9; 8],
            expiration: 2,
            timestamp: 1,
        };
        let text = describe(&Action::Stake(t.clone()), false);
        assert!(
            text.contains("100 TRX") && text.contains("остаются вашими"),
            "{text}"
        );
        let text = describe(
            &Action::Stake(tron::Stake {
                kind: tron::StakeKind::Unfreeze,
                ..t
            }),
            true,
        );
        assert!(text.contains("100 tTRX") && text.contains("14"), "{text}");
    }
}
