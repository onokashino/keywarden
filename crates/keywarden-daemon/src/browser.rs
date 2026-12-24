//! Канал расширения браузера.
//!
//! - Ассоциация: открытый ключ расширения попадает в custom data базы только после подтверждения
//!   пользователем; там же ключ демона. Оба синхронизируются вместе с базой.
//! - Каждый запрос зашифрован crypto_box; повтор старого nonce отвергается.
//! - Пароль выдаётся только странице, адрес которой совпадает с записью (eTLD+1 по PSL), и только
//!   после разрешения сайта: «всегда» запоминается в записи (`keywarden.browser.allow`).

use crate::confirm::{Decision, Prompt};
use crate::state::{Daemon, Reply, blocking, model_err};
use keepass::Database;
use keepass::db::{CustomDataItem, CustomDataValue, EntryRef, Times, fields};
use keywarden_core::generator;
use keywarden_core::ipc::{ErrorCode, Response};
use keywarden_core::model::{self, EntryKind, EntryPatch, FieldSet, ModelError};
use keywarden_core::passkey;
use keywarden_core::totp::Totp;
use keywarden_ext::protocol::{
    self, BrowserReply, BrowserRequest, Folder, ItemField, ItemView, Keypair, Login, Outer,
    OuterReply, Template, TemplateField,
};
use keywarden_ext::urls::{Equivalents, MATCH_FIELD, Match, site_of, url_matches_with};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

const SERVER_KEY: &str = "keywarden.browser.server_key";
const CLIENT_PREFIX: &str = "keywarden.browser.client.";
pub const ALLOW_KEY: &str = "keywarden.browser.allow";
const BROWSER_GROUP: &str = "Из браузера";

/// Последние nonce: защита от повторной отправки перехваченного сообщения.
static SEEN: Mutex<(BTreeSet<String>, VecDeque<String>)> =
    Mutex::new((BTreeSet::new(), VecDeque::new()));

fn custom_str(db_item: Option<&CustomDataItem>) -> Option<String> {
    match db_item?.value.as_ref()? {
        CustomDataValue::String(s) => Some(s.clone()),
        CustomDataValue::Binary(_) => None,
    }
}

fn set_custom(
    map: &mut std::collections::HashMap<String, CustomDataItem>,
    key: &str,
    value: String,
) {
    map.insert(
        key.into(),
        CustomDataItem {
            value: Some(CustomDataValue::String(value)),
            last_modification_time: Some(Times::now()),
        },
    );
}

fn err(code: &str, message: impl Into<String>) -> OuterReply {
    OuterReply::Error {
        code: code.into(),
        message: message.into(),
    }
}

impl Daemon {
    pub async fn browser(self: &Arc<Self>, message: serde_json::Value) -> serde_json::Value {
        let reply = match serde_json::from_value::<Outer>(message) {
            Ok(Outer::Associate {
                client_id,
                client_public,
                name,
            }) => self.associate(client_id, client_public, name).await,
            Ok(Outer::Encrypted {
                client_id,
                nonce,
                message,
            }) => self.encrypted(client_id, nonce, message).await,
            Ok(Outer::OpenUnlock) => {
                // браузер ответа не ждёт: окно (одно на всех просящих) открывается в фоне
                let daemon = self.clone();
                tokio::spawn(async move {
                    let reason = tr!("Браузер просит открыть хранилище").to_string();
                    crate::gate::unlock(&daemon, reason, std::time::Duration::from_secs(120)).await;
                });
                OuterReply::Ok
            }
            Ok(Outer::Theme) => {
                let (mode, colors) = keywarden_core::theme::active_colors()
                    .unwrap_or_else(|| ("dark".into(), Default::default()));
                OuterReply::Theme { mode, colors }
            }
            Err(e) => err("invalid", tr!("неверное сообщение: {e}", e = e)),
        };
        serde_json::to_value(reply).expect("сериализуется")
    }

