//! Bitwarden: импорт незашифрованного JSON-экспорта в типы Keywarden и экспорт базы в тот же
//! формат (его принимают Bitwarden и Vaultwarden).
//!
//! При импорте всё кладётся в группу «Bitwarden», папки становятся подгруппами. После импорта
//! отчёт: что перенесено и что требует ручной проверки.

use crate::import::{self, Existing, Folders, NewEntry};
use crate::keeagent;
use crate::model::{self, EntryKind, FieldSet};
use crate::passkey;
use data_encoding::{BASE64, BASE64_NOPAD, BASE64URL_NOPAD as B64U};
use keepass::Database;
use keepass::db::{EntryRef, fields};
use p256::ecdsa::SigningKey;
use p256::pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("{}", crate::tr!("это не экспорт Bitwarden в JSON: {e}", e = .0))]
    Format(String),
    #[error(
        "{}",
        crate::tr!(
            "экспорт зашифрован; выгрузите из Bitwarden «JSON» без пароля (формат .json, не «зашифрованный»)"
        )
    )]
    Encrypted,
    #[error(transparent)]
    Model(#[from] model::ModelError),
}

#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ImportReport {
    pub logins: usize,
    pub cards: usize,
    pub identities: usize,
    pub notes: usize,
    pub ssh_keys: usize,
    pub folders: usize,
    pub skipped_deleted: usize,
    /// такие же записи уже были в базе (повторный импорт), их не добавляли
    #[serde(default)]
    pub skipped_duplicates: usize,
    /// «название: что проверить»
    pub review: Vec<String>,
}

impl ImportReport {
    pub fn total(&self) -> usize {
        self.logins + self.cards + self.identities + self.notes + self.ssh_keys
    }
}

/// Что получилось при экспорте в JSON Bitwarden.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExportReport {
    pub items: usize,
    pub folders: usize,
    /// файлов во вложениях: в JSON Bitwarden их не положить (ключи SSH не в счёт, они в записи)
    pub attachments: usize,
    /// «название: что не перенесётся»
    pub review: Vec<String>,
}

