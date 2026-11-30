//! Подпись сообщения ключом адреса для приложения-кошелька. Адрес выводится здесь заново,
//! и человек видит в окне подтверждения и его, и текст целиком.

use crate::confirm::{Decision, Prompt};
use crate::state::{Daemon, Reply};
use keywarden_core::ipc::{ErrorCode, Response};
use keywarden_core::wallet_derive::{self, Coin, Script};
use keywarden_core::{message, tr};

fn invalid(message: impl Into<String>) -> Response {
    Response::error(ErrorCode::Invalid, message)
}

fn coin_of(id: &str) -> Option<Coin> {
    Coin::ALL.into_iter().find(|c| c.id() == id)
}

fn script_of(id: &str) -> Script {
    match id {
        "nested" => Script::Nested,
        "legacy" => Script::Legacy,
        _ => Script::Segwit,
    }
}

impl Daemon {
    pub(crate) async fn message_sign(
        &self,
        id: String,
        coin: String,
        test: bool,
        script: String,
        path: String,
        text: String,
    ) -> Reply<Response> {
        let coin = coin_of(&coin).ok_or_else(|| invalid(tr!("неизвестная сеть")))?;
        let script = script_of(&script);
        message::check_text(&text).map_err(invalid)?;
        // ключ живёт внутри этой функции и затирается сам
        let key = |seed: &[u8]| {
            if coin == Coin::Sol {
                wallet_derive::ed25519_secret(seed, &path)
            } else {
                wallet_derive::secret_key(seed, &path)
            }
            .map_err(invalid)
        };
        let (seed, title) = self.wallet_seed(&id)?;
        let (address, _) =
            message::sign(coin, script, test, &*key(&seed)?, &text).map_err(invalid)?;
        drop(seed);
        // подпись доказывает владение адресом: она за той же проверкой, что и перевод
        if self.config().wallet_spend_auth {
            self.require_elevation()?;
        }
        let prompt = Prompt {
            title: tr!("Подпись сообщения кошельком «{title}»", title = title),
            text: [
                tr!("Адрес {address}", address = address),
                tr!("Подпись докажет, что этот адрес ваш. Денег она не переводит").to_string(),
                String::new(),
                text.clone(),
            ]
            .join("\n"),
            allow_always: false,
            always_minutes: None,
        };
        let command = self.config().confirm_command;
        let decision =
            tokio::task::spawn_blocking(move || crate::confirm::ask(command.as_deref(), &prompt))
                .await
                .unwrap_or(Decision::Deny);
        if decision == Decision::Deny {
            tracing::info!("кошелёк «{title}»: подпись сообщения отклонена пользователем");
            return Err(invalid(tr!("Подпись отклонена")));
        }
        // пока окно ждало ответа, базу могли закрыть: ключ читается заново
        let (seed, _) = self.wallet_seed(&id)?;
        let (address, signature) =
            message::sign(coin, script, test, &*key(&seed)?, &text).map_err(invalid)?;
        Ok(Response::MessageSigned { address, signature })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn daemon_signs_a_text_and_the_signature_verifies() {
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
        let sign = |coin: &str, path: &str, text: &str| {
            d.handle(Request::MessageSign {
                id: id.clone(),
                coin: coin.into(),
                test: false,
                script: "segwit".into(),
                path: path.into(),
                message: text.into(),
            })
        };
        // первый адрес Bitcoin этой фразы (BIP-84) и первый адрес Ethereum
        for (coin, kind, path, own) in [
            (
                Coin::Btc,
                "btc",
                "m/84'/0'/0'/0/0",
                "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu",
            ),
            (
                Coin::Eth,
                "eth",
                "m/44'/60'/0'/0/0",
                "0x9858EfFD232B4033E47d90003D41EC34EcaEda94",
            ),
            (
                Coin::Sol,
                "sol",
                "m/44'/501'/0'/0'",
                "HAgk14JpMQLgt6rVgv7cBQFJWFto5Dqxi472uT3DKpqk",
            ),
        ] {
            let r = sign(kind, path, "мой адрес").await;
            let Response::MessageSigned { address, signature } = r else {
                panic!("{r:?}")
            };
            assert_eq!(address, own);
            assert!(message::verify(coin, false, &address, "мой адрес", &signature).unwrap());
        }
        // скрытые знаки и неизвестная сеть не подписываются
        let r = sign("btc", "m/84'/0'/0'/0/0", "a\u{1b}[2Jb").await;
        assert!(matches!(r, Response::Error { .. }), "{r:?}");
        let r = sign("xmr", "m/84'/0'/0'/0/0", "text").await;
        assert!(matches!(r, Response::Error { .. }), "{r:?}");
    }
}