    async fn associate(
        &self,
        client_id: String,
        client_public: String,
        name: String,
    ) -> OuterReply {
        if client_id.is_empty()
            || client_id.len() > 64
            || !client_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return err("invalid", tr!("неверный client_id"));
        }
        if data_encoding::BASE64
            .decode(client_public.as_bytes())
            .map(|k| k.len())
            != Ok(32)
        {
            return err("invalid", tr!("неверный открытый ключ"));
        }
        if !self.is_unlocked() {
            return err("locked", tr!("база заблокирована"));
        }
        let name = name.chars().take(60).collect::<String>();
        let prompt = Prompt {
            title: tr!("Подключить расширение браузера?").into(),
            text: tr!(
                "«{name}» просит доступ к Keywarden. Разрешайте, только если вы сами только что нажали «Подключить» в расширении.",
                name = name
            ),
            reason: None,
            allow_always: false,
            always_minutes: None,
            queued: 0,
        };
        if self.ask(prompt).await == Decision::Deny {
            return err("denied", tr!("пользователь отказал в подключении"));
        }
        let res = self
            .mutate(move |db| {
                let server = match custom_str(db.meta.custom_data.get(SERVER_KEY)) {
                    Some(s) => Keypair::from_secret_b64(&s).map_err(ModelError::BadId)?,
                    None => {
                        let kp = Keypair::generate();
                        set_custom(&mut db.meta.custom_data, SERVER_KEY, kp.secret_b64());
                        kp
                    }
                };
                set_custom(
                    &mut db.meta.custom_data,
                    &format!("{CLIENT_PREFIX}{client_id}"),
                    format!("{client_public}\t{name}"),
                );
                Ok(server.public_b64())
            })
            .await;
        match res {
            Ok(server_public) => OuterReply::Associated { server_public },
            Err(r) => err("internal", response_text(&r)),
        }
    }

    async fn encrypted(&self, client_id: String, nonce: String, message: String) -> OuterReply {
        // ключи берём из базы: пока она заблокирована, расширению нечего ответить
        let keys = self.read(|db| {
            let client = custom_str(
                db.meta
                    .custom_data
                    .get(&format!("{CLIENT_PREFIX}{client_id}")),
            );
            let server = custom_str(db.meta.custom_data.get(SERVER_KEY));
            Ok((
                client.and_then(|c| c.split('\t').next().map(str::to_string)),
                server,
            ))
        });
        let (client_pub, server_secret) = match keys {
            Ok((Some(c), Some(s))) => (c, s),
            Ok(_) => {
                return err(
                    "not_associated",
                    tr!("расширение не подключено к этой базе"),
                );
            }
            Err(_) => return err("locked", tr!("база заблокирована")),
        };
        {
            let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
            if !seen.0.insert(nonce.clone()) {
                return err("replay", tr!("повторное сообщение"));
            }
            seen.1.push_back(nonce.clone());
            if seen.1.len() > 4096 {
                let old = seen.1.pop_front().expect("не пусто");
                seen.0.remove(&old);
            }
        }
        let plain = match protocol::open(&nonce, &message, &client_pub, &server_secret) {
            Ok(p) => p,
            Err(e) => return err("crypto", e),
        };
        let reply = match serde_json::from_slice::<BrowserRequest>(&plain) {
            Ok(req) => self.browser_request(req).await,
            Err(e) => BrowserReply::Error {
                code: "invalid".into(),
                message: tr!("неверный запрос: {e}", e = e),
            },
        };
        let json = serde_json::to_vec(&reply).expect("сериализуется");
        match protocol::seal(&json, &client_pub, &server_secret) {
            Ok((nonce, message)) => OuterReply::Encrypted { nonce, message },
            Err(e) => err("crypto", e),
        }
    }

    async fn browser_request(&self, req: BrowserRequest) -> BrowserReply {
        // значок, меню под полями и проверка сохранения опрашивают базу сами
        if matches!(
            req,
            BrowserRequest::Fill { quiet: false, .. }
                | BrowserRequest::DataFill { .. }
                | BrowserRequest::Save { .. }
                | BrowserRequest::Generate { .. }
                | BrowserRequest::PasskeyCreate { .. }
                | BrowserRequest::PasskeyGet { .. }
                | BrowserRequest::Search { .. }
                | BrowserRequest::Item { .. }
                | BrowserRequest::Copy { .. }
                | BrowserRequest::CopyText { .. }
                | BrowserRequest::Reveal { .. }
                | BrowserRequest::Edit { .. }
                | BrowserRequest::Delete { .. }
        ) {
            self.touch_activity();
        }
        let res: Reply<BrowserReply> = async {
            Ok(match req {
                BrowserRequest::Status => BrowserReply::Status {
                    locked: !self.is_unlocked(),
                },
                BrowserRequest::Generate { options, rules } => {
                    let mut o: generator::Generate = match options {
                        Some(v) => serde_json::from_value(v)
                            .map_err(|e| Response::error(ErrorCode::Invalid, e.to_string()))?,
                        None => Default::default(),
                    };
                    if let Some(r) = rules {
                        o = site_rules(o, &r);
                    }
                    let g = generator::generate(&o);
                    BrowserReply::Generated {
                        password: g.value.expose().to_string(),
                        entropy: g.entropy_bits,
                    }
                }
                BrowserRequest::Delete { id } => {
                    let wallet = self.read(|db| {
                        Ok(model::kind_of(&entry(db, &id)?) == EntryKind::CryptoWallet)
                    })?;
                    if wallet {
                        return Err(Response::error(
                            ErrorCode::Invalid,
                            tr!("кошелёк удаляется только в приложении"),
                        ));
                    }
                    // в корзину, а не насовсем: вернуть можно в приложении
                    self.mutate(|db| model::delete_entry(db, &id)).await?;
                    BrowserReply::Done
                }
                BrowserRequest::Lock => {
                    self.lock("из расширения браузера").await;
                    BrowserReply::Done
                }
                BrowserRequest::Facets => self.read(|db| {
                    Ok(BrowserReply::Facets {
                        folders: model::groups(db)
                            .into_iter()
                            .filter(|g| !g.is_recycle_bin && g.parent.is_some())
                            .map(|g| Folder {
                                id: g.id,
                                name: g.name,
                                depth: g.depth.saturating_sub(1),
                                count: g.entries,
                            })
                            .collect(),
                        tags: model::tags(db),
                    })
                })?,
                BrowserRequest::Search { query, filter } => BrowserReply::Logins {
                    logins: self.read(|db| {
                        let filter: keywarden_core::search::Filter = filter
                            .and_then(|f| serde_json::from_value(f).ok())
                            .unwrap_or_default();
                        Ok(
                            keywarden_core::search::search_filtered(db, &query, 200, &filter)
                                .into_iter()
                                // в браузере с ключами и серверами SSH делать нечего
                                .filter(|s| {
                                    !matches!(s.kind, EntryKind::SshKey | EntryKind::SshHost)
                                })
                                .map(|s| Login {
                                    id: s.id,
                                    title: s.title,
                                    username: s.username,
                                    group: s.group,
                                    has_otp: s.has_otp,
                                    url: s.url,
                                    kind: kind_name(s.kind),
                                })
                                .collect(),
                        )
                    })?,
                },
                BrowserRequest::Item { id } => BrowserReply::Item {
                    item: Box::new(self.read(|db| {
                        let e = entry(db, &id)?;
                        let s = model::summary(&e);
                        let wallet = s.kind == EntryKind::CryptoWallet;
                        Ok(ItemView {
                            kind: kind_name(s.kind),
                            addresses: if wallet {
                                keywarden_core::wallet::parse_addresses(
                                    e.get(keywarden_core::wallet::ADDRESSES).unwrap_or_default(),
                                )
                            } else {
                                vec![]
                            },
                            has_password: !wallet
                                && e.get(fields::PASSWORD).is_some_and(|p| !p.is_empty()),
                            notes: if wallet {
                                String::new()
                            } else {
                                e.get(fields::NOTES).unwrap_or_default().to_string()
                            },
                            totp: Totp::from_entry(&e)
                                .ok()
                                .map(|t| t.now())
                                .map(|c| (c.code, c.remaining, c.period)),
                            fields: item_fields(db, &e, s.kind),
                            tags: s.tags,
                            group_id: e.parent().id().uuid().to_string(),
                            editable: EDITABLE.contains(&s.kind),
                            id: s.id,
                            title: s.title,
                            username: s.username,
                            url: s.url,
                            group: s.group,
                        })
                    })?),
                },
                BrowserRequest::Copy { id, field } => {
                    let name = self.read(|db| shown_field(db, &id, &field))?;
                    let value = self.read(|db| crate::state::copy_value(db, &id, &name))?;
                    self.touch_entry(&id);
                    self.to_clipboard(value).await?;
                    BrowserReply::Copied
                }
                BrowserRequest::CopyText { text } => {
                    self.to_clipboard(keywarden_core::secret::Secret::new(text))
                        .await?;
                    BrowserReply::Copied
                }
                BrowserRequest::Reveal { id, field } => {
                    let name = self.read(|db| shown_field(db, &id, &field))?;
                    let title = self.read(|db| {
                        Ok(entry(db, &id)?
                            .get(fields::TITLE)
                            .unwrap_or_default()
                            .to_string())
                    })?;
                    // значение уходит в браузер, поэтому спрашиваем каждый раз и не запоминаем
                    let prompt = Prompt {
                        title: tr!("Показать скрытое поле в браузере").to_string(),
                        text: tr!(
                            "Расширение просит показать «{field}» записи «{title}».",
                            field = name,
                            title = title
                        ),
                        reason: None,
                        allow_always: false,
                        always_minutes: None,
                        queued: 0,
                    };
                    if self.ask(prompt).await == Decision::Deny {
                        return Err(Response::error(
                            ErrorCode::Invalid,
                            tr!("пользователь отказал"),
                        ));
                    }
                    let value = self.read(|db| crate::state::copy_value(db, &id, &name))?;
                    BrowserReply::Revealed {
                        value: value.expose().to_string(),
                    }
                }
                BrowserRequest::Templates => BrowserReply::Templates {
                    kinds: model::templates()
                        .into_iter()
                        .filter(|t| EDITABLE.contains(&t.kind))
                        .map(|t| Template {
                            kind: kind_name(t.kind),
                            label: t.label,
                            fields: t
                                .fields
                                .into_iter()
                                .map(|f| TemplateField {
                                    name: f.name,
                                    label: f.label,
                                    protected: f.protected,
                                    hint: f.hint,
                                })
                                .collect(),
                        })
                        .collect(),
                },
                BrowserRequest::Edit {
                    id,
                    kind,
                    title,
                    notes,
                    group,
                    tags,
                    set,
                } => {
                    let mut patch = EntryPatch {
                        group,
                        tags,
                        ..Default::default()
                    };
                    if let Some(title) = title {
                        patch.set.push(FieldSet::new(fields::TITLE, title));
                    }
                    if let Some(notes) = notes {
                        patch.set.push(FieldSet::new(fields::NOTES, notes));
                    }
                    let id = match id {
                        Some(id) => {
                            self.read(|db| {
                                let e = entry(db, &id)?;
                                let kind = model::kind_of(&e);
                                if !EDITABLE.contains(&kind) {
                                    return Err(Response::error(
                                        ErrorCode::Invalid,
                                        tr!("эта запись правится только в приложении"),
                                    ));
                                }
                                // править можно поля шаблона и те, что в записи уже видны расширению
                                for (name, _) in &set {
                                    let known = kind.template().iter().any(|f| f.name == name)
                                        || (own_field(name) && e.fields.contains_key(name));
                                    if !known {
                                        return Err(Response::error(
                                            ErrorCode::Invalid,
                                            tr!(
                                                "поле «{name}» из расширения не правится",
                                                name = name
                                            ),
                                        ));
                                    }
                                }
                                Ok(())
                            })?;
                            patch
                                .set
                                .extend(set.into_iter().map(|(n, v)| FieldSet::new(n, v)));
                            self.mutate(|db| model::update_entry(db, &id, &patch))
                                .await?;
                            id
                        }
                        None => {
                            let kind = kind
                                .as_deref()
                                .and_then(EntryKind::parse)
                                .filter(|k| EDITABLE.contains(k))
                                .ok_or_else(|| {
                                    Response::error(
                                        ErrorCode::Invalid,
                                        tr!("такой тип записи из расширения не создаётся"),
                                    )
                                })?;
                            let template = kind.template();
                            let mut site = None;
                            for (name, value) in set {
                                if !template.iter().any(|f| f.name == name) {
                                    return Err(Response::error(
                                        ErrorCode::Invalid,
                                        tr!("поле «{name}» из расширения не правится", name = name),
                                    ));
                                }
                                if name == fields::URL {
                                    site = site_of(&value);
                                }
                                if !value.is_empty() {
                                    patch.set.push(FieldSet::new(name, value));
                                }
                            }
                            patch.kind = Some(kind);
                            self.mutate(move |db| {
                                if patch.group.is_none() {
                                    patch.group = Some(browser_group(db)?);
                                }
                                let id = model::create_entry(db, &patch)?;
                                // адрес ввёл сам пользователь в окне расширения: сайт сразу разрешён
                                if let Some(site) = &site {
                                    allow_site(db, &id, site);
                                }
                                Ok(id)
                            })
                            .await?
                        }
                    };
                    BrowserReply::Saved { id }
                }
                BrowserRequest::GetLogins { url } => {
                    // настройки берутся до чтения базы: оба под одной блокировкой демона
                    let eq = self.equivalents();
                    BrowserReply::Logins {
                        logins: self.read(|db| Ok(logins_for(db, &url, &eq)))?,
                    }
                }
                BrowserRequest::DataList { kind } => BrowserReply::Logins {
                    logins: self.read(|db| Ok(data_list(db, &kind)))?,
                },
                BrowserRequest::DataFill { id, url } => BrowserReply::Data {
                    fields: self.allowed_data(&id, &url).await?,
                },
                BrowserRequest::Fill {
                    id,
                    url,
                    quiet,
                    extra,
                } => {
                    let e = self.allowed_entry(&id, &url, quiet).await?;
                    let extra = if extra.is_empty() {
                        Vec::new()
                    } else {
                        self.read(|db| {
                            let e = entry(db, &id)?;
                            let own: Vec<(String, String)> = e
                                .fields
                                .iter()
                                .filter(|(k, v)| own_field(k) && !v.is_protected())
                                .map(|(k, v)| (k.clone(), model::resolve(db, &e, v.get())))
                                .collect();
                            Ok(pick_extra(&own, &extra))
                        })?
                    };
                    BrowserReply::Credentials {
                        username: e.0,
                        password: e.1,
                        extra,
                    }
                }
                BrowserRequest::Totp { id, url } => {
                    self.allowed_entry(&id, &url, false).await?;
                    let code = self.read(|db| {
                        let e = entry(db, &id)?;
                        Totp::from_entry(&e)
                            .map(|t| t.now())
                            .map_err(|e| Response::error(ErrorCode::NotFound, e.to_string()))
                    })?;
                    BrowserReply::Totp {
                        code: code.code,
                        remaining: code.remaining,
                    }
                }
                BrowserRequest::CheckSave {
                    url,
                    username,
                    password,
                } => {
                    let eq = self.equivalents();
                    self.read(|db| {
                        // как при заполнении: только логины и значения со ссылками {REF:...}
                        // подставленными, иначе пароль-ссылка вечно «изменился», а пароль
                        // мог бы записаться в запись ключа доступа
                        let get = |e: &EntryRef<'_>, name: &str| {
                            model::resolve(db, e, e.get(name).unwrap_or_default())
                        };
                        let same_user: Vec<_> = matching(db, &url, &eq)
                            .into_iter()
                            .filter(|e| model::kind_of(e) == EntryKind::Login)
                            .filter(|e| get(e, fields::USERNAME).eq_ignore_ascii_case(&username))
                            .collect();
                        Ok(match same_user.first() {
                            None => BrowserReply::SaveCheck {
                                state: "new".into(),
                                id: None,
                            },
                            Some(e) if get(e, fields::PASSWORD) == password => {
                                BrowserReply::SaveCheck {
                                    state: "same".into(),
                                    id: None,
                                }
                            }
                            Some(e) => BrowserReply::SaveCheck {
                                state: "changed".into(),
                                id: Some(e.id().uuid().to_string()),
                            },
                        })
                    })?
                }
                BrowserRequest::PasskeyCreate { url, options } => {
                    self.passkey_create(&url, &options).await?
                }
                BrowserRequest::PasskeyList { url, options } => {
                    let rp = passkey::assertion_rp_id(&options, &url).map_err(pk_err)?;
                    let allowed = passkey::allowed_ids(&options);
                    let candidates = self.read(|db| Ok(passkeys_for(db, &rp, &allowed)))?;
                    BrowserReply::Passkeys { candidates }
                }
                BrowserRequest::PasskeyGet { url, options, id } => {
                    let stored = self.read(|db| stored_passkey(&entry(db, &id)?))?;
                    let rp = passkey::assertion_rp_id(&options, &url).map_err(pk_err)?;
                    if stored.rp_id != rp {
                        return Err(Response::error(
                            ErrorCode::Invalid,
                            tr!("ключ от другого сайта"),
                        ));
                    }
                    let prompt = Prompt {
                        title: tr!("Вход на {rp} с ключом доступа", rp = rp),
                        text: tr!(
                            "Войти как «{name}»?",
                            name = if stored.username.is_empty() {
                                tr!("без имени")
                            } else {
                                &stored.username
                            }
                        ),
                        reason: None,
                        allow_always: false,
                        always_minutes: None,
                        queued: 0,
                    };
                    if self.ask(prompt).await == Decision::Deny {
                        return Err(Response::error(
                            ErrorCode::Invalid,
                            tr!("NotAllowedError: пользователь отказал"),
                        ));
                    }
                    BrowserReply::Passkey {
                        credential: passkey::assert(&stored, &options, &url).map_err(pk_err)?,
                    }
                }
                BrowserRequest::Strength { password, hints } => {
                    // zxcvbn на очень длинной строке медленный, а длиннее уже не слабее
                    let short: String = password.chars().take(256).collect();
                    let hints: Vec<String> = hints
                        .iter()
                        .take(5)
                        .map(|h| h.chars().take(100).collect())
                        .collect();
                    let hints: Vec<&str> = hints.iter().map(String::as_str).collect();
                    let reused =
                        self.read(|db| Ok(model::same_password(db, &password, None).len()))?;
                    // утечки только с разрешения пользователя: наружу уходят 5 символов SHA-1
                    let breached = if self.config().notify_breaches {
                        crate::health::breach_count(&password).await.ok()
                    } else {
                        None
                    };
                    BrowserReply::Strength {
                        score: keywarden_core::health::strength(&short, &hints),
                        reused,
                        breached,
                    }
                }
                BrowserRequest::CheckData { url, kind, fields } => {
                    let kind = data_kind(&kind)?;
                    secure_page(&url)?;
                    let set = data_fields(kind, &fields)?;
                    self.read(|db| {
                        Ok(match same_data(db, kind, &set) {
                            None => BrowserReply::SaveCheck {
                                state: "new".into(),
                                id: None,
                            },
                            Some((id, true)) => BrowserReply::SaveCheck {
                                state: "same".into(),
                                id: Some(id),
                            },
                            Some((id, false)) => BrowserReply::SaveCheck {
                                state: "changed".into(),
                                id: Some(id),
                            },
                        })
                    })?
                }
                BrowserRequest::SaveData {
                    url,
                    kind,
                    fields,
                    update_id,
                } => {
                    let kind = data_kind(&kind)?;
                    let page = secure_page(&url)?;
                    let set = data_fields(kind, &fields)?;
                    let site = site_of(page.as_str()).unwrap_or_default();
                    let mut patch = EntryPatch {
                        set: set
                            .iter()
                            .map(|(n, v)| FieldSet::new(*n, v.clone()))
                            .collect(),
                        ..Default::default()
                    };
                    let id = match update_id {
                        Some(id) => {
                            // дописывать можно только запись того же типа
                            self.read(|db| {
                                if model::kind_of(&entry(db, &id)?) == kind {
                                    Ok(())
                                } else {
                                    Err(Response::error(
                                        ErrorCode::Invalid,
                                        tr!("эта запись не карта и не личные данные"),
                                    ))
                                }
                            })?;
                            self.mutate(|db| model::update_entry(db, &id, &patch))
                                .await?;
                            id
                        }
                        None => {
                            patch.kind = Some(kind);
                            patch
                                .set
                                .push(FieldSet::new(fields::TITLE, data_title(kind, &set, &site)));
                            self.mutate(move |db| {
                                patch.group = Some(browser_group(db)?);
                                let id = model::create_entry(db, &patch)?;
                                // человек только что ввёл эти данные на этом сайте
                                allow_site(db, &id, &site);
                                Ok(id)
                            })
                            .await?
                        }
                    };
                    BrowserReply::Saved { id }
                }
                BrowserRequest::OtpFromImage { url, image, id } => {
                    self.otp_from_image(&url, &image, id).await?
                }
                BrowserRequest::Save {
                    url,
                    username,
                    password,
                    title,
                    update_id,
                } => {
                    let site = site_of(&url).ok_or_else(|| {
                        Response::error(ErrorCode::Invalid, tr!("неверный адрес страницы"))
                    })?;
                    let id = match update_id {
                        Some(id) => {
                            // обновлять можно только запись этого же сайта
                            let eq = self.equivalents();
                            self.read(|db| {
                                if entry_matches(&entry(db, &id)?, &url, &eq) {
                                    Ok(())
                                } else {
                                    Err(Response::error(
                                        ErrorCode::Invalid,
                                        tr!("запись от другого сайта"),
                                    ))
                                }
                            })?;
                            let patch = EntryPatch {
                                set: vec![FieldSet::new("Password", password)],
                                ..Default::default()
                            };
                            self.mutate(|db| model::update_entry(db, &id, &patch))
                                .await?;
                            id
                        }
                        None => {
                            let origin = url::Url::parse(&url)
                                .map(|u| u.origin().ascii_serialization())
                                .unwrap_or_else(|_| format!("https://{site}"));
                            self.mutate(move |db| {
                                let group = browser_group(db)?;
                                let id = model::create_entry(
                                    db,
                                    &EntryPatch {
                                        kind: Some(EntryKind::Login),
                                        group: Some(group),
                                        set: vec![
                                            FieldSet::new(
                                                "Title",
                                                title.unwrap_or_else(|| site.clone()),
                                            ),
                                            FieldSet::new("UserName", username),
                                            FieldSet::new("Password", password),
                                            FieldSet::new("URL", origin),
                                        ],
                                        ..Default::default()
                                    },
                                )?;
                                allow_site(db, &id, &site);
                                Ok(id)
                            })
                            .await?
                        }
                    };
                    BrowserReply::Saved { id }
                }
            })
        }
        .await;
        res.unwrap_or_else(|r| match r {
            Response::Error { code, message } => BrowserReply::Error {
                code: serde_json::to_value(code)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default(),
                message,
            },
            _ => BrowserReply::Error {
                code: "internal".into(),
                message: String::new(),
            },
        })
    }

    /// Проверка адреса и разрешения сайта; возвращает логин и пароль.
    async fn allowed_entry(&self, id: &str, url: &str, quiet: bool) -> Reply<(String, String)> {
        let site = site_of(url)
            .ok_or_else(|| Response::error(ErrorCode::Invalid, tr!("неверный адрес страницы")))?;
        let eq = self.equivalents();
        let (title, username, password, allowed) = self.read(|db| {
            let e = entry(db, id)?;
            if !entry_matches(&e, url, &eq) {
                return Err(Response::error(
                    ErrorCode::Invalid,
                    tr!("запись не для сайта {site}", site = site),
                ));
            }
            let allow = custom_str(e.custom_data.get(ALLOW_KEY)).unwrap_or_default();
            Ok((
                e.get(fields::TITLE).unwrap_or_default().to_string(),
                // ссылки {REF:...} подставляются, как при копировании
                model::resolve(db, &e, e.get(fields::USERNAME).unwrap_or_default()),
                model::resolve(db, &e, e.get(fields::PASSWORD).unwrap_or_default()),
                allow.lines().any(|h| h == site),
            ))
        })?;
        if !allowed && quiet {
            return Err(Response::error(
                ErrorCode::Invalid,
                tr!("сайт ещё не разрешён для этой записи"),
            ));
        }
        if !allowed {
            let prompt = Prompt {
                title: tr!("Сайт {site} просит пароль", site = site),
                text: tr!(
                    "Заполнить «{title}»{user} на {site}?",
                    title = title,
                    user = if username.is_empty() {
                        String::new()
                    } else {
                        format!(" ({username})")
                    },
                    site = site
                ),
                reason: None,
                allow_always: true,
                always_minutes: None,
                queued: 0,
            };
            match self.ask(prompt).await {
                Decision::Deny => {
                    return Err(Response::error(
                        ErrorCode::Invalid,
                        tr!("пользователь отказал"),
                    ));
                }
                Decision::Once => {}
                Decision::Always => {
                    let (id, site) = (id.to_string(), site.clone());
                    self.mutate(move |db| {
                        allow_site(db, &id, &site);
                        Ok(())
                    })
                    .await?;
                }
            }
        }
        Ok((username, password))
    }

    /// Карта или личные данные для страницы: только https (или этот же компьютер) и только
    /// после согласия пользователя для этого сайта.
    async fn allowed_data(&self, id: &str, url: &str) -> Reply<BTreeMap<String, String>> {
        let page = secure_page(url)?;
        // с портом, как у логинов: разрешение для localhost:3000 не отдаёт карту службе на :8080
        let site = site_of(page.as_str()).unwrap_or_default();
        let (kind, title, data, allowed) = self.read(|db| {
            let e = entry(db, id)?;
            let kind = model::kind_of(&e);
            let data = match kind {
                EntryKind::Card => card_data(db, &e),
                EntryKind::Identity => identity_data(db, &e),
                _ => {
                    return Err(Response::error(
                        ErrorCode::Invalid,
                        tr!("эта запись не карта и не личные данные"),
                    ));
                }
            };
            let allow = custom_str(e.custom_data.get(ALLOW_KEY)).unwrap_or_default();
            Ok((
                kind,
                e.get(fields::TITLE).unwrap_or_default().to_string(),
                data,
                allow.lines().any(|h| h == site),
            ))
        })?;
        if !allowed {
            let prompt = Prompt {
                title: if kind == EntryKind::Card {
                    tr!("Сайт {site} просит данные карты", site = site)
                } else {
                    tr!("Сайт {site} просит личные данные", site = site)
                },
                text: tr!("Заполнить «{title}» на {site}?", title = title, site = site),
                reason: None,
                allow_always: true,
                always_minutes: None,
                queued: 0,
            };
            match self.ask(prompt).await {
                Decision::Deny => {
                    return Err(Response::error(
                        ErrorCode::Invalid,
                        tr!("пользователь отказал"),
                    ));
                }
                Decision::Once => {}
                Decision::Always => {
                    let (id, site) = (id.to_string(), site.clone());
                    self.mutate(move |db| {
                        allow_site(db, &id, &site);
                        Ok(())
                    })
                    .await?;
                }
            }
        }
        self.touch_entry(id);
        Ok(data)
    }

    async fn passkey_create(&self, url: &str, options: &serde_json::Value) -> Reply<BrowserReply> {
        let created = passkey::register(options, url).map_err(pk_err)?;
        let field = |n: &str| {
            created
                .fields
                .iter()
                .find(|f| f.0 == n)
                .map(|f| f.1.clone())
                .unwrap_or_default()
        };
        let (rp, username) = (field(passkey::RELYING_PARTY), field(passkey::USERNAME));
        // excludeCredentials: у этого аккаунта ключ уже есть
        let exclude = options["excludeCredentials"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|c| c["id"].as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let dup = self.read(|db| {
            Ok(db.iter_all_entries().any(|e| {
                e.get(passkey::CREDENTIAL_ID)
                    .is_some_and(|c| exclude.iter().any(|x| x.trim_end_matches('=') == c))
            }))
        })?;
        if dup {
            return Err(Response::error(
                ErrorCode::Conflict,
                tr!("InvalidStateError: ключ доступа для этого аккаунта уже есть"),
            ));
        }
        let prompt = Prompt {
            title: tr!("Создать ключ доступа для {rp}?", rp = rp),
            text: tr!(
                "Сайт {rp} предлагает сохранить ключ доступа{user} в Keywarden.",
                rp = rp,
                user = if username.is_empty() {
                    String::new()
                } else {
                    tr!(" для «{username}»", username = username)
                }
            ),
            reason: None,
            allow_always: false,
            always_minutes: None,
            queued: 0,
        };
        if self.ask(prompt).await == Decision::Deny {
            return Err(Response::error(
                ErrorCode::Invalid,
                tr!("NotAllowedError: пользователь отказал"),
            ));
        }
        let title = if created.rp_name.is_empty() {
            rp.clone()
        } else {
            created.rp_name.clone()
        };
        let mut set = vec![
            FieldSet::new("Title", title),
            FieldSet::new("UserName", username),
            FieldSet::new("URL", format!("https://{rp}")),
        ];
        set.extend(created.fields.iter().map(|(n, v, p)| FieldSet {
            name: (*n).into(),
            value: v.clone().into(),
            protected: Some(*p),
        }));
        self.mutate(move |db| {
            let group = browser_group(db)?;
            model::create_entry(
                db,
                &EntryPatch {
                    kind: Some(EntryKind::Passkey),
                    group: Some(group),
                    tags: Some(vec!["Passkey".into()]),
                    set,
                    remove: vec![],
                    expires: None,
                    autotype: None,
                },
            )
        })
        .await?;
        Ok(BrowserReply::Passkey {
            credential: created.credential,
        })
    }

    async fn ask(&self, prompt: Prompt) -> Decision {
        let cmd = self.config().confirm_command;
        self.gate.ask(cmd, prompt, true).await
    }

    /// QR-код 2FA со снимка вкладки: в единственную запись входа сайта или в выбранную.
    /// Секрет остаётся в демоне: расширение узнаёт только подпись кода и запись.
    async fn otp_from_image(
        &self,
        url: &str,
        image: &str,
        id: Option<String>,
    ) -> Reply<BrowserReply> {
        let invalid = |m: &str| Response::error(ErrorCode::Invalid, m);
        let site = site_of(url).ok_or_else(|| invalid(tr!("неверный адрес страницы")))?;
        let bytes = data_encoding::BASE64
            .decode(image.as_bytes())
            .map_err(|_| invalid(tr!("снимок вкладки повреждён")))?;
        let text = blocking(move || crate::otp::scan_qr(&bytes)).await?;
        if Totp::parse(&text).is_err() || !text.trim().starts_with("otpauth://") {
            return Err(invalid(tr!("QR-код на странице не код 2FA")));
        }
        let label = otp_label(&text);
        let eq = self.equivalents();
        let candidates: Vec<Login> = self.read(|db| {
            Ok(logins_for(db, url, &eq)
                .into_iter()
                .filter(|l| l.kind == kind_name(EntryKind::Login))
                .collect())
        })?;
        let target = match id {
            // выбор из окна расширения: только из входов этого же сайта
            Some(id) => candidates
                .iter()
                .find(|l| l.id == id)
                .cloned()
                .ok_or_else(|| invalid(tr!("запись от другого сайта")))?,
            None => match candidates.as_slice() {
                [] => {
                    return Err(invalid(tr!(
                        "для этого сайта нет входа: сначала сохраните логин и пароль"
                    )));
                }
                [one] => one.clone(),
                _ => return Ok(BrowserReply::OtpChoose { label, candidates }),
            },
        };
        // чужой код молча не затираем: страница могла подсунуть свой QR-код
        let has = self.read(|db| Ok(Totp::from_entry(&entry(db, &target.id)?).is_ok()))?;
        if has {
            return Err(invalid(tr!(
                "у записи уже есть 2FA: заменить её можно только в приложении"
            )));
        }
        let prompt = Prompt {
            title: tr!("Добавить 2FA с сайта {site}?", site = site),
            text: tr!(
                "Код «{label}» с этой страницы попадёт в запись «{title}».",
                label = label,
                title = target.title
            ),
            reason: None,
            allow_always: false,
            always_minutes: None,
            queued: 0,
        };
        if self.ask(prompt).await == Decision::Deny {
            return Err(invalid(tr!("пользователь отказал")));
        }
        self.set_otp(target.id.clone(), keywarden_core::secret::Secret::new(text))
            .await?;
        Ok(BrowserReply::OtpAdded {
            id: target.id,
            title: target.title,
            label,
        })
    }

    /// Равнозначные домены из настроек этого компьютера. Не звать внутри `self.read`:
    /// настройки и база под одной блокировкой, второй захват повесит демон.
    fn equivalents(&self) -> Equivalents {
        let c = self.config();
        Equivalents::new(c.equivalent_builtin, &c.equivalent_domains)
    }
}

