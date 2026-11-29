//! Подпись перевода TRX для приложения-кошелька. Данные транзакции разбираются здесь заново,
//! и подписывается только простой перевод монеты сети: его можно показать человеку целиком.

use crate::confirm::{Decision, Prompt};
use crate::state::{Daemon, Reply};
use keywarden_core::ipc::{ErrorCode, Response};
use keywarden_core::tron::{self, Transfer};
use keywarden_core::wallet_derive::{self, Coin, Script};
use keywarden_core::{evm, tr};

fn invalid(message: impl Into<String>) -> Response {
    Response::error(ErrorCode::Invalid, message)
}

/// Что делает перевод, словами для окна подтверждения.
pub fn describe(t: &Transfer, test: bool) -> String {
    let unit = if test { "tTRX" } else { "TRX" };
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
        let transfer = Transfer::parse(&bytes).map_err(invalid)?;
        let path = wallet_derive::default_path(Coin::Tron, Script::Legacy, account, index);
        let key = |seed: &[u8]| wallet_derive::secret_key(seed, &path).map_err(invalid);
        let (seed, title) = self.wallet_seed(&id)?;
        // подписывать можно только перевод со своего адреса: проверяем до вопроса человеку
        let own = tron::address_of(&*key(&seed)?).map_err(invalid)?;
        drop(seed);
        if own != transfer.from {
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
        let (seed, _) = self.wallet_seed(&id)?;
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
        let mut t = Transfer {
            from,
            to: tron::parse_address("TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7").unwrap(),
            amount: 1_500_000,
            ref_block_bytes: [1, 2],
            ref_block_hash: [9; 8],
            expiration: 1_800_000_060_000,
            timestamp: 1_800_000_000_000,
        };
        let text = describe(&t, false);
        assert!(
            text.contains("1.5 TRX на TLa2f6VPqDgRE67v1736s7bJ8Ray5wYjU7"),
            "{text}"
        );
        let sign = |t: &Transfer| {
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
}