#[derive(Deserialize)]
struct Export {
    #[serde(default)]
    encrypted: bool,
    #[serde(default)]
    folders: Vec<Folder>,
    #[serde(default)]
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Folder {
    id: String,
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Item {
    folder_id: Option<String>,
    #[serde(rename = "type")]
    kind: u8,
    name: String,
    notes: Option<String>,
    favorite: bool,
    fields: Vec<Field>,
    login: Option<Login>,
    card: Option<Card>,
    identity: Option<Identity>,
    ssh_key: Option<SshKey>,
    password_history: Option<Vec<PasswordHistory>>,
    revision_date: Option<String>,
    creation_date: Option<String>,
    deleted_date: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Field {
    name: Option<String>,
    value: Option<String>,
    #[serde(rename = "type")]
    kind: u8,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Login {
    uris: Option<Vec<Uri>>,
    username: Option<String>,
    password: Option<String>,
    totp: Option<String>,
    fido2_credentials: Option<Vec<Fido2>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Uri {
    uri: Option<String>,
}

/// Ключ доступа в экспорте Bitwarden (Fido2CredentialExport): буферы в base64url,
/// keyValue это PKCS#8 DER, credentialId это GUID или "b64." + base64url.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Fido2 {
    credential_id: Option<String>,
    key_value: Option<String>,
    rp_id: Option<String>,
    user_handle: Option<String>,
    user_name: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Card {
    cardholder_name: Option<String>,
    brand: Option<String>,
    number: Option<String>,
    exp_month: Option<String>,
    exp_year: Option<String>,
    code: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Identity {
    title: Option<String>,
    first_name: Option<String>,
    middle_name: Option<String>,
    last_name: Option<String>,
    address1: Option<String>,
    address2: Option<String>,
    address3: Option<String>,
    city: Option<String>,
    state: Option<String>,
    postal_code: Option<String>,
    country: Option<String>,
    company: Option<String>,
    email: Option<String>,
    phone: Option<String>,
    ssn: Option<String>,
    username: Option<String>,
    passport_number: Option<String>,
    license_number: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct SshKey {
    private_key: Option<String>,
    public_key: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct PasswordHistory {
    last_used_date: Option<String>,
    password: Option<String>,
}

/// Поля документа Keywarden и их имена в `identity` Bitwarden. Адрес отдельно: в Bitwarden
/// он в трёх строках.
const IDENTITY: [(&str, &str); 16] = [
    ("First Name", "firstName"),
    ("Middle Name", "middleName"),
    ("Last Name", "lastName"),
    ("Email", "email"),
    ("Phone", "phone"),
    ("Company", "company"),
    ("City", "city"),
    ("State", "state"),
    ("Postal Code", "postalCode"),
    ("Country", "country"),
    ("Passport Number", "passportNumber"),
    ("License Number", "licenseNumber"),
    ("SSN", "ssn"),
    (fields::USERNAME, "username"),
    ("Обращение", "title"),
    ("Address", ""),
];

/// Метки избранного: своя на языке интерфейса и как их пишут KeePassXC и Bitwarden-импорт.
fn is_favorite_tag(tag: &str) -> bool {
    [
        crate::tr!("Избранное"),
        "Избранное",
        "Favorite",
        "Favorites",
    ]
    .iter()
    .any(|t| tag.eq_ignore_ascii_case(t))
}

fn s(v: &Option<String>) -> String {
    v.clone().unwrap_or_default()
}

fn time(v: &Option<String>) -> Option<chrono::NaiveDateTime> {
    v.as_deref()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.naive_utc().with_nanosecond(0).unwrap_or(t.naive_utc()))
}

use chrono::Timelike;

/// TOTP Bitwarden → формат KeePassXC (поле `otp` с otpauth://).
pub fn totp_uri(totp: &str, label: &str) -> String {
    let t = totp.trim();
    if t.starts_with("otpauth://") {
        return t.to_string();
    }
    let label = url::form_urlencoded::byte_serialize(label.as_bytes()).collect::<String>();
    if let Some(secret) = t.strip_prefix("steam://") {
        return format!(
            "otpauth://totp/Steam:{label}?secret={secret}&period=30&digits=5&issuer=Steam&encoder=steam"
        );
    }
    let secret: String = t
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase();
    format!("otpauth://totp/{label}?secret={secret}&period=30&digits=6")
}

/// Ключ доступа Bitwarden → поля KPEX_PASSKEY_* (как их пишет KeePassXC). `None`: не P-256
/// или данные неполные.
fn passkey_fields(c: &Fido2) -> Option<Vec<FieldSet>> {
    let der = B64U
        .decode(c.key_value.as_deref()?.trim_end_matches('=').as_bytes())
        .ok()?;
    let pem = SigningKey::from_pkcs8_der(&der)
        .ok()?
        .to_pkcs8_pem(LineEnding::LF)
        .ok()?
        .to_string();
    let id = c.credential_id.as_deref()?;
    let raw = match id.strip_prefix("b64.") {
        Some(b) => B64U.decode(b.trim_end_matches('=').as_bytes()).ok()?,
        None => uuid::Uuid::parse_str(id).ok()?.as_bytes().to_vec(),
    };
    let rp = c.rp_id.clone().filter(|r| !r.is_empty())?;
    let field = |name: &str, value: String, protected: bool| FieldSet {
        name: name.into(),
        value: value.into(),
        protected: Some(protected),
    };
    Some(vec![
        field(passkey::USERNAME, s(&c.user_name), false),
        field(passkey::CREDENTIAL_ID, B64U.encode(&raw), true),
        field(passkey::PRIVATE_KEY, pem, true),
        field(passkey::RELYING_PARTY, rp, false),
        field(passkey::USER_HANDLE, s(&c.user_handle), true),
        // ключи Bitwarden синхронизируются между устройствами
        field(passkey::FLAG_BE, "1".into(), false),
        field(passkey::FLAG_BS, "1".into(), false),
    ])
}

pub fn import(db: &mut Database, json: &str) -> Result<ImportReport, ImportError> {
    let export: Export =
        serde_json::from_str(json).map_err(|e| ImportError::Format(e.to_string()))?;
    if export.encrypted {
        return Err(ImportError::Encrypted);
    }
    let mut report = ImportReport::default();
    let existing = Existing::new(db);

    // группа «Bitwarden» и папки внутри неё (имена вида "A/B" дают вложенность)
    let mut folders = Folders::new(db, "Bitwarden")?;
    let mut folder_group: HashMap<String, String> = HashMap::new();
    for f in &export.folders {
        let group = folders.path(db, &f.name, &mut report)?;
        folder_group.insert(f.id.clone(), group);
    }

    for item in &export.items {
        if item.deleted_date.is_some() {
            report.skipped_deleted += 1;
            continue;
        }
        let title = import::title(&item.name);
        let mut set = vec![FieldSet::new("Title", title.clone())];
        let mut notes = s(&item.notes);
        let mut ssh_private: Option<String> = None;
        let kind = match (
            item.kind,
            &item.login,
            &item.card,
            &item.identity,
            &item.ssh_key,
        ) {
            (1, Some(l), ..) => {
                set.push(FieldSet::new("UserName", s(&l.username)));
                set.push(FieldSet::new("Password", s(&l.password)));
                let uris: Vec<String> = l
                    .uris
                    .iter()
                    .flatten()
                    .filter_map(|u| u.uri.clone())
                    .collect();
                import::push_urls(&mut set, &uris);
                if let Some(t) = l.totp.as_ref().filter(|t| !t.trim().is_empty()) {
                    let uri = totp_uri(t, &title);
                    if crate::totp::Totp::parse(&uri).is_err() {
                        report.review.push(crate::tr!(
                            "{title}: TOTP не распознан, перенесён как есть",
                            title = title
                        ));
                    }
                    set.push(FieldSet {
                        name: "otp".into(),
                        value: uri.into(),
                        protected: Some(true),
                    });
                }
                let mut has_passkey = false;
                for (i, c) in l.fido2_credentials.iter().flatten().enumerate() {
                    // у записи KeePassXC один ключ доступа; второй и непрочитанные не переносим
                    match passkey_fields(c).filter(|_| i == 0) {
                        Some(pk) => {
                            has_passkey = true;
                            if uris.iter().all(|u| u.trim().is_empty()) {
                                set.push(FieldSet::new(
                                    fields::URL,
                                    format!("https://{}", s(&c.rp_id)),
                                ));
                            }
                            set.extend(pk);
                        }
                        None => report.review.push(crate::tr!("{title}: ключ доступа (passkey) из Bitwarden не переносится, создайте его заново на сайте", title = title)),
                    }
                }
                if has_passkey && s(&l.password).is_empty() {
                    EntryKind::Passkey
                } else {
                    EntryKind::Login
                }
            }
            (3, _, Some(c), ..) => {
                let exp = match (c.exp_month.as_deref(), c.exp_year.as_deref()) {
                    (Some(m), Some(y)) if !m.is_empty() && !y.is_empty() => format!(
                        "{:0>2}/{}",
                        m,
                        y.chars()
                            .rev()
                            .take(2)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<String>()
                    ),
                    _ => String::new(),
                };
                set.extend([
                    FieldSet::new("Cardholder", s(&c.cardholder_name)),
                    FieldSet::new("Card Number", s(&c.number)),
                    FieldSet::new("Expiry", exp),
                    FieldSet::new("CVV", s(&c.code)),
                    FieldSet::new("Brand", s(&c.brand)),
                ]);
                EntryKind::Card
            }
            (4, _, _, Some(i), _) => {
                let address = [&i.address1, &i.address2, &i.address3]
                    .iter()
                    .map(|a| s(a))
                    .filter(|a| !a.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                for (name, v) in [
                    ("First Name", &i.first_name),
                    ("Middle Name", &i.middle_name),
                    ("Last Name", &i.last_name),
                    ("Email", &i.email),
                    ("Phone", &i.phone),
                    ("Company", &i.company),
                    ("City", &i.city),
                    ("State", &i.state),
                    ("Postal Code", &i.postal_code),
                    ("Country", &i.country),
                    ("Passport Number", &i.passport_number),
                    ("License Number", &i.license_number),
                    ("SSN", &i.ssn),
                    ("UserName", &i.username),
                    ("Обращение", &i.title),
                ] {
                    if v.as_deref().is_some_and(|x| !x.is_empty()) {
                        set.push(FieldSet::new(name, s(v)));
                    }
                }
                if !address.is_empty() {
                    set.push(FieldSet::new("Address", address));
                }
                EntryKind::Identity
            }
            (5, .., Some(k)) => {
                ssh_private = k.private_key.clone().filter(|p| !p.is_empty());
                if let Some(p) = &k.public_key {
                    notes = if notes.is_empty() {
                        p.clone()
                    } else {
                        format!("{p}\n\n{notes}")
                    };
                }
                EntryKind::SshKey
            }
            (2, ..) => EntryKind::Note,
            (t, ..) => {
                report.review.push(crate::tr!(
                    "{title}: неизвестный тип {t}, перенесено как заметка",
                    title = title,
                    t = t
                ));
                EntryKind::Note
            }
        };
        for f in &item.fields {
            let name = f.name.clone().unwrap_or_default();
            if name.is_empty() || matches!(name.as_str(), "Title" | "Notes") {
                continue;
            }
            match f.kind {
                3 => report.review.push(crate::tr!(
                    "{title}: связанное поле «{name}» не переносится",
                    title = title,
                    name = name
                )),
                // два поля «Ответ» или своё поле «Password» не должны затирать друг друга и пароль
                k => import::push_field(&mut set, &title, &name, s(&f.value), k == 1, &mut report),
            }
        }
        set.push(FieldSet::new("Notes", notes));

        let group = item
            .folder_id
            .as_ref()
            .and_then(|f| folder_group.get(f))
            .cloned()
            .unwrap_or_else(|| folders.root.clone());
        let mut entry = NewEntry::new(kind, group, set);
        if item.favorite {
            entry.tags = vec![crate::tr!("Избранное").to_string()];
        }
        entry.ssh_key = ssh_private.map(|k| ("id_bitwarden", k));
        entry.history = item
            .password_history
            .iter()
            .flatten()
            .map(|h| (s(&h.password), time(&h.last_used_date)))
            .collect();
        entry.created = time(&item.creation_date);
        entry.modified = time(&item.revision_date);
        import::add(db, &existing, entry, &mut report)?;
    }
    db.remove_unused_attachments();
    Ok(report)
}

fn rfc3339(t: Option<chrono::NaiveDateTime>) -> Json {
    t.map(|t| {
        Json::from(
            t.and_utc()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        )
    })
    .unwrap_or(Json::Null)
}

/// Пустая строка в JSON Bitwarden пишется как null.
fn opt(v: &str) -> Json {
    if v.is_empty() {
        Json::Null
    } else {
        Json::from(v)
    }
}

/// Номер дополнительного адреса: KP2A_URL это 0, KP2A_URL_3 это 3.
fn extra_url_index(name: &str) -> Option<u32> {
    match name.strip_prefix("KP2A_URL")? {
        "" => Some(0),
        rest => rest.strip_prefix('_')?.parse().ok(),
    }
}

/// "04/29", "4/2029", "04-29" → ("4", "2029").
fn card_expiry(v: &str) -> Option<(String, String)> {
    let (m, y) = v.trim().split_once(['/', '-', '.', ' '])?;
    let month: u32 = m.trim().parse().ok().filter(|m| (1..=12).contains(m))?;
    let y = y.trim();
    let year = match y.len() {
        2 if y.chars().all(|c| c.is_ascii_digit()) => format!("20{y}"),
        4 if y.chars().all(|c| c.is_ascii_digit()) => y.to_string(),
        _ => return None,
    };
    Some((month.to_string(), year))
}

/// Открытый ключ ("ssh-ed25519 AAAA...") и отпечаток SHA256 из закрытого ключа OpenSSH,
/// и зашифрован ли он: эта часть файла хранится открытой даже у ключа с паролем.
fn openssh_public(private: &str) -> Option<(String, String, bool)> {
    fn take<'a>(d: &mut &'a [u8]) -> Option<&'a [u8]> {
        let n = u32::from_be_bytes(d.get(..4)?.try_into().ok()?) as usize;
        let s = d.get(4..4 + n)?;
        *d = &d[4 + n..];
        Some(s)
    }
    let body: String = private
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .map(str::trim)
        .collect();
    let raw = BASE64.decode(body.as_bytes()).ok()?;
    let mut d = raw.strip_prefix(b"openssh-key-v1\0")?;
    let cipher = take(&mut d)?;
    take(&mut d)?; // kdf
    take(&mut d)?; // параметры kdf
    d = d.get(4..)?; // число ключей
    let blob = take(&mut d)?;
    let mut rest = blob;
    let kind = take(&mut rest)?;
    Some((
        format!("{} {}", String::from_utf8_lossy(kind), BASE64.encode(blob)),
        format!("SHA256:{}", BASE64_NOPAD.encode(&Sha256::digest(blob))),
        cipher != b"none",
    ))
}

/// Ключ доступа записи (KPEX_PASSKEY_*) → fido2Credentials Bitwarden.
fn fido2(e: &EntryRef<'_>) -> Option<Json> {
    let get = |k: &str| e.get(k).unwrap_or_default();
    let key = SigningKey::from_pkcs8_pem(get(passkey::PRIVATE_KEY)).ok()?;
    let der = key.to_pkcs8_der().ok()?;
    let raw = B64U
        .decode(get(passkey::CREDENTIAL_ID).trim_end_matches('=').as_bytes())
        .ok()
        .filter(|r| !r.is_empty())?;
    // Bitwarden хранит 16-байтовые id как GUID, остальные с приставкой "b64."
    let credential_id = match uuid::Uuid::from_slice(&raw) {
        Ok(u) => u.to_string(),
        Err(_) => format!("b64.{}", B64U.encode(&raw)),
    };
    let rp = get(passkey::RELYING_PARTY);
    if rp.is_empty() {
        return None;
    }
    let user = e
        .get(passkey::USERNAME)
        .filter(|u| !u.is_empty())
        .unwrap_or(get(fields::USERNAME));
    Some(json!({
        "credentialId": credential_id,
        "keyType": "public-key",
        "keyAlgorithm": "ECDSA",
        "keyCurve": "P-256",
        "keyValue": B64U.encode(der.as_bytes()),
        "rpId": rp,
        "userHandle": opt(get(passkey::USER_HANDLE).trim_end_matches('=')),
        "userName": opt(user),
        "counter": "0",
        "rpName": rp,
        "userDisplayName": opt(user),
        "discoverable": "true",
        "creationDate": rfc3339(e.times.creation),
    }))
}

/// Все записи вне корзины в незашифрованный JSON Bitwarden; папки Bitwarden это пути групп
/// ("Финансы/Карты"). Вложений в этом формате нет: их число и записи с ними есть в отчёте.
/// Файл содержит пароли открытым текстом.
pub fn export(db: &Database) -> (String, ExportReport) {
    let mut report = ExportReport::default();
    let (mut folders, mut items) = (vec![], vec![]);
    for g in model::groups(db) {
        let Ok(gid) = model::parse_group_id(&g.id) else {
            continue;
        };
        if model::in_recycle_bin(db, gid) {
            continue;
        }
        let folder = (g.depth > 0).then(|| g.id.clone());
        if let Some(id) = &folder {
            folders.push(json!({ "id": id, "name": g.path }));
        }
        let Some(group) = db.group(gid) else {
            continue;
        };
        for e in group.entries() {
            items.push(export_item(&e, folder.as_deref(), &mut report));
        }
    }
    report.folders = folders.len();
    report.items = items.len();
    let doc = json!({ "encrypted": false, "folders": folders, "items": items });
    // сериализация serde_json::Value не ошибается
    (
        serde_json::to_string_pretty(&doc).unwrap_or_default(),
        report,
    )
}

fn export_item(e: &EntryRef<'_>, folder: Option<&str>, report: &mut ExportReport) -> Json {
    let kind = model::kind_of(e);
    let get = |k: &str| e.get(k).unwrap_or_default();
    let title = get(fields::TITLE).to_string();
    // поля, которые ушли в структуру Bitwarden; остальные станут его полями (fields)
    let mut used: HashSet<&str> = HashSet::from([fields::TITLE, fields::NOTES]);
    let mut notes = get(fields::NOTES).to_string();
    let mut ssh_file: Option<String> = None;
    let mut it = json!({
        "id": e.id().uuid().to_string(),
        "organizationId": null,
        "folderId": folder,
        "reprompt": 0,
        "name": title,
        "favorite": e.tags.iter().any(|t| is_favorite_tag(t)),
        "collectionIds": null,
        "creationDate": rfc3339(e.times.creation),
        "revisionDate": rfc3339(e.times.last_modification),
        "deletedDate": null,
    });
    let ssh = (kind == EntryKind::SshKey)
        .then(|| ssh_private(e))
        .flatten();
    let (t, key, body) = match kind {
        EntryKind::Login | EntryKind::Passkey => {
            let mut extra: Vec<(u32, &str)> = e
                .fields
                .iter()
                .filter_map(|(k, v)| {
                    extra_url_index(k).map(|i| {
                        used.insert(k.as_str());
                        (i, v.get().as_str())
                    })
                })
                .collect();
            extra.sort();
            let uris: Vec<Json> = std::iter::once(get(fields::URL))
                .chain(extra.into_iter().map(|(_, u)| u))
                .filter(|u| !u.is_empty())
                .map(|u| json!({ "match": null, "uri": u }))
                .collect();
            let totp = Some(get(fields::OTP))
                .filter(|t| !t.is_empty())
                .unwrap_or(get(model::LEGACY_TOTP_SEED));
            used.extend([
                fields::USERNAME,
                fields::PASSWORD,
                fields::URL,
                fields::OTP,
                model::LEGACY_TOTP_SEED,
                model::LEGACY_TOTP_SETTINGS,
            ]);
            let mut fido = vec![];
            if e.fields.contains_key(passkey::PRIVATE_KEY) {
                match fido2(e) {
                    Some(c) => {
                        fido.push(c);
                        used.extend(
                            e.fields
                                .keys()
                                .filter(|k| k.starts_with(model::PASSKEY_PREFIX))
                                .map(String::as_str),
                        );
                    }
                    None => report.review.push(crate::tr!(
                        "{title}: ключ доступа не удалось перенести, его данные сохранены в скрытых полях",
                        title = title
                    )),
                }
            }
            (
                1,
                "login",
                json!({
                    "fido2Credentials": fido,
                    "uris": uris,
                    "username": opt(get(fields::USERNAME)),
                    "password": opt(get(fields::PASSWORD)),
                    "totp": opt(totp),
                }),
            )
        }
        EntryKind::Card => {
            let expiry = card_expiry(get("Expiry"));
            used.extend(["Cardholder", "Brand", "Card Number", "CVV"]);
            if expiry.is_some() || get("Expiry").is_empty() {
                used.insert("Expiry");
            }
            let (month, year) = expiry.unzip();
            (
                3,
                "card",
                json!({
                    "cardholderName": opt(get("Cardholder")),
                    "brand": opt(get("Brand")),
                    "number": opt(get("Card Number")),
                    "expMonth": month,
                    "expYear": year,
                    "code": opt(get("CVV")),
                }),
            )
        }
        EntryKind::Identity => {
            let mut id = serde_json::Map::new();
            for (field, name) in IDENTITY {
                used.insert(field);
                if !name.is_empty() {
                    id.insert(name.into(), opt(get(field)));
                }
            }
            let lines: Vec<&str> = get("Address").lines().collect();
            id.insert(
                "address1".into(),
                opt(lines.first().copied().unwrap_or_default()),
            );
            id.insert(
                "address2".into(),
                opt(lines.get(1).copied().unwrap_or_default()),
            );
            id.insert(
                "address3".into(),
                opt(&lines.get(2..).unwrap_or_default().join("\n")),
            );
            (4, "identity", Json::Object(id))
        }
        EntryKind::SshKey if ssh.is_some() => {
            let (file, private) = ssh.unwrap_or_default();
            ssh_file = Some(file);
            let (mut public, fingerprint, encrypted) = openssh_public(&private).unwrap_or_default();
            if encrypted {
                report.review.push(crate::tr!(
                    "{title}: ключ SSH защищён паролем, Bitwarden примет только ключ без пароля",
                    title = title
                ));
            }
            // импорт из Bitwarden кладёт открытый ключ первой строкой заметки: возвращаем его на место
            if !public.is_empty() && notes.starts_with(&public) {
                let (first, rest) = notes.split_once("\n\n").unwrap_or((notes.as_str(), ""));
                public = first.to_string();
                notes = rest.to_string();
            }
            (
                5,
                "sshKey",
                json!({ "privateKey": private, "publicKey": public, "keyFingerprint": fingerprint }),
            )
        }
        other => {
            if other == EntryKind::SshKey {
                report.review.push(crate::tr!(
                    "{title}: закрытого ключа SSH нет во вложениях записи, сохранено как заметка",
                    title = title
                ));
            } else if other != EntryKind::Note {
                report.review.push(crate::tr!(
                    "{title}: в Bitwarden нет такого типа, сохранено как заметка с полями",
                    title = title
                ));
            }
            (2, "secureNote", json!({ "type": 0 }))
        }
    };
    let mut names: Vec<&String> = e
        .fields
        .keys()
        .filter(|k| !used.contains(k.as_str()))
        .collect();
    names.sort();
    let custom: Vec<Json> = names
        .into_iter()
        .map(|k| (k, &e.fields[k]))
        .filter(|(_, v)| !v.get().is_empty())
        .map(|(k, v)| {
            json!({
                "name": k,
                "value": v.get(),
                "type": if v.is_protected() { 1 } else { 0 },
                "linkedId": null,
            })
        })
        .collect();

    let current = get(fields::PASSWORD);
    let mut seen = HashSet::from([current]);
    let history: Vec<Json> = e
        .history
        .iter()
        .flat_map(|h| h.get_entries())
        .filter_map(|old| {
            let p = old.get(fields::PASSWORD).unwrap_or_default();
            (!p.is_empty() && seen.insert(p)).then(
                || json!({ "lastUsedDate": rfc3339(old.times.last_modification), "password": p }),
            )
        })
        .collect();

    let mut files: Vec<&str> = e
        .attachments_named()
        .map(|(n, _)| n)
        .filter(|n| {
            ssh_file.as_deref() != Some(*n)
                && !(ssh_file.is_some() && *n == model::KEEAGENT_SETTINGS)
        })
        .collect();
    if !files.is_empty() {
        files.sort();
        report.attachments += files.len();
        report.review.push(crate::tr!(
            "{title}: вложения не переносятся: {files}",
            title = title,
            files = files.join(", ")
        ));
    }

    it["type"] = t.into();
    it[key] = body;
    it["notes"] = opt(&notes);
    it["fields"] = custom.into();
    it["passwordHistory"] = if history.is_empty() {
        Json::Null
    } else {
        history.into()
    };
    it
}

/// Имя вложения и текст закрытого ключа по настройкам KeeAgent; ключ в файле на диске
/// в JSON не положить.
fn ssh_private(e: &EntryRef<'_>) -> Option<(String, String)> {
    let settings = keeagent::parse(e.attachment_by_name(model::KEEAGENT_SETTINGS)?.data.get())?;
    let name = settings.attachment?;
    let key = String::from_utf8(e.attachment_by_name(&name)?.data.get().clone()).ok()?;
    Some((name, key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EntryPatch, detail, field_value};
    use crate::search::search;

    const SAMPLE: &str = include_str!("../tests/fixtures/bitwarden.json");

    #[test]
    fn imports_all_types() {
        let mut db = Database::new();
        let r = import(&mut db, SAMPLE).unwrap();
        assert_eq!(
            (r.logins, r.cards, r.identities, r.notes, r.ssh_keys),
            (2, 1, 1, 1, 1),
            "{r:?}"
        );
        assert_eq!(r.skipped_deleted, 1);
        assert!(r.review.iter().any(|x| x.contains("passkey")), "{r:?}");
        assert!(r.review.iter().any(|x| x.contains("связанное")), "{r:?}");

        let gh = &search(&db, "GitHub", 1)[0];
        assert_eq!(gh.group, "Bitwarden/Dev/Work");
        assert!(gh.has_otp);
        let d = detail(&db, &gh.id, true).unwrap();
        let get = |n: &str| {
            d.fields
                .iter()
                .find(|f| f.name == n)
                .and_then(|f| f.value.clone())
                .map(|v| v.expose().to_string())
        };
        assert_eq!(get("Password").as_deref(), Some("gh-pass"));
        assert_eq!(get("KP2A_URL").as_deref(), Some("https://gist.github.com"));
        assert_eq!(get("Recovery").as_deref(), Some("rc-123"));
        assert!(
            d.fields
                .iter()
                .find(|f| f.name == "Recovery")
                .unwrap()
                .protected,
            "hidden поле защищено"
        );
        assert_eq!(d.history.len(), 2, "история паролей перенесена");
        assert!(gh.tags.contains(&"Избранное".to_string()));

        let card = &search(&db, "Visa", 1)[0];
        assert_eq!(card.kind, EntryKind::Card);
        assert_eq!(
            field_value(&db, &card.id, "Expiry")
                .unwrap()
                .unwrap()
                .expose(),
            "04/29"
        );

        let steam = &search(&db, "Steam", 1)[0];
        let otp = field_value(&db, &steam.id, "otp").unwrap().unwrap();
        assert!(otp.expose().contains("encoder=steam"));

        let ssh = &search(&db, "server key", 1)[0];
        assert_eq!(ssh.kind, EntryKind::SshKey);
        assert_eq!(detail(&db, &ssh.id, false).unwrap().attachments.len(), 2);
    }

    #[test]
    fn reimport_skips_duplicates_and_reuses_folders() {
        let mut db = Database::new();
        let first = import(&mut db, SAMPLE).unwrap();
        let count = db.iter_all_entries().count();
        let again = import(&mut db, SAMPLE).unwrap();
        assert_eq!(again.total(), 0, "{again:?}");
        assert_eq!(again.skipped_duplicates, first.total());
        assert_eq!((again.folders, db.iter_all_entries().count()), (0, count));
        assert_eq!(db.root().groups().count(), 1, "одна группа «Bitwarden»");
    }

    #[test]
    fn repeated_field_names_do_not_overwrite() {
        let json = r#"{"encrypted":false,"folders":[],"items":[{"id":"1","type":1,"name":"Bank",
            "fields":[{"name":"Answer","value":"cat","type":0},{"name":"Answer","value":"dog","type":0},
                      {"name":"Password","value":"pin","type":1}],
            "login":{"username":"me","password":"real"}}]}"#;
        let mut db = Database::new();
        let r = import(&mut db, json).unwrap();
        let bank = &search(&db, "Bank", 1)[0];
        let get = |n: &str| {
            field_value(&db, &bank.id, n)
                .unwrap()
                .map(|v| v.expose().to_string())
        };
        assert_eq!(get("Password").as_deref(), Some("real"), "пароль не затёрт");
        assert_eq!(get("Password (2)").as_deref(), Some("pin"));
        assert_eq!(get("Answer").as_deref(), Some("cat"));
        assert_eq!(get("Answer (2)").as_deref(), Some("dog"));
        assert_eq!(r.review.len(), 2, "{r:?}");
    }

    #[test]
    fn rejects_encrypted_and_garbage() {
        assert!(matches!(
            import(&mut Database::new(), r#"{"encrypted":true,"items":[]}"#),
            Err(ImportError::Encrypted)
        ));
        assert!(matches!(
            import(&mut Database::new(), "not json"),
            Err(ImportError::Format(_))
        ));
    }

    #[test]
    fn totp_formats() {
        assert_eq!(
            totp_uri("jbsw y3dp", "A B"),
            "otpauth://totp/A+B?secret=JBSWY3DP&period=30&digits=6"
        );
        assert!(totp_uri("otpauth://totp/x?secret=AAAA", "x").starts_with("otpauth://totp/x"));
    }

    /// Ключ OpenSSH без пароля с открытым ключом ed25519 из единиц: агенту не годится,
    /// но структура файла настоящая.
    fn fake_openssh_key() -> String {
        let string = |v: &mut Vec<u8>, s: &[u8]| {
            v.extend_from_slice(&(s.len() as u32).to_be_bytes());
            v.extend_from_slice(s);
        };
        let mut blob = vec![];
        string(&mut blob, b"ssh-ed25519");
        string(&mut blob, &[1; 32]);
        let mut raw = b"openssh-key-v1\0".to_vec();
        string(&mut raw, b"none");
        string(&mut raw, b"none");
        string(&mut raw, b"");
        raw.extend_from_slice(&1u32.to_be_bytes());
        string(&mut raw, &blob);
        string(&mut raw, &[0; 8]);
        format!(
            "-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n",
            BASE64.encode(&raw)
        )
    }

    fn create(
        db: &mut Database,
        kind: EntryKind,
        group: Option<&str>,
        set: &[(&str, &str)],
    ) -> String {
        model::create_entry(
            db,
            &EntryPatch {
                kind: Some(kind),
                group: group.map(String::from),
                set: set.iter().map(|(n, v)| FieldSet::new(*n, *v)).collect(),
                ..Default::default()
            },
        )
        .unwrap()
    }

    /// Непустые поля записи с флагом защиты, без служебных.
    fn fields_of(db: &Database, id: &str) -> Vec<(String, String, bool)> {
        let e = db.entry(model::parse_entry_id(id).unwrap()).unwrap();
        let mut v: Vec<_> = e
            .fields
            .iter()
            .filter(|(_, v)| !v.get().is_empty())
            .map(|(k, v)| (k.clone(), v.get().clone(), v.is_protected()))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn export_roundtrip_through_import() {
        let mut src = Database::new();
        let work = model::add_group(&mut src, None, "Работа").unwrap();
        let mail = model::add_group(&mut src, Some(&work), "Почта").unwrap();

        let login = create(
            &mut src,
            EntryKind::Login,
            Some(&mail),
            &[
                ("Title", "Почта"),
                ("UserName", "ivan"),
                ("Password", "p1"),
                ("URL", "https://mail.example.org"),
                ("KP2A_URL", "https://m.example.org"),
                ("KP2A_URL_1", "https://imap.example.org"),
                ("otp", "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP"),
                ("Notes", "основной ящик"),
                ("Вопрос", "кот"),
                ("URL Match", "host"),
            ],
        );
        model::update_entry(
            &mut src,
            &login,
            &EntryPatch {
                tags: Some(vec!["Избранное".into()]),
                set: vec![
                    FieldSet {
                        name: "PIN".into(),
                        value: "4321".into(),
                        protected: Some(true),
                    },
                    FieldSet::new("Password", "p2"),
                ],
                ..Default::default()
            },
        )
        .unwrap();
        for p in ["p1", "p3"] {
            let patch = EntryPatch {
                set: vec![FieldSet::new("Password", p)],
                ..Default::default()
            };
            model::update_entry(&mut src, &login, &patch).unwrap();
        }
        let card = create(
            &mut src,
            EntryKind::Card,
            Some(&work),
            &[
                ("Title", "Visa"),
                ("Cardholder", "IVAN IVANOV"),
                ("Card Number", "4111111111111111"),
                ("Expiry", "04/29"),
                ("CVV", "123"),
                ("PIN", "0000"),
                ("Brand", "Visa"),
            ],
        );
        let identity = create(
            &mut src,
            EntryKind::Identity,
            None,
            &[
                ("Title", "Паспорт"),
                ("First Name", "Иван"),
                ("Last Name", "Иванов"),
                ("Address", "ул. Ленина, 1\nкв. 2\nподъезд 3\nэтаж 4"),
                ("City", "Москва"),
                ("Passport Number", "4510 123456"),
                ("Обращение", "Mr"),
            ],
        );
        let note = create(
            &mut src,
            EntryKind::Note,
            None,
            &[("Title", "Коды"), ("Notes", "1111 2222")],
        );
        model::add_attachment(&mut src, &note, "scan.pdf", b"PDF".to_vec()).unwrap();

        let ssh = create(
            &mut src,
            EntryKind::SshKey,
            None,
            &[
                ("Title", "server key"),
                ("Notes", "ssh-ed25519 AAAA old\n\nдля сервера"),
            ],
        );
        let key = fake_openssh_key();
        {
            let mut e = src.entry_mut(model::parse_entry_id(&ssh).unwrap()).unwrap();
            e.add_attachment(
                "id_ed25519",
                keepass::db::Value::protected(key.clone().into_bytes()),
            );
            e.add_attachment(
                model::KEEAGENT_SETTINGS,
                keepass::db::Value::unprotected(keeagent::generate("id_ed25519", false)),
            );
        }
        let (public, _, _) = openssh_public(&key).unwrap();
        model::update_entry(
            &mut src,
            &ssh,
            &EntryPatch {
                set: vec![FieldSet::new(
                    "Notes",
                    format!("{public} me@host\n\nдля сервера"),
                )],
                ..Default::default()
            },
        )
        .unwrap();

        let pem = SigningKey::random(&mut rand_core06::OsRng)
            .to_pkcs8_pem(LineEnding::LF)
            .unwrap()
            .to_string();
        // поля как у ключа, созданного в браузере (browser.rs)
        let field = |name: &str, value: String, protected: bool| FieldSet {
            name: name.into(),
            value: value.into(),
            protected: Some(protected),
        };
        let passkey = model::create_entry(
            &mut src,
            &EntryPatch {
                kind: Some(EntryKind::Passkey),
                set: vec![
                    FieldSet::new("Title", "webauthn.io"),
                    FieldSet::new("UserName", "octo"),
                    FieldSet::new("URL", "https://webauthn.io"),
                    field(passkey::USERNAME, "octo".into(), false),
                    field(passkey::CREDENTIAL_ID, B64U.encode(&[7; 32]), true),
                    field(passkey::PRIVATE_KEY, pem, true),
                    field(passkey::RELYING_PARTY, "webauthn.io".into(), false),
                    field(passkey::USER_HANDLE, B64U.encode(b"user-1"), true),
                    field(passkey::FLAG_BE, "1".into(), false),
                    field(passkey::FLAG_BS, "1".into(), false),
                ],
                ..Default::default()
            },
        )
        .unwrap();
        let wallet = create(
            &mut src,
            EntryKind::CryptoWallet,
            None,
            &[
                ("Title", "MetaMask"),
                (crate::wallet::SEED, "abandon ability"),
            ],
        );
        let gone = create(
            &mut src,
            EntryKind::Login,
            Some(&work),
            &[("Title", "Удалённая")],
        );
        model::delete_entry(&mut src, &gone).unwrap();

        let (json, report) = export(&src);
        assert_eq!((report.items, report.folders), (7, 2), "{report:?}");
        assert_eq!(
            report.attachments, 1,
            "только scan.pdf, ключ SSH ушёл в запись"
        );
        assert!(
            report.review.iter().any(|r| r.contains("scan.pdf")),
            "{report:?}"
        );
        assert!(
            report.review.iter().any(|r| r.starts_with("MetaMask:")),
            "{report:?}"
        );
        assert_eq!(report.review.len(), 2, "{report:?}");

        let doc: Json = serde_json::from_str(&json).unwrap();
        let folders: Vec<&str> = doc["folders"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        assert_eq!(folders, ["Работа", "Работа/Почта"]);
        let item = |name: &str| {
            doc["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["name"] == name)
                .unwrap()
                .clone()
        };
        let pk = item("webauthn.io");
        let cred = &pk["login"]["fido2Credentials"][0];
        assert_eq!(
            cred["credentialId"],
            format!("b64.{}", B64U.encode(&[7; 32]))
        );
        assert_eq!(
            (&cred["rpId"], &cred["keyCurve"]),
            (&json!("webauthn.io"), &json!("P-256"))
        );
        assert_eq!(pk["fields"], json!([]), "поля ключа доступа не дублируются");
        let gh = item("Почта");
        assert_eq!(gh["favorite"], true);
        assert_eq!(gh["login"]["uris"].as_array().unwrap().len(), 3);
        assert_eq!(
            gh["passwordHistory"].as_array().unwrap().len(),
            2,
            "p2 и p1, без текущего p3"
        );
        assert_eq!(item("Visa")["card"]["expMonth"], "4");
        assert_eq!(item("Visa")["card"]["expYear"], "2029");
        let key_item = item("server key");
        assert_eq!(key_item["type"], 5);
        assert_eq!(key_item["sshKey"]["publicKey"], format!("{public} me@host"));
        assert!(
            key_item["sshKey"]["keyFingerprint"]
                .as_str()
                .unwrap()
                .starts_with("SHA256:")
        );
        assert!(!json.contains("Удалённая"), "корзина не выгружается");

        let mut back = Database::new();
        let r = import(&mut back, &json).unwrap();
        assert!(r.review.is_empty(), "{r:?}");
        assert_eq!((r.total(), r.folders), (7, 2), "{r:?}");
        let find = |title: &str| {
            back.iter_all_entries()
                .find(|e| e.get_title() == Some(title))
                .map(|e| e.id().uuid().to_string())
                .unwrap()
        };
        for (id, title, kind) in [
            (&login, "Почта", EntryKind::Login),
            (&card, "Visa", EntryKind::Card),
            (&identity, "Паспорт", EntryKind::Identity),
            (&note, "Коды", EntryKind::Note),
            (&ssh, "server key", EntryKind::SshKey),
            (&passkey, "webauthn.io", EntryKind::Passkey),
            (&wallet, "MetaMask", EntryKind::Note),
        ] {
            let new = find(title);
            let e = back.entry(model::parse_entry_id(&new).unwrap()).unwrap();
            assert_eq!(model::kind_of(&e), kind, "{title}");
            assert_eq!(fields_of(&back, &new), fields_of(&src, id), "{title}");
        }
        let got = back
            .entry(model::parse_entry_id(&find("Почта")).unwrap())
            .unwrap();
        assert_eq!(
            model::group_path(&back, got.parent().id()),
            "Bitwarden/Работа/Почта"
        );
        assert_eq!(got.history.as_ref().unwrap().get_entries().len(), 2);
        assert!(got.tags.contains(&"Избранное".to_string()));
        assert_eq!(
            model::attachment(&back, &find("server key"), "id_bitwarden").unwrap(),
            key.as_bytes()
        );
    }

    #[test]
    fn ssh_key_without_attachment_and_bad_passkey_keep_data() {
        let mut db = Database::new();
        create(
            &mut db,
            EntryKind::SshKey,
            None,
            &[("Title", "k"), ("UserName", "git")],
        );
        create(
            &mut db,
            EntryKind::Passkey,
            None,
            &[
                ("Title", "p"),
                (passkey::PRIVATE_KEY, "not a pem"),
                (passkey::RELYING_PARTY, "x.org"),
            ],
        );
        let (json, report) = export(&db);
        assert_eq!(report.review.len(), 2, "{report:?}");
        let doc: Json = serde_json::from_str(&json).unwrap();
        let items = doc["items"].as_array().unwrap();
        let k = items.iter().find(|i| i["name"] == "k").unwrap();
        assert_eq!(
            (&k["type"], &k["fields"][0]["value"]),
            (&json!(2), &json!("git"))
        );
        let p = items.iter().find(|i| i["name"] == "p").unwrap();
        assert!(
            p["fields"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["name"] == passkey::PRIVATE_KEY && f["type"] == 1)
        );
    }

    #[test]
    fn expiry_and_url_helpers() {
        assert_eq!(card_expiry("04/29"), Some(("4".into(), "2029".into())));
        assert_eq!(card_expiry("12-2031"), Some(("12".into(), "2031".into())));
        assert_eq!(card_expiry("13/29"), None);
        assert_eq!(card_expiry("скоро"), None);
        assert_eq!(extra_url_index("KP2A_URL"), Some(0));
        assert_eq!(extra_url_index("KP2A_URL_12"), Some(12));
        assert_eq!(extra_url_index("KP2A_URLx"), None);
        assert_eq!(extra_url_index("URL"), None);
    }
}