/// Настройки генератора под требования поля. Фраза остаётся фразой, если сайт просит только
/// минимальную длину; при любых других требованиях генерируется пароль.
fn site_rules(o: generator::Generate, r: &protocol::FieldRules) -> generator::Generate {
    use generator::Generate;
    // страница сама пишет атрибуты: длинное и бессмысленное не разбираем
    let text = |s: &str| s.chars().take(1000).collect::<String>();
    let (rules, pattern) = (text(&r.passwordrules), text(&r.pattern));
    let len = |n: Option<usize>| n.filter(|n| (1..=1000).contains(n));
    let apply = |base: &generator::PasswordOptions| {
        generator::with_rules(base, &rules, len(r.minlength), len(r.maxlength), &pattern)
    };
    match o {
        Generate::Password(p) => Generate::Password(apply(&p).unwrap_or(p)),
        Generate::Passphrase(ph)
            if rules.trim().is_empty() && pattern.trim().is_empty() && r.maxlength.is_none() =>
        {
            Generate::Passphrase(ph)
        }
        Generate::Passphrase(ph) => match apply(&Default::default()) {
            Some(p) => Generate::Password(p),
            None => Generate::Passphrase(ph),
        },
    }
}

fn pk_err(e: passkey::PasskeyError) -> Response {
    let name = match e {
        passkey::PasskeyError::Security(_) => "SecurityError",
        passkey::PasskeyError::NotSupported => "NotSupportedError",
        _ => "NotAllowedError",
    };
    Response::error(ErrorCode::Invalid, format!("{name}: {e}"))
}

