//! Подпись переводов TRON для приложения-кошелька. Данные транзакции разбираются здесь
//! заново, и подписываются только перевод монеты сети и перевод токена TRC-20: их можно
//! показать человеку целиком. Перевод с пометкой обмена показывается как обмен. Из вызовов
//! контрактов подписывается только обмен на SunSwap и разрешение для него.

use crate::confirm::{Decision, Prompt};
use crate::state::{Daemon, Reply};
use keywarden_core::ipc::{ErrorCode, Response};
use keywarden_core::sun;
use keywarden_core::tron::{self, Action};
use keywarden_core::wallet_derive::{self, Coin, Script};
use keywarden_core::{evm, tr};

fn invalid(message: impl Into<String>) -> Response {
    Response::error(ErrorCode::Invalid, message)
}

/// Текст для обмена через THORChain: перевод на хранилище с пометкой, что и куда вернуть.
fn describe_swap(
    memo: &keywarden_core::swap::Memo,
    gives: String,
    vault: &[u8; 21],
    from: &[u8; 21],
    fee: String,
) -> String {
    let name = keywarden_core::swap::asset(memo.coin);
    let ticker = name.split('.').nth(1).unwrap_or(name);
    [
        tr!("Обмен через THORChain").to_string(),
        tr!("Отдаёте {amount}", amount = gives),
        tr!(
            "Получите не меньше {amount} на {to}",
            amount = format!(
                "{} {ticker}",
                evm::units_text(u128::from(memo.limit), 8)
            ),
            to = memo.dest
        ),
        tr!("Если курс окажется хуже, обмен не состоится и монеты вернутся за вычетом комиссий сетей").to_string(),
        tr!(
            "Адрес хранилища {vault}: его сообщил сервер обмена, проверить его Keywarden не может",
            vault = tron::address_text(vault)
        ),
        tr!("С адреса {from}", from = tron::address_text(from)),
        fee,
    ]
    .join("\n")
}

/// Количество токена словами: TRX и известные токены по имени, остальные адресом контракта и
/// сырым числом (число знаков чужого токена Keywarden не знает и не выдумывает).
fn token_text(contract: &[u8; 20], amount: u128) -> String {
    if *contract == sun::WTRX {
        return format!("{} TRX", evm::units_text(amount, 6));
    }
    let mut full = [0x41; 21];
    full[1..].copy_from_slice(contract);
    match tron::token_by_contract(false, &full) {
        Some(token) => format!(
            "{} {}",
            evm::units_text(amount, token.decimals),
            token.symbol
        ),
        None => tr!(
            "{amount} минимальных единиц токена {contract}",
            amount = amount,
            contract = tron::address_text(&full)
        ),
    }
}

/// Текст для обмена на SunSwap и для разрешения тратить токен.
fn describe_call(t: &tron::Trigger, call: &sun::Call) -> String {
    let text = |a: &[u8; 20]| {
        let mut full = [0x41; 21];
        full[1..].copy_from_slice(a);
        tron::address_text(&full)
    };
    let fee = tr!(
        "Комиссия сети до {fee}",
        fee = format!("{} TRX", evm::units_text(u128::from(t.fee_limit), 6))
    );
    let (router, gives, gets, to) = match call {
        sun::Call::Approve(r, a) => {
            return [
                tr!(
                    "Разрешить {name} потратить не больше {amount}",
                    name = r.name,
                    amount = token_text(t.contract[1..].try_into().expect("20 байт"), a.amount)
                ),
                tr!("Разрешение нужно для обмена и ограничено этой суммой").to_string(),
                tr!("Контракт обмена {contract}", contract = text(&r.address)),
                tr!("С адреса {from}", from = tron::address_text(&t.from)),
                fee,
            ]
            .join("\n");
        }
        sun::Call::Revoke(a) => {
            let token: [u8; 20] = t.contract[1..].try_into().expect("20 байт");
            return [
                tr!(
                    "Отозвать разрешение тратить {token}",
                    token = tron::token_by_contract(false, &t.contract)
                        .map_or_else(|| text(&token), |k| k.symbol.to_string())
                ),
                tr!("У контракта {spender}", spender = text(&a.spender)),
                tr!("С адреса {from}", from = tron::address_text(&t.from)),
                fee,
            ]
            .join("\n");
        }
        sun::Call::Swap(s) => (
            sun::V2,
            token_text(&s.path[0], s.amount_in),
            token_text(&s.path[s.path.len() - 1], s.min_out),
            s.to,
        ),
        sun::Call::Single(s) => (
            sun::V3,
            token_text(&s.token_in, s.amount_in),
            token_text(&s.token_out, s.min_out),
            s.to,
        ),
    };
    [
        tr!("Обмен через {name}", name = router.name),
        tr!("Отдаёте {amount}", amount = gives),
        if to[..] == t.from[1..] {
            tr!(
                "Получите не меньше {amount} на свой адрес {to}",
                amount = gets,
                to = text(&to)
            )
        } else {
            // получатель не сам отправитель: это видно сразу и отдельной строкой
            tr!(
                "Не меньше {amount} получит ДРУГОЙ адрес {to}. Это не адрес этого кошелька: сверьте его по буквам",
                amount = gets,
                to = text(&to)
            )
        },
        tr!("Если курс окажется хуже, контракт отменит обмен: уйдёт только комиссия сети")
            .to_string(),
        tr!("Контракт обмена {contract}", contract = text(&router.address)),
        fee,
    ]
    .join("\n")
}

