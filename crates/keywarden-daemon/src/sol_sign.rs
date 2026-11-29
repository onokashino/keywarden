//! Подпись перевода SOL для приложения-кошелька. Сообщение разбирается здесь заново, и
//! подписывается только простой перевод монеты сети: его можно показать человеку целиком.

use crate::confirm::{Decision, Prompt};
use crate::state::{Daemon, Reply};
use keywarden_core::ipc::{ErrorCode, Response};
use keywarden_core::sol::{self, Transfer};
use keywarden_core::wallet_derive::{self, Coin, Script};
use keywarden_core::{evm, tr};

fn invalid(message: impl Into<String>) -> Response {
    Response::error(ErrorCode::Invalid, message)
}

/// Что делает перевод, словами для окна подтверждения.
pub fn describe(t: &Transfer, test: bool) -> Result<String, String> {
    let unit = if test { "tSOL" } else { "SOL" };
    let sol = |lamports: u64| format!("{} {unit}", evm::units_text(u128::from(lamports), 9));
    let total = t
        .lamports
        .checked_add(sol::FEE)
        .ok_or(tr!("сумма в транзакции больше, чем бывает"))?;
    Ok([
        tr!(
            "{amount} на {to}",
            amount = sol(t.lamports),
            to = sol::address_text(&t.to)
        ),
        tr!("С адреса {from}", from = sol::address_text(&t.from)),
        tr!("Комиссия {fee}", fee = sol(sol::FEE)),
        tr!("Всего спишется {spend}", spend = sol(total)),
    ]
    .join("\n"))
}

impl Daemon {
    pub(crate) async fn sol_sign(
        &self,
        id: String,
        test: bool,
        account: u32,
        message: String,
    ) -> Reply<Response> {
        let bytes = data_encoding::HEXLOWER_PERMISSIVE
            .decode(message.trim().as_bytes())
            .map_err(|_| invalid(tr!("транзакция не разобрана")))?;
        let transfer = Transfer::parse(&bytes).map_err(invalid)?;
        let path = wallet_derive::default_path(Coin::Sol, Script::Legacy, account, 0);
        let key = |seed: &[u8]| wallet_derive::ed25519_secret(seed, &path).map_err(invalid);
        let (seed, title) = self.wallet_seed(&id)?;
        // подписывать можно только перевод со своего адреса: проверяем до вопроса человеку
        let own = sol::address_of(&*key(&seed)?);
        drop(seed);
        if own != transfer.from {
            return Err(invalid(tr!(
                "перевод с адреса, которого нет в этом кошельке"
            )));
        }
        let text = describe(&transfer, test).map_err(invalid)?;
        if self.config().wallet_spend_auth {
            self.require_elevation()?;
        }
        let prompt = Prompt {
            title: tr!(
                "Отправка {coin} с кошелька «{title}»",
                coin = if test { "Solana Devnet" } else { "Solana" },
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
        let (seed, _) = self.wallet_seed(&id)?;
        let raw = transfer.sign(&*key(&seed)?).map_err(invalid)?;
        Ok(Response::SolSigned {
            raw: data_encoding::BASE64.encode(&raw),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_is_described_in_whole_coins() {
        let t = Transfer {
            from: [1; 32],
            to: [0; 32],
            lamports: 1_500_000_000,
            blockhash: [9; 32],
        };
        let text = describe(&t, false).unwrap();
        assert!(
            text.contains("1.5 SOL на 11111111111111111111111111111111"),
            "{text}"
        );
        assert!(
            text.contains("0.000005 SOL") && text.contains("1.500005 SOL"),
            "{text}"
        );
        assert!(describe(&t, true).unwrap().contains("1.5 tSOL"));
    }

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
        // первый адрес Solana этой фразы
        let from = sol::parse_address("HAgk14JpMQLgt6rVgv7cBQFJWFto5Dqxi472uT3DKpqk").unwrap();
        let sign = |t: &Transfer| {
            d.handle(Request::SolSign {
                id: id.clone(),
                test: false,
                account: 0,
                message: data_encoding::HEXLOWER.encode(&t.message()),
            })
        };
        let mut t = Transfer {
            from,
            to: [7; 32],
            lamports: 1_000,
            blockhash: [9; 32],
        };
        let r = sign(&t).await;
        let Response::SolSigned { raw } = r else {
            panic!("{r:?}")
        };
        let raw = data_encoding::BASE64.decode(raw.as_bytes()).unwrap();
        assert_eq!(&raw[65..], t.message().as_slice());
        // перевод с чужого адреса не подписывается
        t.from = [8; 32];
        let r = sign(&t).await;
        assert!(matches!(r, Response::Error { .. }), "{r:?}");
    }
}