fn stored_passkey(e: &EntryRef<'_>) -> Reply<passkey::Stored> {
    let get = |n: &str| e.get(n).unwrap_or_default().to_string();
    let flag = |n: &str| {
        e.get(n)
            .is_none_or(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    };
    if get(passkey::PRIVATE_KEY).is_empty() {
        return Err(Response::error(
            ErrorCode::NotFound,
            tr!("в записи нет ключа доступа"),
        ));
    }
    Ok(passkey::Stored {
        rp_id: get(passkey::RELYING_PARTY),
        credential_id: get(passkey::CREDENTIAL_ID)
            .trim_end_matches('=')
            .to_string(),
        user_handle: get(passkey::USER_HANDLE),
        username: get(passkey::USERNAME),
        private_key_pem: get(passkey::PRIVATE_KEY),
        be: flag(passkey::FLAG_BE),
        bs: flag(passkey::FLAG_BS),
    })
}

/// Ключи доступа сайта (KeePassXC: KPEX_PASSKEY_RELYING_PARTY == rpId), с учётом allowCredentials.
fn passkeys_for(db: &Database, rp_id: &str, allowed: &[String]) -> Vec<Login> {
    db.iter_all_entries()
        .filter(|e| !model::in_recycle_bin(db, e.parent().id()))
        .filter(|e| {
            e.get(passkey::RELYING_PARTY) == Some(rp_id) && e.get(passkey::PRIVATE_KEY).is_some()
        })
        .filter(|e| {
            allowed.is_empty()
                || e.get(passkey::CREDENTIAL_ID)
                    .is_some_and(|c| allowed.iter().any(|a| a == c.trim_end_matches('=')))
        })
        .map(|e| {
            let s = model::summary(&e);
            Login {
                id: s.id,
                title: s.title,
                username: e.get(passkey::USERNAME).unwrap_or(&s.username).to_string(),
                group: s.group,
                has_otp: false,
                url: s.url,
                kind: kind_name(s.kind),
            }
        })
        .collect()
}

fn kind_name(k: EntryKind) -> String {
    serde_json::to_value(k)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn response_text(r: &Response) -> String {
    match r {
        Response::Error { message, .. } => message.clone(),
        _ => String::new(),
    }
}

fn entry<'a>(db: &'a Database, id: &str) -> Reply<EntryRef<'a>> {
    let eid = model::parse_entry_id(id).map_err(model_err)?;
    db.entry(eid)
        .ok_or_else(|| model_err(ModelError::EntryNotFound))
}

/// Типы записей, которые можно завести и поправить из окна расширения.
const EDITABLE: [EntryKind; 4] = [
    EntryKind::Login,
    EntryKind::Card,
    EntryKind::Identity,
    EntryKind::Note,
];

/// Поля карточки в окне расширения сверх логина, пароля, адреса и кода: поля шаблона и свои.
/// У кошелька, ключа доступа и ключей SSH в полях лежат секреты, их расширению не показываем.
fn item_fields(db: &Database, e: &EntryRef<'_>, kind: EntryKind) -> Vec<ItemField> {
    if !EDITABLE.contains(&kind) {
        return vec![];
    }
    let template = kind.template();
    let mut names: Vec<&String> = e.fields.keys().filter(|n| own_field(n)).collect();
    let order = |n: &str| {
        template
            .iter()
            .position(|f| f.name == n)
            .unwrap_or(usize::MAX)
    };
    names.sort_by(|a, b| order(a).cmp(&order(b)).then(a.cmp(b)));
    names
        .into_iter()
        .filter_map(|name| {
            let v = &e.fields[name];
            if v.get().is_empty() {
                return None;
            }
            Some(ItemField {
                label: template
                    .iter()
                    .find(|f| f.name == name)
                    .map_or_else(|| name.clone(), |f| f.label.to_string()),
                value: (!v.is_protected()).then(|| model::resolve(db, e, v.get())),
                protected: v.is_protected(),
                name: name.clone(),
            })
        })
        .collect()
}

/// Имя поля, которое расширение вправе скопировать или показать: `username`, `password`, `totp`,
/// `notes` или `field:<имя>` для поля из карточки.
fn shown_field(db: &Database, id: &str, field: &str) -> Reply<String> {
    let e = entry(db, id)?;
    let kind = model::kind_of(&e);
    let denied = || Response::error(ErrorCode::Invalid, tr!("это поле не копируется"));
    if kind == EntryKind::CryptoWallet {
        return Err(denied());
    }
    match field.strip_prefix("field:") {
        None if matches!(field, "username" | "password" | "totp" | "notes") => {
            Ok(field.to_string())
        }
        Some(name) if item_fields(db, &e, kind).iter().any(|f| f.name == name) => {
            Ok(name.to_string())
        }
        _ => Err(denied()),
    }
}