/// Что делает перевод, словами для окна подтверждения.
pub fn describe(action: &Action, test: bool) -> String {
    // номера сети в подписанных байтах нет: тестовую монету не смягчаем, подпись годна и в основной
    let unit = "TRX";
    let t = match action {
        Action::Trx(t) => t,
        Action::Swap(t, call) => return describe_call(t, call),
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
            let fee = tr!(
                "Комиссия сети до {fee}",
                fee = format!("{} {unit}", evm::units_text(u128::from(t.fee_limit), 6))
            );
            // с пометкой бывает только USDT: это проверил разбор
            if let Some(memo) = &t.memo {
                let gives = format!("{} USDT", evm::units_text(t.amount, 6));
                return describe_swap(memo, gives, &t.to, &t.from, fee);
            }
            let token = tron::token_by_contract(false, &t.contract)
                .or_else(|| tron::token_by_contract(test, &t.contract));
            let what = match token {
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
                fee,
            ]
            .join("\n");
        }
    };
    let amount = format!("{} {unit}", evm::units_text(u128::from(t.amount), 6));
    if let Some(memo) = &t.memo {
        // пометка в транзакции платная: сеть берёт за неё 1 TRX сверх обычной комиссии
        let fee = tr!(
            "Комиссию сеть спишет сама: обычно до 2.1 {unit}",
            unit = unit
        );
        return describe_swap(memo, amount, &t.to, &t.from, fee);
    }
    [
        tr!(
            "{amount} на {to}",
            amount = amount,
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

/// В транзакциях TRON и Solana нет номера сети: подпись для тестовой сети действует и в основной.
pub(crate) fn with_network_warning(text: String, test: bool) -> String {
    if !test {
        return text;
    }
    format!(
        "{text}\n{}",
        tr!("Сеть по подписи не различить: эта подпись действует и в основной сети")
    )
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
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        let transfer = Action::parse(&bytes, now).map_err(invalid)?;
        // роутеры обмена есть только в основной сети
        if test && matches!(transfer, Action::Swap(..)) {
            return Err(invalid(tr!("Обмен работает только в Mainnet")));
        }
        if let Action::Token(t) = &transfer
            && t.to == t.contract
        {
            return Err(invalid(tr!(
                "получатель это адрес самого токена: монеты туда уйдут безвозвратно"
            )));
        }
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
            text: with_network_warning(describe(&transfer, test), test),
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
            memo: None,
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
            memo: None,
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
        // подпись из тестовой сети годна и в основной: контракт USDT назван как там
        let text = describe(&Action::Token(t.clone()), true);
        assert!(text.contains("12.5 USDT"), "{text}");
        // незнакомый контракт имени не получает: видно сырое количество
        let unknown = tron::TokenTransfer {
            contract: [0x41; 21],
            ..t.clone()
        };
        let text = describe(&Action::Token(unknown), false);
        assert!(
            text.contains("12500000") && !text.contains("USDT"),
            "{text}"
        );
        // с пометкой это обмен: видно, что отдаётся, что вернётся и куда
        let swap = tron::TokenTransfer {
            memo: Some(keywarden_core::swap::Memo {
                coin: Coin::Btc,
                dest: "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu".into(),
                limit: 150_000,
            }),
            ..t
        };
        let text = describe(&Action::Token(swap), false);
        assert!(
            text.contains("THORChain")
                && text.contains("12.5 USDT")
                && text.contains("0.0015 BTC на bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"),
            "{text}"
        );
    }

    #[test]
    fn sunswap_calls_name_what_goes_and_who_gets_it() {
        let usdt = tron::parse_address("TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t").unwrap();
        let me = tron::parse_address("TUEZSdKsoDHQMeZwihtdoBiN46zxhGWYdH").unwrap();
        let single = sun::Single {
            token_in: usdt[1..].try_into().unwrap(),
            token_out: sun::WTRX,
            fee: 500,
            to: me[1..].try_into().unwrap(),
            deadline: 1_800_001_200,
            amount_in: 100_000_000,
            min_out: 340_500_000,
            unwrap: true,
        };
        let mut router = [0x41; 21];
        router[1..].copy_from_slice(&sun::V3.address);
        let t = tron::Trigger {
            from: me,
            contract: router,
            value: 0,
            data: single.data(),
            fee_limit: 20_000_000,
            ref_block_bytes: [1, 2],
            ref_block_hash: [9; 8],
            expiration: 2,
            timestamp: 1,
        };
        let text = describe(
            &Action::Swap(t.clone(), sun::Call::Single(single.clone())),
            false,
        );
        assert!(
            text.contains("SunSwap V3")
                && text.contains("Отдаёте 100 USDT")
                && text.contains("340.5 TRX на свой адрес TUEZSdKsoDHQMeZwihtdoBiN46zxhGWYdH")
                && text.contains("до 20 TRX"),
            "{text}"
        );
        // чужой получатель назван отдельно
        let away = sun::Single {
            to: [0x22; 20],
            ..single
        };
        let text = describe(&Action::Swap(t.clone(), sun::Call::Single(away)), false);
        assert!(text.contains("ДРУГОЙ адрес"), "{text}");
        let approve = keywarden_core::dex::Approval {
            spender: sun::V3.address,
            amount: 100_000_000,
        };
        let t = tron::Trigger {
            contract: usdt,
            data: approve.data(),
            ..t
        };
        let text = describe(
            &Action::Swap(t, sun::Call::Approve(sun::V3, approve)),
            false,
        );
        assert!(
            text.contains("Разрешить SunSwap V3 потратить не больше 100 USDT"),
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
        // в тестовой сети монета названа как в основной: подпись годится в обеих
        assert!(text.contains("100 TRX") && text.contains("14"), "{text}");
        assert!(with_network_warning(text, true).contains("основной сети"));
    }
}
