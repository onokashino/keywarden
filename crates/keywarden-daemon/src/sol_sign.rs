//! Подпись перевода SOL для приложения-кошелька. Сообщение разбирается здесь заново, и
//! подписывается только то, что можно показать человеку целиком: перевод монеты сети или
//! токена и операции стейкинга со своим счётом стейка.

use crate::confirm::{Decision, Prompt};
use crate::state::{Daemon, Reply};
use keywarden_core::ipc::{ErrorCode, Response};
use keywarden_core::sol::{self, Action};
use keywarden_core::wallet_derive::{self, Coin, Script};
use keywarden_core::{evm, tr};

fn invalid(message: impl Into<String>) -> Response {
    Response::error(ErrorCode::Invalid, message)
}

/// Что делает перевод, словами для окна подтверждения.
pub fn describe(action: &Action, test: bool) -> Result<String, String> {
    // номера сети в подписанных байтах нет: тестовую монету не смягчаем, подпись годна и в основной
    let unit = "SOL";
    let sol = |lamports: u64| format!("{} {unit}", evm::units_text(u128::from(lamports), 9));
    let too_big = || tr!("сумма в транзакции больше, чем бывает").to_string();
    let fee = |priority: &Option<sol::Priority>| -> Result<u64, String> {
        let extra = priority.as_ref().map_or(Ok(0), sol::Priority::fee)?;
        sol::FEE.checked_add(extra).ok_or_else(too_big)
    };
    match action {
        Action::Sol(t) => {
            let fee = fee(&t.priority)?;
            let total = t.lamports.checked_add(fee).ok_or_else(too_big)?;
            Ok([
                tr!(
                    "{amount} на {to}",
                    amount = sol(t.lamports),
                    to = sol::address_text(&t.to)
                ),
                tr!("С адреса {from}", from = sol::address_text(&t.from)),
                tr!("Комиссия {fee}", fee = sol(fee)),
                tr!("Всего спишется {spend}", spend = sol(total)),
            ]
            .join("\n"))
        }
        Action::Token(t) => {
            // число знаков сеть сверяет с настоящим, поэтому количество можно показать как есть
            let amount = evm::units_text(u128::from(t.amount), u32::from(t.decimals));
            let name = sol::token_name(&t.mint, false).or_else(|| sol::token_name(&t.mint, test));
            let what = match name {
                Some(name) => tr!(
                    "{amount} на {to}",
                    amount = format!("{amount} {name}"),
                    to = sol::address_text(&t.to)
                ),
                // имя чужому токену не выдумываем: человек видит адрес токена
                None => tr!(
                    "Токен {mint}: {amount} на {to}",
                    mint = sol::address_text(&t.mint),
                    amount = amount,
                    to = sol::address_text(&t.to)
                ),
            };
            Ok([
                what,
                tr!("С адреса {from}", from = sol::address_text(&t.from)),
                tr!("Комиссия {fee}", fee = sol(fee(&t.priority)?)),
                tr!(
                    "Если у получателя ещё нет счёта этого токена, сеть спишет с вас ещё {rent} за его создание",
                    rent = sol(sol::TOKEN_ACCOUNT_RENT)
                ),
            ]
            .join("\n"))
        }
        Action::Stake(s) => {
            let fee = fee(&s.priority)?;
            let from = sol::address_text(&s.from);
            let lines = match &s.op {
                sol::StakeOp::Delegate {
                    number,
                    lamports,
                    vote,
                } => vec![
                    tr!(
                        "Отдать в стейк {amount} валидатору {vote}",
                        amount = sol(*lamports),
                        vote = sol::address_text(vote)
                    ),
                    tr!(
                        "Счёт стейка {stake}: управлять им и выводить с него можете только вы",
                        stake = sol::address_text(&sol::stake_account(&s.from, *number))
                    ),
                    tr!(
                        "Из суммы {rent} это залог счёта: он вернётся при выводе",
                        rent = sol(sol::STAKE_RENT)
                    ),
                    tr!("С адреса {from}", from = from),
                    tr!("Комиссия {fee}", fee = sol(fee)),
                    tr!(
                        "Всего спишется {spend}",
                        spend = sol(lamports.checked_add(fee).ok_or_else(too_big)?)
                    ),
                ],
                sol::StakeOp::Deactivate { stake } => vec![
                    tr!(
                        "Остановить стейк на счёте {stake}",
                        stake = sol::address_text(stake)
                    ),
                    tr!("Монеты освободятся с концом эпохи, обычно это до двух-трёх дней")
                        .to_string(),
                    tr!("С адреса {from}", from = from),
                    tr!("Комиссия {fee}", fee = sol(fee)),
                ],
                sol::StakeOp::Withdraw { stake, lamports } => vec![
                    tr!(
                        "Вывести {amount} со счёта стейка {stake}",
                        amount = sol(*lamports),
                        stake = sol::address_text(stake)
                    ),
                    tr!("На свой адрес {from}", from = from),
                    tr!("Комиссия {fee}", fee = sol(fee)),
                ],
            };
            Ok(lines.join("\n"))
        }
    }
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
        let action = sol::parse(&bytes).map_err(invalid)?;
        let from = match &action {
            Action::Sol(t) => t.from,
            Action::Token(t) => t.from,
            Action::Stake(s) => s.from,
        };
        let path = wallet_derive::default_path(Coin::Sol, Script::Legacy, account, 0);
        let key = |s: &crate::wallet_sign::Secrets| s.key(&path, true).map_err(invalid);
        let (seed, title) = self.wallet_secrets(&id, Coin::Sol)?;
        // подписывать можно только перевод со своего адреса: проверяем до вопроса человеку
        let own = sol::address_of(&*key(&seed)?);
        drop(seed);
        if own != from {
            return Err(invalid(tr!(
                "перевод с адреса, которого нет в этом кошельке"
            )));
        }
        let text =
            crate::tron_sign::with_network_warning(describe(&action, test).map_err(invalid)?, test);
        if self.config().wallet_spend_auth {
            self.require_elevation()?;
        }
        let prompt = Prompt {
            title: if matches!(action, Action::Stake(_)) {
                tr!(
                    "Стейкинг {coin} с кошелька «{title}»",
                    coin = if test { "Solana Devnet" } else { "Solana" },
                    title = title
                )
            } else {
                tr!(
                    "Отправка {coin} с кошелька «{title}»",
                    coin = if test { "Solana Devnet" } else { "Solana" },
                    title = title
                )
            },
            text,
            reason: None,
            allow_always: false,
            always_minutes: None,
            queued: 0,
        };
        let command = self.config().confirm_command;
        let decision = self.gate.ask(command, prompt, false).await;
        if decision == Decision::Deny {
            tracing::info!("кошелёк «{title}»: отправка отклонена пользователем");
            return Err(invalid(tr!("Отправка отклонена")));
        }
        // пока окно ждало ответа, базу могли закрыть: ключ читается заново
        let (seed, _) = self.wallet_secrets(&id, Coin::Sol)?;
        let secret = key(&seed)?;
        let raw = match &action {
            Action::Sol(t) => t.sign(&secret),
            Action::Token(t) => t.sign(&secret),
            Action::Stake(s) => s.sign(&secret),
        }
        .map_err(invalid)?;
        Ok(Response::SolSigned {
            raw: data_encoding::BASE64.encode(&raw),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keywarden_core::sol::{Priority, TokenTransfer, Transfer};

    #[test]
    fn staking_is_described_with_its_account_and_total() {
        use keywarden_core::sol::{Stake, StakeOp};
        let stake = |op| {
            Action::Stake(Stake {
                from: [1; 32],
                op,
                blockhash: [0; 32],
                priority: None,
            })
        };
        let text = describe(
            &stake(StakeOp::Delegate {
                number: 0,
                lamports: 1_002_282_880,
                vote: [5; 32],
            }),
            false,
        )
        .unwrap();
        // сумма, счёт стейка, выведенный из своего адреса, и всё, что спишется
        assert!(text.contains("1.00228288 SOL"), "{text}");
        assert!(text.contains(&sol::address_text(&sol::stake_account(&[1; 32], 0))));
        assert!(text.contains("1.00228788 SOL"), "{text}");
        let text = describe(
            &stake(StakeOp::Withdraw {
                stake: [7; 32],
                lamports: 2_000_000_000,
            }),
            false,
        )
        .unwrap();
        assert!(text.contains("2 SOL") && text.contains(&sol::address_text(&[1; 32])));
    }

    #[test]
    fn transfer_is_described_in_whole_coins() {
        let t = Transfer {
            from: [1; 32],
            to: [0; 32],
            lamports: 1_500_000_000,
            blockhash: [9; 32],
            priority: None,
        };
        let urgent = Action::Sol(Transfer {
            priority: Some(Priority {
                units: 1_000,
                price: 100_000,
            }),
            ..t.clone()
        });
        // плата за приоритет входит в комиссию и в итог
        let text = describe(&urgent, false).unwrap();
        assert!(
            text.contains("0.0000051 SOL") && text.contains("1.5000051 SOL"),
            "{text}"
        );
        let t = Action::Sol(t);
        let text = describe(&t, false).unwrap();
        assert!(
            text.contains("1.5 SOL на 11111111111111111111111111111111"),
            "{text}"
        );
        assert!(
            text.contains("0.000005 SOL") && text.contains("1.500005 SOL"),
            "{text}"
        );
        // в тестовой сети монета названа как в основной: подпись годится в обеих
        assert!(describe(&t, true).unwrap().contains("1.5 SOL"));
    }

    #[test]
    fn token_transfer_names_only_known_tokens() {
        let usdc = sol::parse_address("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v").unwrap();
        let t = TokenTransfer {
            from: [1; 32],
            to: [0; 32],
            mint: usdc,
            amount: 12_500_000,
            decimals: 6,
            blockhash: [9; 32],
            priority: None,
        };
        let text = describe(&Action::Token(t.clone()), false).unwrap();
        assert!(
            text.contains("12.5 USDC на 11111111111111111111111111111111"),
            "{text}"
        );
        // возможная плата за счёт токена получателя названа заранее
        assert!(text.contains("0.00203928 SOL"), "{text}");
        // подпись из тестовой сети годна и в основной: известный токен назван как там
        let text = describe(&Action::Token(t.clone()), true).unwrap();
        assert!(text.contains("12.5 USDC на"), "{text}");
        // у чужого токена имени нет: виден адрес токена
        let unknown = TokenTransfer { mint: [7; 32], ..t };
        let text = describe(&Action::Token(unknown), false).unwrap();
        assert!(
            text.contains(&format!("{}: 12.5 на", sol::address_text(&[7; 32]))),
            "{text}"
        );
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
            priority: None,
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
        // перевод токена со своего адреса подписывается, сообщение уходит в сеть без изменений
        let token = TokenTransfer {
            from,
            // получатель это кошелёк: открытый ключ на кривой
            to: sol::address_of(&[7; 32]),
            mint: [6; 32],
            amount: 5,
            decimals: 0,
            blockhash: [9; 32],
            priority: None,
        };
        let message = token.message().unwrap();
        let r = d
            .handle(Request::SolSign {
                id: id.clone(),
                test: false,
                account: 0,
                message: data_encoding::HEXLOWER.encode(&message),
            })
            .await;
        let Response::SolSigned { raw } = r else {
            panic!("{r:?}")
        };
        let raw = data_encoding::BASE64.decode(raw.as_bytes()).unwrap();
        assert_eq!(&raw[65..], message.as_slice());
    }
}