/// Поле, которое пользователь завёл сам (фамилия, номер договора), а не служебное.
fn own_field(name: &str) -> bool {
    ![
        fields::TITLE,
        fields::USERNAME,
        fields::PASSWORD,
        fields::URL,
        fields::NOTES,
        fields::OTP,
        MATCH_FIELD,
        model::LEGACY_TOTP_SEED,
        model::LEGACY_TOTP_SETTINGS,
    ]
    .contains(&name)
        && !name.starts_with("KP2A_URL")
        && !name.starts_with(model::PASSKEY_PREFIX)
}

/// Свои поля записи для полей формы: только с приставкой `KPH:` (как в KeePassXC), имя после неё
/// сравнивается без регистра, пробелов и знаков. Без приставки сайт мог бы перебором имён
/// вытянуть любое открытое поле записи. Скрытые поля сюда не попадают.
fn pick_extra(own: &[(String, String)], wanted: &[String]) -> Vec<(String, String)> {
    let norm = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    wanted
        .iter()
        .take(40)
        .filter_map(|w| {
            let key = norm(w);
            if key.is_empty() {
                return None;
            }
            own.iter()
                .find(|(k, v)| {
                    !v.is_empty() && k.strip_prefix("KPH:").is_some_and(|n| norm(n) == key)
                })
                .map(|(_, v)| (w.clone(), v.clone()))
        })
        .collect()
}

/// Адрес записи и дополнительные адреса (KP2A_URL*, как у KeePassDX и KeePassXC).
fn entry_matches(e: &EntryRef<'_>, page: &str, eq: &Equivalents) -> bool {
    let rule = Match::parse(e.get(MATCH_FIELD).unwrap_or_default());
    e.fields.iter().any(|(k, v)| {
        (k == fields::URL || k.starts_with("KP2A_URL")) && url_matches_with(page, v.get(), rule, eq)
    })
}

fn matching<'a>(db: &'a Database, page: &str, eq: &Equivalents) -> Vec<EntryRef<'a>> {
    db.iter_all_entries()
        .filter(|e| !model::in_recycle_bin(db, e.parent().id()) && entry_matches(e, page, eq))
        .collect()
}

fn logins_for(db: &Database, page: &str, eq: &Equivalents) -> Vec<Login> {
    let mut v: Vec<Login> = matching(db, page, eq)
        .iter()
        .filter(|e| matches!(model::kind_of(e), EntryKind::Login | EntryKind::Passkey))
        .map(|e| {
            let s = model::summary(e);
            Login {
                id: s.id,
                title: s.title,
                username: s.username,
                group: s.group,
                has_otp: s.has_otp,
                url: s.url,
                kind: kind_name(s.kind),
            }
        })
        .collect();
    v.sort_by_key(|a| a.title.to_lowercase());
    v
}

/// Карты и личные данные ходят только через https (или на этом же компьютере).
fn secure_page(url: &str) -> Reply<url::Url> {
    url::Url::parse(url)
        .ok()
        .filter(|u| u.scheme() == "https" || is_loopback(u))
        .ok_or_else(|| {
            Response::error(
                ErrorCode::Invalid,
                tr!("карты и личные данные заполняются только на страницах https"),
            )
        })
}

fn data_kind(kind: &str) -> Reply<EntryKind> {
    match kind {
        "card" => Ok(EntryKind::Card),
        "identity" => Ok(EntryKind::Identity),
        _ => Err(Response::error(
            ErrorCode::Invalid,
            tr!("эта запись не карта и не личные данные"),
        )),
    }
}

/// Поля шаблона карты или личных данных из отправленной формы (ключи как токены autocomplete,
/// обратное к [`card_data`] и [`identity_data`]). CVV сохраняется, потому что он есть в шаблоне
/// карты и там скрыт, как и номер.
fn data_fields(
    kind: EntryKind,
    form: &BTreeMap<String, String>,
) -> Reply<Vec<(&'static str, String)>> {
    let get = |k: &str| {
        form.get(k)
            .map(|v| v.trim().chars().take(200).collect::<String>())
            .filter(|v| !v.is_empty())
    };
    let mut out = vec![];
    if kind == EntryKind::Card {
        let number: String = get("cc-number")
            .unwrap_or_default()
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        if !keywarden_core::card::valid_number(&number) {
            return Err(Response::error(
                ErrorCode::Invalid,
                tr!("это не номер карты"),
            ));
        }
        if let Some(name) = get("cc-name") {
            out.push(("Cardholder", name));
        }
        let expiry = get("cc-exp")
            .or_else(|| Some(format!("{}/{}", get("cc-exp-month")?, get("cc-exp-year")?)));
        if let Some((m, y)) = expiry
            .as_deref()
            .and_then(keywarden_core::card::parse_expiry)
        {
            out.push(("Expiry", format!("{m:02}/{:02}", y % 100)));
        }
        if let Some(cvv) = get("cc-csc")
            .filter(|c| (3..=4).contains(&c.len()) && c.chars().all(|x| x.is_ascii_digit()))
        {
            out.push(("CVV", cvv));
        }
        if let Some(brand) = keywarden_core::card::brand(&number) {
            out.push(("Brand", brand.to_string()));
        }
        out.push(("Card Number", number));
        return Ok(out);
    }
    for (role, name) in [
        ("given-name", "First Name"),
        ("additional-name", "Middle Name"),
        ("family-name", "Last Name"),
        ("email", "Email"),
        ("tel", "Phone"),
        ("organization", "Company"),
        ("street-address", "Address"),
        ("address-line1", "Address"),
        ("address-level2", "City"),
        ("postal-code", "Postal Code"),
        ("country", "Country"),
        ("country-name", "Country"),
    ] {
        if let Some(v) = get(role)
            && !out.iter().any(|(n, _)| *n == name)
        {
            out.push((name, v));
        }
    }
    // одно поле «Имя и фамилия»: первое слово в имя, остальное в фамилию
    if let Some(full) = get("name")
        && !out
            .iter()
            .any(|(n, _)| matches!(*n, "First Name" | "Last Name"))
    {
        let (first, last) = full.split_once(' ').unwrap_or((full.as_str(), ""));
        out.push(("First Name", first.to_string()));
        if !last.trim().is_empty() {
            out.push(("Last Name", last.trim().to_string()));
        }
    }
    // одна почта или один телефон это скорее вход или рассылка, чем анкета
    if out.len() < 2 {
        return Err(Response::error(
            ErrorCode::Invalid,
            tr!("в форме слишком мало личных данных"),
        ));
    }
    Ok(out)
}

/// Такая карта (тот же номер; у записи только с последними цифрами ещё и тот же срок) или
/// анкета (та же почта, без почты то же имя) уже есть: (id, все введённые поля совпадают).
fn same_data(db: &Database, kind: EntryKind, set: &[(&str, String)]) -> Option<(String, bool)> {
    let norm = |s: &str| s.trim().to_lowercase();
    let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
    let want = |name: &str| {
        set.iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    };
    let expiry = |s: &str| keywarden_core::card::parse_expiry(s);
    db.iter_all_entries()
        .filter(|e| !model::in_recycle_bin(db, e.parent().id()) && model::kind_of(e) == kind)
        .find_map(|e| {
            let has = |name: &str| model::resolve(db, &e, e.get(name).unwrap_or_default());
            let same = |name: &str, v: &str| match name {
                "Card Number" => digits(&has(name)) == digits(v),
                "Expiry" => expiry(&has(name)) == expiry(v),
                _ => norm(&has(name)) == norm(v),
            };
            let found = if kind == EntryKind::Card {
                let (old, new) = (digits(&has("Card Number")), digits(want("Card Number")?));
                old == new
                    || (old.len() == 4
                        && new.ends_with(&old)
                        && want("Expiry").is_some_and(|x| same("Expiry", x)))
            } else if let Some(mail) = want("Email") {
                same("Email", mail)
            } else {
                let names = ["First Name", "Last Name"];
                names.iter().any(|n| want(n).is_some())
                    && names.iter().all(|n| same(n, want(n).unwrap_or_default()))
            };
            found.then(|| {
                // тип карты Keywarden выводит из номера сам: человек его не вводил
                let all = set
                    .iter()
                    .filter(|(n, _)| *n != "Brand")
                    .all(|(n, v)| same(n, v));
                (e.id().uuid().to_string(), all)
            })
        })
}

