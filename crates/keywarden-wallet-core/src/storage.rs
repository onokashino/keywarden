//! Где лежат ключи: в базе Keywarden или в своём хранилище кошелька.
//!
//! Своё хранилище это тот же движок Keywarden (keywardend) с отдельной базой и своим
//! мастер-паролем: шифрование, PIN и подпись переводов общие, второй реализации нет. Кошелёк
//! запускает его сам, Keywarden для этого настраивать не нужно. Кошельки можно перенести из
//! одного хранилища в другое: одинаковые при этом не дублируются.

use keywarden_core::ipc::{self, Client, KeySpec, Request, Response};
use keywarden_core::model::{EntryKind, EntryPatch, FieldSet};
use keywarden_core::search::Filter;
use keywarden_core::secret::Secret;
use keywarden_core::tr;
use std::collections::HashSet;
use std::path::PathBuf;

/// Запрос к движку выбранного хранилища (`None`: база Keywarden).
pub fn on(profile: Option<&str>, request: &Request) -> Result<Response, String> {
    match Client::connect_to(profile).and_then(|mut c| c.call(request)) {
        Ok(Response::Error { message, .. }) => Err(message),
        Ok(reply) => Ok(reply),
        Err(e) => Err(tr!("Keywarden не отвечает: {e}", e = e).to_string()),
    }
}

/// Имя базы своего хранилища среди баз Keywarden.
pub const OWN: &str = "wallet";

pub fn own_db() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(keywarden_core::platform::home)
        .join("keywarden-wallet")
        .join("wallet.kdbx")
}

/// Конфиг движка для своего хранилища: только база, без значка в трее, SSH-агента и
/// проверки обновлений. Существующий не трогаем: человек мог его поправить.
pub fn ensure_profile() -> Result<(), String> {
    let file = ipc::config_file_for(Some(OWN));
    if file.exists() {
        return Ok(());
    }
    let db = own_db();
    for dir in [file.parent(), db.parent()].into_iter().flatten() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = format!(
        "database = {:?}\ntray = false\nssh_agent = false\ncheck_updates = false\n",
        db.display().to_string()
    );
    std::fs::write(&file, text).map_err(|e| e.to_string())
}

/// Направить запросы процесса в выбранное хранилище.
pub fn apply(own: bool) {
    if own && let Err(e) = ensure_profile() {
        tracing::warn!("своё хранилище не настроено: {e}");
    }
    let _ = ipc::set_profile(own.then_some(OWN));
}

/// Скопировать кошельки из хранилища `from` в `to` (`None`: база Keywarden). Источник
/// открывается и подтверждается паролем `password`; приёмник уже открыт. Кошелёк с той же
/// фразой в приёмнике пропускается. Ответ: сколько добавлено и сколько пропущено.
pub fn copy_wallets(
    from: Option<&str>,
    to: Option<&str>,
    password: &Secret,
) -> Result<(usize, usize), String> {
    let call = |p: Option<&str>, req: Request| on(p, &req);
    if from == Some(OWN) {
        ensure_profile()?;
        ipc::start_daemon(OWN)?;
    }
    let Response::Status(status) = call(from, Request::Status)? else {
        return Err(tr!("неожиданный ответ Keywarden").into());
    };
    if status.locked {
        call(
            from,
            Request::Unlock {
                path: None,
                password: Some(password.clone()),
                keyfile: status.keyfile,
                yubikey: status.yubikey,
            },
        )?;
    }
    // фразы отдаются только после повторного подтверждения
    call(
        from,
        Request::Elevate {
            pin: None,
            key: Some(KeySpec {
                password: Some(password.clone()),
                ..Default::default()
            }),
        },
    )?;
    let wallets = |p: Option<&str>| match call(
        p,
        Request::Search {
            query: String::new(),
            limit: 1000,
            filter: Filter {
                kind: Some(EntryKind::CryptoWallet),
                ..Default::default()
            },
        },
    )? {
        Response::Entries { entries } => Ok(entries),
        _ => Err(tr!("неожиданный ответ Keywarden").to_string()),
    };
    // отпечаток кошелька: открытый ключ первого счёта Bitcoin (учитывает и passphrase);
    // у записи без фразы его нет, тогда сравниваем по названию
    let print = |p: Option<&str>, id: &str, title: &str| {
        let req = Request::WalletAccount {
            id: id.into(),
            coin: "btc".into(),
            network: "bitcoin".into(),
            script: "segwit".into(),
            account: 0,
        };
        match call(p, req) {
            Ok(Response::WalletAccount { xpub: Some(x), .. }) => x,
            _ => format!("title:{title}"),
        }
    };
    let have: HashSet<String> = wallets(to)?
        .iter()
        .map(|w| print(to, &w.id, &w.title))
        .collect();
    let (mut added, mut skipped) = (0, 0);
    for w in wallets(from)? {
        if have.contains(&print(from, &w.id, &w.title)) {
            skipped += 1;
            continue;
        }
        let Response::Entry { entry } = call(
            from,
            Request::Get {
                id: w.id.clone(),
                reveal: true,
            },
        )?
        else {
            continue;
        };
        let mut set = vec![FieldSet::new("Title", w.title.clone())];
        for f in &entry.fields {
            if let Some(v) = f.value.as_ref().filter(|v| !v.expose().is_empty()) {
                set.push(FieldSet::new(f.name.clone(), v.clone()));
            }
        }
        if !entry.notes.is_empty() {
            set.push(FieldSet::new("Notes", entry.notes.clone()));
        }
        call(
            to,
            Request::Add {
                patch: EntryPatch {
                    kind: Some(EntryKind::CryptoWallet),
                    set,
                    ..Default::default()
                },
            },
        )?;
        added += 1;
    }
    Ok((added, skipped))
}
