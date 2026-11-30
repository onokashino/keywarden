//! Где лежат ключи: в базе Keywarden или в своём хранилище кошелька.
//!
//! Своё хранилище это тот же движок Keywarden (keywardend) с отдельной базой и своим
//! мастер-паролем: шифрование, PIN и подпись переводов общие, второй реализации нет. Кошелёк
//! запускает его сам, Keywarden для этого настраивать не нужно. Кошельки можно перенести из
//! одного хранилища в другое: одинаковые при этом не дублируются.

use crate::shell::hug;
use crate::window::*;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_assets::IconName;
use keywarden_core::ipc::{self, Event, KeySpec, Request, Response};
use keywarden_core::model::{EntryKind, EntryPatch, FieldSet};
use keywarden_core::search::Filter;
use keywarden_core::secret::Secret;
use keywarden_core::tr;
use keywarden_kit::client;
use keywarden_kit::ui;
use std::collections::HashSet;
use std::path::PathBuf;

/// Имя базы своего хранилища среди баз Keywarden.
pub(crate) const OWN: &str = "wallet";

pub(crate) fn own_db() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(keywarden_core::platform::home)
        .join("keywarden-wallet")
        .join("wallet.kdbx")
}

/// Конфиг движка для своего хранилища: только база, без значка в трее, SSH-агента и
/// проверки обновлений. Существующий не трогаем: человек мог его поправить.
fn ensure_profile() -> Result<(), String> {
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
pub(crate) fn apply(own: bool) {
    if own && let Err(e) = ensure_profile() {
        tracing::warn!("своё хранилище не настроено: {e}");
    }
    let _ = ipc::set_profile(own.then_some(OWN));
}

/// Скопировать кошельки из хранилища `from` в `to` (`None`: база Keywarden). Источник
/// открывается и подтверждается паролем `password`; приёмник уже открыт. Кошелёк с той же
/// фразой в приёмнике пропускается. Ответ: сколько добавлено и сколько пропущено.
fn copy_wallets(
    from: Option<&str>,
    to: Option<&str>,
    password: &Secret,
) -> Result<(usize, usize), String> {
    let call =
        |p: Option<&str>, req: Request| client::blocking_on(p, &req).map_err(|e| e.message());
    if from == Some(OWN) {
        ensure_profile()?;
        client::start_daemon(OWN)?;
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

pub(crate) struct TransferForm {
    input: Entity<InputState>,
    busy: bool,
    /// итог: текст и удача ли это
    note: Option<(String, bool)>,
    _sub: Subscription,
}

impl WalletWindow {
    pub(crate) fn own(&self) -> bool {
        self.config.storage == "own"
    }

    /// Подключиться к выбранному хранилищу: события, запуск своего движка, список кошельков.
    pub(crate) fn connect(&mut self, cx: &mut Context<Self>) {
        self.events = Some(client::subscribe(cx, |this, e, cx| {
            if matches!(e, Event::Locked | Event::Unlocked | Event::Changed) {
                this.load(cx);
            }
        }));
        if !self.own() {
            return self.load(cx);
        }
        // свой движок кошелёк запускает сам; это занимает до пары секунд
        self.tasks.push(cx.spawn(async move |this, cx| {
            let started = cx
                .background_spawn(async { client::start_daemon(OWN) })
                .await;
            let _ = this.update(cx, |this, cx| match started {
                Ok(()) => this.load(cx),
                Err(e) => {
                    this.state = State::Unavailable(e);
                    cx.notify();
                }
            });
        }));
    }

    pub(crate) fn set_storage(&mut self, own: bool, cx: &mut Context<Self>) {
        if self.own() == own && !self.config.storage.is_empty() {
            return;
        }
        self.config.storage = if own { "own" } else { "keywarden" }.into();
        self.config.save();
        apply(own);
        // всё, что относилось к прежнему хранилищу, больше не к месту
        self.epoch += 1;
        self.state = State::Loading;
        self.page = Page::Wallet;
        self.unlock = None;
        self.prefs = None;
        self.selected = None;
        self.wallets.clear();
        self.networks.clear();
        self.connect(cx);
        cx.notify();
    }

    /// Хранилище не отвечает: что случилось и что с этим делать.
    pub(crate) fn unavailable_page(&self, error: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let own = self.own();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .child(ui::icon_tile(IconName::Wallet, 48., &theme))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if own {
                        tr!("Хранилище кошелька не запустилось")
                    } else {
                        tr!("Keywarden не отвечает")
                    }),
            )
            .child(
                div()
                    .max_w(px(460.))
                    .text_center()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(if own {
                        error.to_string()
                    } else {
                        tr!("Запустите Keywarden или работайте без него: кошелёк заведёт своё хранилище с отдельным мастер-паролем. Кошельки потом можно перенести").to_string()
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("retry-storage")
                            .outline()
                            .icon(IconName::RefreshCw)
                            .label(tr!("Повторить"))
                            .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
                    )
                    .when(!own, |d| {
                        d.child(
                            Button::new("go-own")
                                .primary()
                                .label(tr!("Работать без Keywarden"))
                                .on_click(cx.listener(|this, _, _, cx| this.set_storage(true, cx))),
                        )
                    }),
            )
            .into_any_element()
    }

    /// Карточка настроек: где лежат ключи и перенос кошельков между хранилищами.
    pub(crate) fn storage_panel(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let own = self.own();
        ui::panel(&theme)
            .child(ui::section(
                tr!("Хранилище ключей"),
                tr!("Где лежат сид-фразы и кто подписывает переводы"),
                &theme,
            ))
            .child(ui::row(
                tr!("Режим"),
                hug(ui::segmented(
                    "storage",
                    vec![
                        (Some(IconName::ShieldCheck), "Keywarden".to_string()),
                        (Some(IconName::Wallet), tr!("Своё хранилище").to_string()),
                    ],
                    usize::from(own),
                    cx,
                    |this, ix, _, cx| this.set_storage(ix == 1, cx),
                )),
                &theme,
            ))
            .child(ui::row(
                tr!("Сейчас"),
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(if own {
                        tr!(
                            "Отдельная база с своим мастер-паролем: {path}",
                            path = ui::tilde(&own_db().display().to_string())
                        )
                    } else {
                        tr!("База Keywarden: кошельки лежат рядом с паролями").to_string()
                    }),
                &theme,
            ))
            .child(ui::row(
                tr!("Перенос"),
                h_flex()
                    .gap_3()
                    .child(
                        Button::new("transfer")
                            .outline()
                            .icon(IconName::Import)
                            .label(if own {
                                tr!("Забрать кошельки из Keywarden")
                            } else {
                                tr!("Забрать кошельки из своего хранилища")
                            })
                            .on_click(cx.listener(|this, _, w, cx| this.open_transfer(w, cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr!("Копирует сюда. Одинаковые пропускаются, в источнике ничего не меняется")),
                    ),
                &theme,
            ))
    }

    pub(crate) fn open_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.transfer_run(cx);
            }
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        self.input_focused = true;
        self.page = Page::Transfer(TransferForm {
            input,
            busy: false,
            note: None,
            _sub: sub,
        });
        cx.notify();
    }

    pub(crate) fn transfer_run(&mut self, cx: &mut Context<Self>) {
        let own = self.own();
        let Page::Transfer(form) = &mut self.page else {
            return;
        };
        let text = form.input.read(cx).value().to_string();
        if form.busy || text.is_empty() {
            return;
        }
        form.busy = true;
        form.note = None;
        let password = Secret::new(text);
        // источник: другое хранилище, приёмник: текущее
        let (from, to) = if own {
            (None, Some(OWN))
        } else {
            (Some(OWN), None)
        };
        self.tasks.push(cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(async move { copy_wallets(from, to, &password) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Page::Transfer(form) = &mut this.page {
                    form.busy = false;
                    form.note = Some(match done {
                        Ok((0, 0)) => (tr!("В том хранилище кошельков нет").into(), true),
                        Ok((added, skipped)) => (
                            tr!(
                                "Перенесено: {added}, уже были здесь: {skipped}",
                                added = added,
                                skipped = skipped
                            ),
                            true,
                        ),
                        Err(e) => (e, false),
                    });
                }
                this.load(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn transfer_page(&self, form: &TransferForm, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let own = self.own();
        let panel = ui::panel(&theme)
            .child(ui::section(
                if own {
                    tr!("Забрать кошельки из Keywarden")
                } else {
                    tr!("Забрать кошельки из своего хранилища")
                },
                tr!("Кошельки копируются в текущее хранилище. Одинаковые пропускаются, в источнике ничего не меняется"),
                &theme,
            ))
            .child(ui::row(
                tr!("Мастер-пароль"),
                v_flex()
                    .gap_1()
                    .child(Input::new(&form.input))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(if own {
                                tr!("Пароль базы Keywarden: им она открывается, и им же подтверждается выдача фраз")
                            } else {
                                tr!("Пароль своего хранилища кошелька: им оно открывается, и им же подтверждается выдача фраз")
                            }),
                    ),
                &theme,
            ))
            .child(
                ui::footer(&theme)
                    .when_some(form.note.clone(), |d, (text, ok)| {
                        d.child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(if ok { theme.success } else { theme.danger })
                                .child(text),
                        )
                    })
                    .child(
                        Button::new("transfer-back")
                            .outline()
                            .label(tr!("Назад"))
                            .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                    )
                    .child(
                        Button::new("transfer-run")
                            .primary()
                            .icon(IconName::Import)
                            .label(tr!("Перенести"))
                            .loading(form.busy)
                            .disabled(form.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.transfer_run(cx))),
                    ),
            );
        v_flex()
            .size_full()
            .child(Self::page_head(
                IconName::Import,
                tr!("Перенос кошельков").into(),
                tr!("Между базой Keywarden и своим хранилищем кошелька").into(),
                Button::new("transfer-head-back")
                    .outline()
                    .icon(IconName::ArrowLeft)
                    .label(tr!("К кошельку"))
                    .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                &theme,
            ))
            .child(v_flex().p_6().gap_4().child(panel))
            .into_any_element()
    }
}

// тест поднимает настоящий движок через sh и каталоги XDG: это есть только в Unix
#[cfg(all(test, unix))]
mod tests {
    use super::{OWN, copy_wallets, ensure_profile, own_db};
    use keywarden_core::ipc::{KeySpec, Request, Response};
    use keywarden_core::model::{EntryKind, EntryPatch, FieldSet};
    use keywarden_kit::client;
    use std::process::{Child, Command};

    const ABANDON: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
    const LEGAL: &str =
        "legal winner thank year wave sausage worth useful legal winner thank yellow";

    struct Daemons(Vec<Child>);
    impl Drop for Daemons {
        fn drop(&mut self) {
            for c in &mut self.0 {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    fn call(p: Option<&str>, req: Request) -> Response {
        client::blocking_on(p, &req).unwrap_or_else(|e| panic!("{}", e.message()))
    }

    fn add(p: Option<&str>, title: &str, seed: &str) {
        call(
            p,
            Request::Add {
                patch: EntryPatch {
                    kind: Some(EntryKind::CryptoWallet),
                    set: vec![FieldSet::new("Title", title), FieldSet::new("Seed", seed)],
                    ..Default::default()
                },
            },
        );
    }

    /// Два настоящих движка во временном каталоге: база Keywarden и своё хранилище кошелька.
    /// Кошельки переезжают из своего хранилища в базу, одинаковые не дублируются.
    #[test]
    fn wallets_move_between_storages_without_duplicates() {
        // движок лежит в каталоге сборки выше теста: target/<...>/debug/keywardend
        let exe = std::env::current_exe().unwrap();
        let Some(daemon) = exe
            .ancestors()
            .map(|a| a.join("keywardend"))
            .find(|p| p.is_file())
        else {
            eprintln!("пропуск: нет keywardend рядом с тестом (cargo build -p keywarden-daemon)");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| {
            let p = dir.path().join(name);
            std::fs::create_dir_all(&p).unwrap();
            p
        };
        // SAFETY: единственный тест этого файла, который трогает окружение; потоков ещё нет
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", at("run"));
            std::env::set_var("XDG_CONFIG_HOME", at("config"));
            std::env::set_var("XDG_DATA_HOME", at("data"));
            std::env::set_var("XDG_STATE_HOME", at("state"));
            std::env::set_var("HOME", at("home"));
            std::env::remove_var("DBUS_SESSION_BUS_ADDRESS");
            std::env::remove_var("KEYWARDEN_PROFILE");
        }
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(at("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let main_db = dir.path().join("main.kdbx");
        std::fs::create_dir_all(at("config").join("keywarden")).unwrap();
        std::fs::write(
            at("config").join("keywarden").join("config.toml"),
            format!(
                // окно согласия в тесте заменено командой «разрешить один раз»
                "database = {:?}\ntray = false\nssh_agent = false\ncheck_updates = false\n\
                 wallet_spend_auth = false\nconfirm_command = [\"sh\", \"-c\", \"exit 10\", \"sh\"]\n",
                main_db.display().to_string()
            ),
        )
        .unwrap();
        ensure_profile().unwrap();
        let spawn = |args: &[&str]| {
            Command::new(&daemon)
                .args(args)
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap()
        };
        let _daemons = Daemons(vec![spawn(&[]), spawn(&["--profile", OWN])]);
        for p in [None, Some(OWN)] {
            for _ in 0..100 {
                if client::blocking_on(p, &Request::Ping).is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        let create = |p: Option<&str>, path: &std::path::Path, password: &str| {
            let r = call(
                p,
                Request::Create {
                    path: path.display().to_string(),
                    password: Some(password.into()),
                    keyfile: None,
                    yubikey: None,
                    cipher: Default::default(),
                },
            );
            assert!(matches!(r, Response::Ok), "{r:?}");
        };
        create(None, &main_db, "main-pass-1");
        create(Some(OWN), &own_db(), "own-pass-12");
        add(Some(OWN), "Первый", ABANDON);
        add(Some(OWN), "Второй", LEGAL);
        // тот же кошелёк под другим названием уже есть в базе Keywarden
        add(None, "Старый", ABANDON);

        // неверный пароль источника: ничего не переносится
        assert!(copy_wallets(Some(OWN), None, &"не тот".into()).is_err());
        assert_eq!(
            copy_wallets(Some(OWN), None, &"own-pass-12".into()),
            Ok((1, 1))
        );
        assert_eq!(
            copy_wallets(Some(OWN), None, &"own-pass-12".into()),
            Ok((0, 2))
        );
        // источник закрыт: перенос открывает его сам тем же паролем
        call(Some(OWN), Request::Lock);
        assert_eq!(
            copy_wallets(Some(OWN), None, &"own-pass-12".into()),
            Ok((0, 2))
        );

        // фраза второго кошелька доехала целиком
        call(
            None,
            Request::Elevate {
                pin: None,
                key: Some(KeySpec {
                    password: Some("main-pass-1".into()),
                    ..Default::default()
                }),
            },
        );
        let Response::Entries { entries } = call(
            None,
            Request::Search {
                query: "Второй".into(),
                limit: 10,
                filter: Default::default(),
            },
        ) else {
            panic!()
        };
        assert_eq!(entries.len(), 1);
        let Response::Entry { entry } = call(
            None,
            Request::Get {
                id: entries[0].id.clone(),
                reveal: true,
            },
        ) else {
            panic!()
        };
        let seed = entry.fields.iter().find(|f| f.name == "Seed").unwrap();
        assert_eq!(seed.value.as_ref().unwrap().expose(), LEGAL);
        assert!(own_db().ends_with("keywarden-wallet/wallet.kdbx"));

        signed_by_the_engine(&entries[0].id);
    }

    /// Кошелёк собирает перевод, движок его проверяет и подписывает, кошелёк завершает:
    /// получается транзакция с верной подписью. Ключ при этом из движка не выходит.
    fn signed_by_the_engine(wallet: &str) {
        use crate::send::{Keys, Utxo, build, finalize, plan, recipient};
        use bitcoin::sighash::SighashCache;
        use bitcoin::{Amount, EcdsaSighashType, Transaction, TxOut};
        use keywarden_core::wallet_derive::Script;
        let Response::WalletAccount {
            xpub: Some(xpub),
            fingerprint,
            path,
            ..
        } = call(
            None,
            Request::WalletAccount {
                id: wallet.into(),
                coin: "btc".into(),
                network: "testnet".into(),
                script: "segwit".into(),
                account: 0,
            },
        )
        else {
            panic!()
        };
        let keys = Keys::new(&xpub, &fingerprint, &path, Script::Segwit, true).unwrap();
        // монета на 100 000 сат на третьем адресе приёма
        let funding = Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![],
            output: vec![TxOut {
                value: Amount::from_sat(100_000),
                script_pubkey: keys.script(0, 2).unwrap(),
            }],
        };
        let coin = Utxo {
            txid: funding.compute_txid(),
            vout: 0,
            value: 100_000,
            chain: 0,
            index: 2,
        };
        let to = recipient(
            "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx",
            keywarden_core::wallet_derive::Coin::Btc,
            true,
        )
        .unwrap();
        let change = keys.script(1, 0).unwrap();
        let p = plan(
            std::slice::from_ref(&coin),
            Script::Segwit,
            &to,
            &change,
            Some(40_000),
            2.0,
            546,
        )
        .unwrap();
        assert!(p.change > 0);
        let previous = std::collections::HashMap::from([(coin.txid, funding.clone())]);
        let psbt = build(&p, &keys, to, 0, &previous).unwrap();
        let Response::WalletSigned { psbt: signed } = call(
            None,
            Request::WalletSign {
                id: wallet.into(),
                coin: "btc".into(),
                network: "testnet".into(),
                psbt: psbt.to_string(),
            },
        ) else {
            panic!()
        };
        let tx = finalize(signed.parse().unwrap(), Script::Segwit).unwrap();
        assert_eq!(tx.input[0].witness.len(), 2);
        // подпись проходит проверку: такую транзакцию сеть примет
        let witness: Vec<&[u8]> = tx.input[0].witness.iter().collect();
        let sig = bitcoin::ecdsa::Signature::from_slice(witness[0]).unwrap();
        let key = bitcoin::secp256k1::PublicKey::from_slice(witness[1]).unwrap();
        let hash = SighashCache::new(&tx)
            .p2wpkh_signature_hash(
                0,
                &funding.output[0].script_pubkey,
                Amount::from_sat(100_000),
                EcdsaSighashType::All,
            )
            .unwrap();
        bitcoin::secp256k1::Secp256k1::verification_only()
            .verify_ecdsa(
                &bitcoin::secp256k1::Message::from(hash),
                &sig.signature,
                &key,
            )
            .unwrap();
        assert_eq!(
            tx.output.iter().map(|o| o.value.to_sat()).sum::<u64>() + p.fee,
            100_000
        );
    }
}