/// Название новой записи: «Visa •• 1234», для анкеты имя или почта.
fn data_title(kind: EntryKind, set: &[(&str, String)], site: &str) -> String {
    let get = |name: &str| {
        set.iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    if kind == EntryKind::Card {
        let number = get("Card Number");
        let last: String = number
            .chars()
            .skip(number.len().saturating_sub(4))
            .collect();
        let brand = get("Brand");
        let brand = if brand.is_empty() {
            tr!("Карта").to_string()
        } else {
            brand
        };
        return format!("{brand} •• {last}");
    }
    let name = format!("{} {}", get("First Name"), get("Last Name"));
    [name.trim().to_string(), get("Email"), site.to_string()]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

/// Подпись кода из otpauth://totp/Издатель:аккаунт?issuer=… без секрета.
fn otp_label(uri: &str) -> String {
    let Ok(u) = url::Url::parse(uri.trim()) else {
        return String::new();
    };
    let path: String = url::form_urlencoded::parse(
        format!("l={}", u.path().trim_start_matches('/').replace('&', "%26")).as_bytes(),
    )
    .map(|(_, v)| v.into_owned())
    .collect();
    let issuer = u
        .query_pairs()
        .find(|(k, _)| k == "issuer")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    let label = match (path.is_empty(), issuer.is_empty()) {
        (true, _) => issuer,
        (false, false) if !path.contains(':') => format!("{issuer}:{path}"),
        _ => path,
    };
    label.chars().take(100).collect()
}

fn is_loopback(u: &url::Url) -> bool {
    match u.host() {
        Some(url::Host::Domain(d)) => d == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Карты или личные данные для меню под полем: название и подпись без секретов
/// (у карты последние четыре цифры и срок).
fn data_list(db: &Database, kind: &str) -> Vec<Login> {
    let want = match kind {
        "card" => EntryKind::Card,
        "identity" => EntryKind::Identity,
        _ => return vec![],
    };
    let mut v: Vec<Login> = db
        .iter_all_entries()
        .filter(|e| !model::in_recycle_bin(db, e.parent().id()) && model::kind_of(e) == want)
        .map(|e| {
            let s = model::summary(&e);
            let sub = if want == EntryKind::Card {
                let d = card_data(db, &e);
                let num = d.get("cc-number").map(String::as_str).unwrap_or_default();
                let last: String = num
                    .chars()
                    .skip(num.chars().count().saturating_sub(4))
                    .collect();
                [
                    (!last.is_empty()).then(|| format!("•• {last}")),
                    e.get("Expiry")
                        .filter(|x| !x.is_empty())
                        .map(str::to_string),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ")
            } else {
                let d = identity_data(db, &e);
                d.get("name")
                    .or(d.get("email"))
                    .cloned()
                    .unwrap_or_default()
            };
            Login {
                id: s.id,
                title: s.title,
                username: sub,
                group: s.group,
                has_otp: false,
                url: String::new(),
                kind: kind_name(s.kind),
            }
        })
        .collect();
    v.sort_by_key(|a| a.title.to_lowercase());
    v
}

fn put(out: &mut BTreeMap<String, String>, key: &str, value: String) {
    let value = value.trim().to_string();
    if !value.is_empty() {
        out.insert(key.into(), value);
    }
}

fn card_data(db: &Database, e: &EntryRef<'_>) -> BTreeMap<String, String> {
    let get = |n: &str| model::resolve(db, e, e.get(n).unwrap_or_default());
    let mut out = BTreeMap::new();
    put(&mut out, "cc-name", get("Cardholder"));
    put(
        &mut out,
        "cc-number",
        get("Card Number")
            .chars()
            .filter(char::is_ascii_digit)
            .collect(),
    );
    put(&mut out, "cc-csc", get("CVV"));
    if let Some((m, y)) = keywarden_core::card::parse_expiry(&get("Expiry")) {
        put(&mut out, "cc-exp-month", format!("{m:02}"));
        put(&mut out, "cc-exp-year", y.to_string());
    }
    out
}

fn identity_data(db: &Database, e: &EntryRef<'_>) -> BTreeMap<String, String> {
    let get = |n: &str| model::resolve(db, e, e.get(n).unwrap_or_default());
    let mut out = BTreeMap::new();
    let (first, middle, last) = (get("First Name"), get("Middle Name"), get("Last Name"));
    let full = [first.trim(), middle.trim(), last.trim()]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    put(&mut out, "name", full);
    put(&mut out, "given-name", first);
    put(&mut out, "additional-name", middle);
    put(&mut out, "family-name", last);
    put(&mut out, "email", get("Email"));
    put(&mut out, "tel", get("Phone"));
    put(&mut out, "organization", get("Company"));
    put(&mut out, "street-address", get("Address"));
    put(&mut out, "address-level2", get("City"));
    put(&mut out, "postal-code", get("Postal Code"));
    put(&mut out, "country", get("Country"));
    out
}

fn allow_site(db: &mut Database, id: &str, site: &str) {
    let Ok(eid) = model::parse_entry_id(id) else {
        return;
    };
    let Some(mut e) = db.entry_mut(eid) else {
        return;
    };
    let mut hosts: Vec<String> = custom_str(e.custom_data.get(ALLOW_KEY))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    if !hosts.iter().any(|h| h == site) {
        hosts.push(site.to_string());
        set_custom(&mut e.custom_data, ALLOW_KEY, hosts.join("\n"));
    }
}

fn browser_group(db: &mut Database) -> model::Result<String> {
    if let Some(g) = db.root().groups().find(|g| g.name == BROWSER_GROUP) {
        return Ok(g.id().uuid().to_string());
    }
    model::add_group(db, None, BROWSER_GROUP)
}

#[cfg(test)]
mod tests {
    #[test]
    fn own_fields_match_form_labels_by_name() {
        let own = vec![
            ("Last Name".to_string(), "Petrov".to_string()),
            ("KPH: Last Name".to_string(), "Ivanov".to_string()),
            ("KPH: account".to_string(), "42".to_string()),
            ("Empty".to_string(), String::new()),
        ];
        let got = super::pick_extra(
            &own,
            &[
                "last_name".into(),
                "Account".into(),
                "empty".into(),
                "city".into(),
                "  ".into(),
            ],
        );
        assert_eq!(
            got,
            vec![
                ("last_name".to_string(), "Ivanov".to_string()),
                ("Account".to_string(), "42".to_string())
            ]
        );
        // служебные поля наружу не идут даже по точному имени
        for n in [
            "Password",
            "otp",
            "KP2A_URL_1",
            "KPEX_PASSKEY_PRIVATE_KEY_PEM",
            "TOTP Seed",
        ] {
            assert!(!super::own_field(n), "{n}");
        }
        assert!(super::own_field("Last Name"));
    }

    use super::*;
    use crate::config::Config;
    use keywarden_core::ipc::Request;
    use keywarden_core::vault::{Cipher, Credentials, Vault, test_kdf};
    use std::sync::Arc;

    struct Ext {
        id: String,
        kp: Keypair,
        server: Option<String>,
    }

    impl Ext {
        fn new() -> Self {
            Self {
                id: "ext-1".into(),
                kp: Keypair::generate(),
                server: None,
            }
        }
        async fn call(&self, d: &Arc<Daemon>, req: BrowserRequest) -> BrowserReply {
            let (nonce, message) = protocol::seal(
                &serde_json::to_vec(&req).unwrap(),
                self.server.as_ref().unwrap(),
                &self.kp.secret_b64(),
            )
            .unwrap();
            let msg = serde_json::to_value(Outer::Encrypted {
                client_id: self.id.clone(),
                nonce,
                message,
            })
            .unwrap();
            let Response::Browser { reply } = d.handle(Request::Browser { message: msg }).await
            else {
                panic!()
            };
            match serde_json::from_value::<OuterReply>(reply).unwrap() {
                OuterReply::Encrypted { nonce, message } => serde_json::from_slice(
                    &protocol::open(
                        &nonce,
                        &message,
                        self.server.as_ref().unwrap(),
                        &self.kp.secret_b64(),
                    )
                    .unwrap(),
                )
                .unwrap(),
                other => panic!("{other:?}"),
            }
        }
    }

    async fn daemon(dir: &std::path::Path, decision: i32) -> Arc<Daemon> {
        let db = dir.join("b.kdbx");
        let creds = Credentials {
            password: Some("pw".into()),
            keyfile: None,
            challenge: None,
        };
        let mut v = Vault::create(&db, &creds, Cipher::ChaCha20, test_kdf()).unwrap();
        v.backups.dir = dir.join("bak");
        model::create_entry(
            &mut v.db,
            &EntryPatch {
                set: vec![
                    FieldSet::new("Title", "GitHub"),
                    FieldSet::new("UserName", "octo"),
                    FieldSet::new("Password", "s3cret"),
                    FieldSet::new("URL", "https://github.com"),
                ],
                ..Default::default()
            },
        )
        .unwrap();
        v.save().unwrap();
        let cfg = Config {
            backups_dir: Some(dir.join("bak")),
            confirm_command: Some(vec![
                "sh".into(),
                "-c".into(),
                format!("exit {decision}"),
                "sh".into(),
            ]),
            ..Config::default()
        };
        let d = Daemon::new(cfg, dir.join("c.toml"));
        tokio::spawn(d.clone().saver());
        d.handle(Request::Unlock {
            path: Some(db.display().to_string()),
            password: Some("pw".into()),
            keyfile: None,
            yubikey: None,
        })
        .await;
        d
    }

    async fn associate(d: &Arc<Daemon>, ext: &mut Ext) -> OuterReply {
        let msg = serde_json::to_value(Outer::Associate {
            client_id: ext.id.clone(),
            client_public: ext.kp.public_b64(),
            name: "Firefox".into(),
        })
        .unwrap();
        let Response::Browser { reply } = d.handle(Request::Browser { message: msg }).await else {
            panic!()
        };
        let r: OuterReply = serde_json::from_value(reply).unwrap();
        if let OuterReply::Associated { server_public } = &r {
            ext.server = Some(server_public.clone());
        }
        r
    }

    #[tokio::test]
    async fn full_flow() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(dir.path(), 11).await;
        let mut ext = Ext::new();
        assert!(matches!(
            associate(&d, &mut ext).await,
            OuterReply::Associated { .. }
        ));

        let BrowserReply::Logins { logins } = ext
            .call(
                &d,
                BrowserRequest::GetLogins {
                    url: "https://github.com/login".into(),
                },
            )
            .await
        else {
            panic!()
        };
        assert_eq!(logins.len(), 1);
        assert!(
            matches!(ext.call(&d, BrowserRequest::GetLogins { url: "https://evil.com".into() }).await, BrowserReply::Logins { logins } if logins.is_empty())
        );

        let id = logins[0].id.clone();
        let r = ext
            .call(
                &d,
                BrowserRequest::Fill {
                    id: id.clone(),
                    url: "https://github.com/login".into(),
                    quiet: false,
                    extra: vec![],
                },
            )
            .await;
        assert!(
            matches!(r, BrowserReply::Credentials { ref password, .. } if password == "s3cret"),
            "{r:?}"
        );
        // чужой сайт не получает пароль даже по известному id
        let r = ext
            .call(
                &d,
                BrowserRequest::Fill {
                    id: id.clone(),
                    url: "https://evil.com".into(),
                    quiet: false,
                    extra: vec![],
                },
            )
            .await;
        assert!(matches!(r, BrowserReply::Error { .. }), "{r:?}");

        // сохранение: новая учётка и смена пароля
        let r = ext
            .call(
                &d,
                BrowserRequest::CheckSave {
                    url: "https://github.com".into(),
                    username: "octo".into(),
                    password: "new".into(),
                },
            )
            .await;
        assert!(matches!(r, BrowserReply::SaveCheck { ref state, .. } if state == "changed"));
        // пароль-ссылка сверяется подставленным, как при заполнении
        let reference = format!("{{REF:P@I:{id}}}");
        d.mutate(move |db| {
            model::create_entry(
                db,
                &EntryPatch {
                    set: vec![
                        FieldSet::new("Title", "Mirror"),
                        FieldSet::new("UserName", "mirror"),
                        FieldSet::new("Password", reference),
                        FieldSet::new("URL", "https://mirror.example"),
                    ],
                    ..Default::default()
                },
            )
        })
        .await
        .unwrap();
        let r = ext
            .call(
                &d,
                BrowserRequest::CheckSave {
                    url: "https://mirror.example".into(),
                    username: "mirror".into(),
                    password: "s3cret".into(),
                },
            )
            .await;
        assert!(
            matches!(r, BrowserReply::SaveCheck { ref state, .. } if state == "same"),
            "{r:?}"
        );
        let r = ext
            .call(
                &d,
                BrowserRequest::CheckSave {
                    url: "https://gitlab.com".into(),
                    username: "me".into(),
                    password: "x".into(),
                },
            )
            .await;
        assert!(matches!(r, BrowserReply::SaveCheck { ref state, .. } if state == "new"));
        let r = ext
            .call(
                &d,
                BrowserRequest::Save {
                    url: "https://gitlab.com/users/sign_in".into(),
                    username: "me".into(),
                    password: "x".into(),
                    title: None,
                    update_id: None,
                },
            )
            .await;
        assert!(matches!(r, BrowserReply::Saved { .. }), "{r:?}");
        let BrowserReply::Logins { logins } = ext
            .call(
                &d,
                BrowserRequest::GetLogins {
                    url: "https://gitlab.com/".into(),
                },
            )
            .await
        else {
            panic!()
        };
        assert_eq!(logins[0].group, BROWSER_GROUP);
    }

    #[tokio::test]
    async fn edit_from_the_extension_touches_only_named_and_allowed_fields() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(dir.path(), 11).await;
        let mut ext = Ext::new();
        associate(&d, &mut ext).await;
        let id = match ext
            .call(
                &d,
                BrowserRequest::Search {
                    query: "GitHub".into(),
                    filter: None,
                },
            )
            .await
        {
            BrowserReply::Logins { logins } => logins[0].id.clone(),
            other => panic!("{other:?}"),
        };
        let edit =
            |id: Option<String>, kind: Option<&str>, set: Vec<(&str, &str)>| BrowserRequest::Edit {
                id,
                kind: kind.map(str::to_string),
                title: Some("Renamed".into()),
                notes: None,
                group: None,
                tags: None,
                set: set
                    .into_iter()
                    .map(|(n, v)| (n.to_string(), v.to_string()))
                    .collect(),
            };
        let password = |d: &Daemon| {
            d.read(|db| Ok(entry(db, &id)?.get(fields::PASSWORD).map(str::to_string)))
                .unwrap()
        };
        let before = password(&d);
        assert!(matches!(
            ext.call(&d, edit(Some(id.clone()), None, vec![("UserName", "neo")]))
                .await,
            BrowserReply::Saved { .. }
        ));
        match ext.call(&d, BrowserRequest::Item { id: id.clone() }).await {
            BrowserReply::Item { item } => {
                assert_eq!(
                    (item.title.as_str(), item.username.as_str()),
                    ("Renamed", "neo")
                );
                assert!(item.editable);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(password(&d), before, "пароль не названа: остался прежним");
        assert!(
            matches!(
                ext.call(&d, edit(Some(id.clone()), None, vec![("Seed", "x")]))
                    .await,
                BrowserReply::Error { .. }
            ),
            "чужое для шаблона поле не пишется"
        );
        assert!(
            matches!(
                ext.call(&d, edit(None, Some("crypto_wallet"), vec![]))
                    .await,
                BrowserReply::Error { .. }
            ),
            "кошелёк из расширения не создаётся"
        );
        let card = match ext
            .call(&d, edit(None, Some("card"), vec![("Card Number", "4111")]))
            .await
        {
            BrowserReply::Saved { id } => id,
            other => panic!("{other:?}"),
        };
        match ext
            .call(&d, BrowserRequest::Item { id: card.clone() })
            .await
        {
            BrowserReply::Item { item } => {
                let number = item
                    .fields
                    .iter()
                    .find(|f| f.name == "Card Number")
                    .unwrap();
                assert!(
                    number.protected && number.value.is_none(),
                    "номер карты скрыт"
                );
            }
            other => panic!("{other:?}"),
        }
        d.read(|db| {
            assert_eq!(
                shown_field(db, &card, "field:Card Number").unwrap(),
                "Card Number"
            );
            assert!(shown_field(db, &card, "field:Title").is_err());
            assert!(shown_field(db, &card, "url").is_err());
            Ok(())
        })
        .unwrap();
    }

    #[tokio::test]
    async fn delete_from_the_extension_goes_to_the_recycle_bin() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(dir.path(), 11).await;
        let mut ext = Ext::new();
        associate(&d, &mut ext).await;
        let find = || async {
            match ext
                .call(
                    &d,
                    BrowserRequest::Search {
                        query: "GitHub".into(),
                        filter: None,
                    },
                )
                .await
            {
                BrowserReply::Logins { logins } => logins,
                other => panic!("{other:?}"),
            }
        };
        let id = find().await[0].id.clone();
        assert!(matches!(
            ext.call(&d, BrowserRequest::Delete { id: id.clone() })
                .await,
            BrowserReply::Done
        ));
        assert!(
            find().await.is_empty(),
            "в списке расширения записи больше нет"
        );
        let binned = d
            .read(|db| {
                let e = entry(db, &id)?;
                Ok(model::in_recycle_bin(db, e.parent().id()))
            })
            .unwrap();
        assert!(binned, "запись лежит в корзине, а не стёрта");
    }

    #[test]
    fn match_field_name_is_shared() {
        assert_eq!(MATCH_FIELD, model::URL_MATCH);
    }

    #[tokio::test]
    async fn cards_identities_rules_and_quiet_fill() {
        let dir = tempfile::tempdir().unwrap();
        // 10: «только в этот раз», сайт в разрешённые не попадает
        let d = daemon(dir.path(), 10).await;
        let mut ext = Ext::new();
        associate(&d, &mut ext).await;
        let add = |kind, set: Vec<FieldSet>| {
            let d = d.clone();
            async move {
                d.mutate(move |db| {
                    model::create_entry(
                        db,
                        &EntryPatch {
                            kind: Some(kind),
                            set,
                            ..Default::default()
                        },
                    )
                })
                .await
                .unwrap()
            }
        };
        let card = add(
            EntryKind::Card,
            vec![
                FieldSet::new("Title", "Visa"),
                FieldSet::new("Cardholder", "IVAN PETROV"),
                FieldSet::new("Card Number", "4111 1111 1111 1234"),
                FieldSet::new("Expiry", "7/27"),
                FieldSet::new("CVV", "123"),
            ],
        )
        .await;
        add(
            EntryKind::Identity,
            vec![
                FieldSet::new("Title", "Я"),
                FieldSet::new("First Name", "Иван"),
                FieldSet::new("Last Name", "Петров"),
                FieldSet::new("City", "Казань"),
            ],
        )
        .await;

        let BrowserReply::Logins { logins } = ext
            .call(
                &d,
                BrowserRequest::DataList {
                    kind: "card".into(),
                },
            )
            .await
        else {
            panic!()
        };
        assert_eq!(logins.len(), 1);
        assert_eq!(
            logins[0].username, "•• 1234 · 7/27",
            "в списке только хвост номера"
        );
        let BrowserReply::Logins { logins: ids } = ext
            .call(
                &d,
                BrowserRequest::DataList {
                    kind: "identity".into(),
                },
            )
            .await
        else {
            panic!()
        };
        assert_eq!(ids[0].username, "Иван Петров");

        let fill = |id: String, url: &str| {
            ext.call(
                &d,
                BrowserRequest::DataFill {
                    id,
                    url: url.into(),
                },
            )
        };
        let BrowserReply::Data { fields } = fill(card.clone(), "https://shop.example/pay").await
        else {
            panic!()
        };
        assert_eq!(fields["cc-number"], "4111111111111234");
        assert_eq!(fields["cc-exp-month"], "07");
        assert_eq!(fields["cc-exp-year"], "2027");
        assert_eq!(fields["cc-csc"], "123");
        assert!(
            matches!(
                fill(card, "http://shop.example/pay").await,
                BrowserReply::Error { .. }
            ),
            "карта не уходит на страницу без https"
        );
        let BrowserReply::Data { fields } = fill(ids[0].id.clone(), "https://shop.example/").await
        else {
            panic!()
        };
        assert_eq!(fields["name"], "Иван Петров");
        assert_eq!(fields["address-level2"], "Казань");
        // логин не выдаётся как «данные»
        let BrowserReply::Logins { logins } = ext
            .call(
                &d,
                BrowserRequest::GetLogins {
                    url: "https://github.com".into(),
                },
            )
            .await
        else {
            panic!()
        };
        let gh = logins[0].id.clone();
        assert!(matches!(
            fill(gh.clone(), "https://github.com").await,
            BrowserReply::Error { .. }
        ));

        // тихое заполнение (при загрузке страницы) не спрашивает и не выдаёт, пока сайт не разрешён
        let quiet = |quiet| {
            ext.call(
                &d,
                BrowserRequest::Fill {
                    id: gh.clone(),
                    url: "https://github.com/login".into(),
                    quiet,
                    extra: vec![],
                },
            )
        };
        assert!(matches!(quiet(true).await, BrowserReply::Error { .. }));
        assert!(matches!(
            quiet(false).await,
            BrowserReply::Credentials { .. }
        ));
        assert!(matches!(quiet(true).await, BrowserReply::Error { .. }));

        // правило совпадения: только этот хост, потом никогда
        let rule = |v: &'static str| {
            let (d, gh) = (d.clone(), gh.clone());
            async move {
                let patch = EntryPatch {
                    set: vec![FieldSet::new(MATCH_FIELD, v)],
                    ..Default::default()
                };
                d.mutate(move |db| model::update_entry(db, &gh, &patch))
                    .await
                    .unwrap();
            }
        };
        let count = |url: &'static str| {
            let (d, ext) = (&d, &ext);
            async move {
                match ext
                    .call(d, BrowserRequest::GetLogins { url: url.into() })
                    .await
                {
                    BrowserReply::Logins { logins } => logins.len(),
                    other => panic!("{other:?}"),
                }
            }
        };
        assert_eq!(count("https://gist.github.com/").await, 1);
        rule("host").await;
        assert_eq!(count("https://gist.github.com/").await, 0);
        assert_eq!(count("https://github.com/login").await, 1);
        rule("never").await;
        assert_eq!(count("https://github.com/login").await, 0);
    }

    #[tokio::test]
    async fn equivalent_domains_from_prefs() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(dir.path(), 11).await;
        let mut ext = Ext::new();
        associate(&d, &mut ext).await;
        for (title, url) in [
            ("Google", "https://google.com"),
            ("Shop", "https://shop.example"),
        ] {
            d.mutate(move |db| {
                model::create_entry(
                    db,
                    &EntryPatch {
                        set: vec![
                            FieldSet::new("Title", title),
                            FieldSet::new("UserName", "me"),
                            FieldSet::new("Password", "pw-1"),
                            FieldSet::new("URL", url),
                        ],
                        ..Default::default()
                    },
                )
            })
            .await
            .unwrap();
        }
        let count = |url: &'static str| {
            let (d, ext) = (&d, &ext);
            async move {
                match ext
                    .call(d, BrowserRequest::GetLogins { url: url.into() })
                    .await
                {
                    BrowserReply::Logins { logins } => logins.len(),
                    other => panic!("{other:?}"),
                }
            }
        };
        assert_eq!(
            count("https://www.youtube.com/").await,
            1,
            "встроенная группа"
        );
        assert_eq!(count("https://youtube.com.evil.io/").await, 0);
        assert_eq!(
            count("https://example.net/").await,
            0,
            "своей группы ещё нет"
        );
        let Response::Prefs { prefs } = d.handle(Request::Prefs { set: None }).await else {
            panic!()
        };
        let set = keywarden_core::ipc::Prefs {
            equivalent_builtin: false,
            equivalent_domains: vec![vec![
                "https://www.shop.example/".into(),
                "example.net".into(),
                "co.uk".into(),
            ]],
            ..*prefs
        };
        let Response::Prefs { prefs } = d.handle(Request::Prefs { set: Some(set) }).await else {
            panic!()
        };
        assert_eq!(
            prefs.equivalent_domains,
            vec![vec!["shop.example".to_string(), "example.net".to_string()]],
            "в настройках остаются только зарегистрированные домены"
        );
        assert_eq!(count("https://example.net/login").await, 1, "своя группа");
        assert_eq!(
            count("https://www.youtube.com/").await,
            0,
            "встроенные выключены"
        );
        assert_eq!(count("https://google.com/").await, 1);
    }

    #[tokio::test]
    async fn generator_follows_site_rules_and_strength_is_scored() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(dir.path(), 11).await;
        let mut ext = Ext::new();
        associate(&d, &mut ext).await;
        let generate = |options: Option<serde_json::Value>, rules: protocol::FieldRules| {
            let (d, ext) = (&d, &ext);
            async move {
                match ext
                    .call(
                        d,
                        BrowserRequest::Generate {
                            options,
                            rules: Some(rules),
                        },
                    )
                    .await
                {
                    BrowserReply::Generated { password, .. } => password,
                    other => panic!("{other:?}"),
                }
            }
        };
        let p = generate(
            None,
            protocol::FieldRules {
                passwordrules: "required: digit; allowed: lower; maxlength: 10".into(),
                ..Default::default()
            },
        )
        .await;
        assert!(
            p.len() == 10
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && p.chars().any(|c| c.is_ascii_digit()),
            "{p}"
        );
        let phrase = Some(serde_json::json!({"mode": "passphrase", "words": 4, "separator": "-"}));
        let only_min = protocol::FieldRules {
            minlength: Some(8),
            ..Default::default()
        };
        assert_eq!(
            generate(phrase.clone(), only_min).await.split('-').count(),
            4,
            "фраза остаётся фразой, если сайт просит только длину"
        );
        let short = protocol::FieldRules {
            maxlength: Some(12),
            ..Default::default()
        };
        assert_eq!(generate(phrase, short).await.chars().count(), 12);

        let strength = |password: &str| {
            let (d, ext) = (&d, &ext);
            let password = password.to_string();
            async move {
                match ext
                    .call(
                        d,
                        BrowserRequest::Strength {
                            password,
                            hints: vec!["octo".into()],
                        },
                    )
                    .await
                {
                    BrowserReply::Strength {
                        score,
                        reused,
                        breached,
                    } => (score, reused, breached),
                    other => panic!("{other:?}"),
                }
            }
        };
        let (score, reused, breached) = strength("s3cret").await;
        assert!(
            score <= 2 && reused == 1,
            "пароль GitHub: слабый и уже есть в базе"
        );
        assert_eq!(
            breached, None,
            "без включённой проверки утечек в сеть не ходим"
        );
        let (score, reused, _) = strength("Vq8#tL2!pX9@wZ4$mK7%").await;
        assert!(score >= 3 && reused == 0);
    }

    #[tokio::test]
    async fn cards_and_identities_are_saved_from_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(dir.path(), 11).await;
        let mut ext = Ext::new();
        associate(&d, &mut ext).await;
        let form = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let check = |kind: &str, url: &str, fields: BTreeMap<String, String>| {
            ext.call(
                &d,
                BrowserRequest::CheckData {
                    url: url.into(),
                    kind: kind.into(),
                    fields,
                },
            )
        };
        let save = |kind: &str, fields: BTreeMap<String, String>, update_id: Option<String>| {
            ext.call(
                &d,
                BrowserRequest::SaveData {
                    url: "https://shop.example/pay".into(),
                    kind: kind.into(),
                    fields,
                    update_id,
                },
            )
        };
        let state = |r: BrowserReply| match r {
            BrowserReply::SaveCheck { state, id } => (state, id),
            other => panic!("{other:?}"),
        };
        let card = form(&[
            ("cc-number", "4111 1111 1111 1111"),
            ("cc-exp-month", "12"),
            ("cc-exp-year", "2029"),
            ("cc-name", "IVAN PETROV"),
            ("cc-csc", "123"),
        ]);
        let url = "https://shop.example/pay";
        assert_eq!(state(check("card", url, card.clone()).await).0, "new");
        let BrowserReply::Saved { id } = save("card", card.clone(), None).await else {
            panic!()
        };
        d.read(|db| {
            let e = entry(db, &id)?;
            assert_eq!(model::kind_of(&e), EntryKind::Card);
            let get = |n: &str| e.get(n).unwrap_or_default().to_string();
            assert_eq!(get("Title"), "Visa •• 1111");
            assert_eq!(get("Card Number"), "4111111111111111");
            assert_eq!((get("Expiry"), get("CVV")), ("12/29".into(), "123".into()));
            assert_eq!(get("Cardholder"), "IVAN PETROV");
            assert!(e.fields["Card Number"].is_protected() && e.fields["CVV"].is_protected());
            assert_eq!(e.parent().name, BROWSER_GROUP);
            Ok(())
        })
        .unwrap();
        assert_eq!(state(check("card", url, card.clone()).await).0, "same");
        let renewed = form(&[("cc-number", "4111111111111111"), ("cc-exp", "01/31")]);
        let (st, found) = state(check("card", url, renewed.clone()).await);
        assert_eq!(
            (st.as_str(), found.as_deref()),
            ("changed", Some(id.as_str()))
        );
        assert!(matches!(
            save("card", renewed, found).await,
            BrowserReply::Saved { .. }
        ));
        let BrowserReply::Logins { logins } = ext
            .call(
                &d,
                BrowserRequest::DataList {
                    kind: "card".into(),
                },
            )
            .await
        else {
            panic!()
        };
        assert_eq!(logins.len(), 1, "обновлена та же карта, без дубля");
        assert_eq!(logins[0].username, "•• 1111 · 01/31");
        let bad = form(&[("cc-number", "4111 1111 1111 1112")]);
        assert!(
            matches!(check("card", url, bad).await, BrowserReply::Error { .. }),
            "номер не сходится"
        );
        assert!(
            matches!(
                check("card", "http://shop.example/pay", card).await,
                BrowserReply::Error { .. }
            ),
            "карта со страницы без https не сохраняется"
        );

        let me = form(&[
            ("given-name", "Ivan"),
            ("family-name", "Petrov"),
            ("email", "Ivan@Example.com"),
            ("address-level2", "Kazan"),
        ]);
        assert_eq!(state(check("identity", url, me.clone()).await).0, "new");
        let BrowserReply::Saved { id } = save("identity", me.clone(), None).await else {
            panic!()
        };
        let moved = form(&[("email", "ivan@example.com"), ("address-level2", "Moscow")]);
        let (st, found) = state(check("identity", url, moved).await);
        assert_eq!(
            (st.as_str(), found.as_deref()),
            ("changed", Some(id.as_str()))
        );
        assert_eq!(state(check("identity", url, me).await).0, "same");
        assert!(
            matches!(
                check("identity", url, form(&[("email", "x@example.com")])).await,
                BrowserReply::Error { .. }
            ),
            "одна почта это не анкета"
        );
        assert!(matches!(
            check("login", url, BTreeMap::new()).await,
            BrowserReply::Error { .. }
        ));
    }

    #[tokio::test]
    async fn two_factor_from_a_qr_on_the_page() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(dir.path(), 11).await;
        let mut ext = Ext::new();
        associate(&d, &mut ext).await;
        let secret = "JBSWY3DPEHPK3PXP";
        let qr = |text: &str| data_encoding::BASE64.encode(&crate::otp::test_qr_png(text));
        let shot = qr(&format!(
            "otpauth://totp/GitHub:octo?secret={secret}&issuer=GitHub"
        ));
        let from_page = |url: &str, image: &str, id: Option<String>| {
            ext.call(
                &d,
                BrowserRequest::OtpFromImage {
                    url: url.into(),
                    image: image.into(),
                    id,
                },
            )
        };
        let r = from_page("https://github.com/settings/2fa", &shot, None).await;
        assert!(
            !format!("{r:?}").contains(secret),
            "секрет не уходит в расширение"
        );
        let BrowserReply::OtpAdded { id, title, label } = r else {
            panic!("{r:?}")
        };
        assert_eq!((title.as_str(), label.as_str()), ("GitHub", "GitHub:octo"));
        let has = d.read(|db| Ok(Totp::from_entry(&entry(db, &id)?).is_ok()));
        assert!(has.unwrap(), "код записан в запись");
        assert!(
            matches!(
                from_page("https://github.com/", &shot, None).await,
                BrowserReply::Error { .. }
            ),
            "чужой код поверх своего не пишется"
        );
        assert!(matches!(
            from_page("https://github.com/", &qr("https://example.com/"), None).await,
            BrowserReply::Error { .. }
        ));
        assert!(
            matches!(
                from_page("https://nobody.example/", &shot, None).await,
                BrowserReply::Error { .. }
            ),
            "у сайта нет входа"
        );
        for user in ["a", "b"] {
            d.mutate(move |db| {
                model::create_entry(
                    db,
                    &EntryPatch {
                        set: vec![
                            FieldSet::new("Title", format!("GitLab {user}")),
                            FieldSet::new("UserName", user),
                            FieldSet::new("URL", "https://gitlab.com"),
                        ],
                        ..Default::default()
                    },
                )
            })
            .await
            .unwrap();
        }
        let BrowserReply::OtpChoose { candidates, .. } =
            from_page("https://gitlab.com/", &shot, None).await
        else {
            panic!()
        };
        assert_eq!(candidates.len(), 2);
        assert!(
            matches!(
                from_page("https://gitlab.com/", &shot, Some(id)).await,
                BrowserReply::Error { .. }
            ),
            "запись другого сайта не выбрать"
        );
        assert!(matches!(
            from_page("https://gitlab.com/", &shot, Some(candidates[1].id.clone())).await,
            BrowserReply::OtpAdded { .. }
        ));
    }

    #[tokio::test]
    async fn denied_and_unknown_clients() {
        let dir = tempfile::tempdir().unwrap();
        let d = daemon(dir.path(), 1).await;
        let mut ext = Ext::new();
        assert!(
            matches!(associate(&d, &mut ext).await, OuterReply::Error { ref code, .. } if code == "denied")
        );

        // подделка: шифруем «своим» серверным ключом, которого демон не знает
        let fake = Ext {
            id: "ext-1".into(),
            kp: Keypair::generate(),
            server: Some(Keypair::generate().public_b64()),
        };
        let (nonce, message) = protocol::seal(
            b"{\"action\":\"status\"}",
            fake.server.as_ref().unwrap(),
            &fake.kp.secret_b64(),
        )
        .unwrap();
        let msg = serde_json::to_value(Outer::Encrypted {
            client_id: fake.id,
            nonce,
            message,
        })
        .unwrap();
        let Response::Browser { reply } = d.handle(Request::Browser { message: msg }).await else {
            panic!()
        };
        assert!(
            matches!(serde_json::from_value::<OuterReply>(reply).unwrap(), OuterReply::Error { ref code, .. } if code == "not_associated")
        );
    }
}
