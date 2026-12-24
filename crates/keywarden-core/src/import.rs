//! Общее для импортёров (CSV, Bitwarden, 1Password, Proton Pass): папки источника, поля,
//! адреса, история паролей и пропуск дублей при повторном импорте.

use crate::bitwarden::ImportReport;
use crate::keeagent;
use crate::model::{self, EntryKind, EntryPatch, FieldSet, KEEAGENT_SETTINGS, ModelError};
use chrono::NaiveDateTime;
use keepass::Database;
use keepass::db::{Times, Value, fields};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};

type Result<T> = std::result::Result<T, ModelError>;

/// Название записи или «(без названия)».
pub fn title(name: &str) -> String {
    if name.trim().is_empty() {
        crate::tr!("(без названия)").to_string()
    } else {
        name.to_string()
    }
}

/// Строка из JSON: числа и логические значения тоже как текст, остальное пусто.
pub fn text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// Массив из JSON; null и отсутствие дают пустой.
pub fn list(v: &serde_json::Value) -> &[serde_json::Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// Время Unix в UTC; числа от 10^11 считаются миллисекундами (так пишет часть экспортов).
pub fn unix_time(t: i64) -> Option<NaiveDateTime> {
    let secs = if t.abs() >= 100_000_000_000 {
        t / 1000
    } else {
        t
    };
    (secs > 0)
        .then(|| chrono::DateTime::from_timestamp(secs, 0))
        .flatten()
        .map(|d| d.naive_utc())
}

/// "https://mail.example.org/x" -> "mail.example.org"
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|x| x.1).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    (!host.is_empty()).then(|| host.to_string())
}

/// Поле без затирания уже набранных: повтор имени получает номер « (2)», и это попадает в отчёт.
pub fn push_field(
    set: &mut Vec<FieldSet>,
    title: &str,
    name: &str,
    value: String,
    protected: bool,
    report: &mut ImportReport,
) {
    let mut name = name.to_string();
    if set.iter().any(|x| x.name == name) {
        let base = name.clone();
        let mut n = 2;
        while set.iter().any(|x| x.name == name) {
            name = format!("{base} ({n})");
            n += 1;
        }
        report.review.push(crate::tr!(
            "{title}: поле «{base}» повторяется, сохранено как «{name}»",
            title = title,
            base = base,
            name = name
        ));
    }
    set.push(FieldSet {
        name,
        value: value.into(),
        protected: Some(protected),
    });
}

/// Первый адрес в URL, остальные в KP2A_URL, KP2A_URL_1... (формат KeePass2Android и KeePassDX,
/// его понимает и KeePassXC). Пустые и повторы пропускаются.
pub fn push_urls(set: &mut Vec<FieldSet>, urls: &[String]) {
    let mut seen = HashSet::new();
    let urls: Vec<&String> = urls
        .iter()
        .filter(|u| !u.trim().is_empty() && seen.insert(u.as_str()))
        .collect();
    if let Some(first) = urls.first() {
        set.push(FieldSet::new(fields::URL, first.as_str()));
    }
    for (i, u) in urls.iter().skip(1).enumerate() {
        set.push(FieldSet {
            name: if i == 0 {
                "KP2A_URL".into()
            } else {
                format!("KP2A_URL_{i}")
            },
            value: u.as_str().into(),
            protected: Some(false),
        });
    }
}

/// Папки импорта: корень по имени источника и вложенные папки. Папка с тем же именем, что уже
/// есть в базе, берётся как есть: повторный импорт не плодит пустые копии.
pub struct Folders {
    pub root: String,
    known: HashMap<(String, String), String>,
}

impl Folders {
    pub fn new(db: &mut Database, source: &str) -> Result<Self> {
        let top = db.root().id().uuid().to_string();
        Ok(Self {
            root: find_or_add(db, &top, source)?.0,
            known: HashMap::new(),
        })
    }

    pub fn child(
        &mut self,
        db: &mut Database,
        parent: &str,
        name: &str,
        report: &mut ImportReport,
    ) -> Result<String> {
        let name = title(name.trim());
        let key = (parent.to_string(), name.clone());
        if let Some(id) = self.known.get(&key) {
            return Ok(id.clone());
        }
        let (id, created) = find_or_add(db, parent, &name)?;
        if created {
            report.folders += 1;
        }
        self.known.insert(key, id.clone());
        Ok(id)
    }

    /// Путь вида "A/B" внутри корня источника.
    pub fn path(
        &mut self,
        db: &mut Database,
        path: &str,
        report: &mut ImportReport,
    ) -> Result<String> {
        let mut parent = self.root.clone();
        for part in path.split('/').map(str::trim).filter(|p| !p.is_empty()) {
            parent = self.child(db, &parent, part, report)?;
        }
        Ok(parent)
    }
}

fn find_or_add(db: &mut Database, parent: &str, name: &str) -> Result<(String, bool)> {
    let bin = db.meta.recyclebin_uuid;
    let found = db
        .group(model::parse_group_id(parent)?)
        .ok_or(ModelError::GroupNotFound)?
        .groups()
        .find(|g| g.name == name && Some(g.id().uuid()) != bin)
        .map(|g| g.id().uuid().to_string());
    match found {
        Some(id) => Ok((id, false)),
        None => Ok((model::add_group(db, Some(parent), name)?, true)),
    }
}

/// Отпечатки записей, что были в базе до импорта (без корзины). У логина это тип, название,
/// логин, пароль и хост первого адреса; у остальных типов ещё все непустые поля и файлы, иначе
/// две разные карты или заметки с одним названием сошлись бы.
pub struct Existing(HashSet<[u8; 32]>);

impl Existing {
    pub fn new(db: &Database) -> Self {
        Self(
            db.iter_all_entries()
                .filter(|e| !model::in_recycle_bin(db, e.parent().id()))
                .map(|e| {
                    let kind = model::kind_of(&e);
                    let fields: Vec<(&str, &str)> = e
                        .fields
                        .iter()
                        .map(|(k, v)| (k.as_str(), v.get().as_str()))
                        .collect();
                    let files: Vec<[u8; 32]> = if kind == EntryKind::Login {
                        vec![]
                    } else {
                        e.attachments_named()
                            .filter(|(n, _)| *n != KEEAGENT_SETTINGS)
                            .map(|(_, a)| Sha256::digest(a.data.get()).into())
                            .collect()
                    };
                    fingerprint(kind, &fields, files)
                })
                .collect(),
        )
    }

    pub fn contains(&self, kind: EntryKind, set: &[FieldSet], files: &[&[u8]]) -> bool {
        let fields: Vec<(&str, &str)> = set
            .iter()
            .map(|f| (f.name.as_str(), f.value.expose()))
            .collect();
        let files = if kind == EntryKind::Login {
            vec![]
        } else {
            files.iter().map(|f| Sha256::digest(f).into()).collect()
        };
        self.0.contains(&fingerprint(kind, &fields, files))
    }
}

fn fingerprint(kind: EntryKind, all: &[(&str, &str)], mut files: Vec<[u8; 32]>) -> [u8; 32] {
    // последнее значение побеждает, как при записи полей в create_entry
    let map: BTreeMap<&str, &str> = all.iter().copied().filter(|(_, v)| !v.is_empty()).collect();
    let get = |k: &str| map.get(k).copied().unwrap_or_default();
    let mut h = Sha256::new();
    for part in [
        kind.as_str().to_string(),
        get(fields::TITLE).trim().to_lowercase(),
        get(fields::USERNAME).trim().to_lowercase(),
        get(fields::PASSWORD).to_string(),
        host_of(get(fields::URL).trim())
            .unwrap_or_default()
            .to_lowercase(),
    ] {
        h.update(part.as_bytes());
        h.update([0]);
    }
    if kind != EntryKind::Login {
        let main = [
            fields::TITLE,
            fields::USERNAME,
            fields::PASSWORD,
            fields::URL,
        ];
        for (k, v) in map.iter().filter(|(k, _)| !main.contains(k)) {
            h.update(k.as_bytes());
            h.update([0]);
            h.update(v.as_bytes());
            h.update([0]);
        }
        files.sort();
        for f in files {
            h.update(f);
        }
    }
    h.finalize().into()
}

/// Запись из чужого формата, готовая к добавлению.
pub struct NewEntry {
    pub kind: EntryKind,
    pub group: String,
    pub set: Vec<FieldSet>,
    pub tags: Vec<String>,
    /// имя файла и закрытый ключ SSH: ляжет вложением с настройками KeeAgent, как у KeePassXC
    pub ssh_key: Option<(&'static str, String)>,
    pub files: Vec<(String, Vec<u8>)>,
    /// старые пароли и когда их сменили
    pub history: Vec<(String, Option<NaiveDateTime>)>,
    pub created: Option<NaiveDateTime>,
    pub modified: Option<NaiveDateTime>,
}

impl NewEntry {
    pub fn new(kind: EntryKind, group: String, set: Vec<FieldSet>) -> Self {
        Self {
            kind,
            group,
            set,
            tags: vec![],
            ssh_key: None,
            files: vec![],
            history: vec![],
            created: None,
            modified: None,
        }
    }
}

/// Добавить запись, если такой ещё нет; тип записи считается в отчёте. После всех записей
/// вызывающий делает `db.remove_unused_attachments()`, чтобы вложения истории зарегистрировались.
pub fn add(
    db: &mut Database,
    existing: &Existing,
    entry: NewEntry,
    report: &mut ImportReport,
) -> Result<()> {
    let mut files: Vec<&[u8]> = entry.files.iter().map(|(_, d)| d.as_slice()).collect();
    if let Some((_, k)) = &entry.ssh_key {
        files.push(k.as_bytes());
    }
    if existing.contains(entry.kind, &entry.set, &files) {
        report.skipped_duplicates += 1;
        return Ok(());
    }
    let title = entry
        .set
        .iter()
        .find(|f| f.name == fields::TITLE)
        .map(|f| f.value.expose().to_string())
        .unwrap_or_default();
    match entry.kind {
        EntryKind::Card => report.cards += 1,
        EntryKind::Identity => report.identities += 1,
        EntryKind::Note | EntryKind::SshHost | EntryKind::CryptoWallet => report.notes += 1,
        EntryKind::SshKey => report.ssh_keys += 1,
        EntryKind::Login | EntryKind::Passkey => report.logins += 1,
    }
    if entry.kind == EntryKind::SshKey
        && !entry
            .ssh_key
            .as_ref()
            .is_some_and(|(_, p)| p.contains("BEGIN OPENSSH PRIVATE KEY"))
    {
        report.review.push(crate::tr!(
            "{title}: ключ SSH не в формате OpenSSH, агент его не возьмёт",
            title = title
        ));
    }
    let id = model::create_entry(
        db,
        &EntryPatch {
            kind: Some(entry.kind),
            group: Some(entry.group),
            tags: (!entry.tags.is_empty()).then_some(entry.tags),
            set: entry.set,
            remove: vec![],
            expires: None,
            autotype: None,
        },
    )?;
    let mut e = db
        .entry_mut(model::parse_entry_id(&id)?)
        .ok_or(ModelError::EntryNotFound)?;
    if let Some((file, pk)) = entry.ssh_key.filter(|(_, k)| !k.is_empty()) {
        e.add_attachment(file, Value::protected(pk.into_bytes()));
        e.add_attachment(
            KEEAGENT_SETTINGS,
            Value::unprotected(keeagent::generate(file, false)),
        );
    }
    for (name, data) in entry.files {
        e.add_attachment(name, Value::protected(data));
    }
    // старые пароли в историю записи, как будто пароль меняли в Keywarden
    let mut olds = entry.history;
    olds.retain(|(p, _)| !p.is_empty());
    olds.sort_by_key(|(_, t)| *t);
    if !olds.is_empty() {
        let mut history = e.history.clone().unwrap_or_default();
        for (password, when) in olds {
            let mut v = (*e).clone();
            v.history = None;
            v.set_protected(fields::PASSWORD, password);
            v.times.last_modification = when.or(Some(Times::epoch()));
            history.add_entry(v);
        }
        e.history = Some(history);
    }
    if let Some(c) = entry.created {
        e.times.creation = Some(c);
    }
    if let Some(m) = entry.modified {
        e.times.last_modification = Some(m);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(title: &str, user: &str, pass: &str, url: &str) -> Vec<FieldSet> {
        vec![
            FieldSet::new(fields::TITLE, title),
            FieldSet::new(fields::USERNAME, user),
            FieldSet::new(fields::PASSWORD, pass),
            FieldSet::new(fields::URL, url),
            FieldSet::new(fields::NOTES, "заметка"),
        ]
    }

    #[test]
    fn duplicates_by_kind_title_login_password_and_host() {
        let mut db = Database::new();
        let mut r = ImportReport::default();
        let existing = Existing::new(&db);
        let root = db.root().id().uuid().to_string();
        add(
            &mut db,
            &existing,
            NewEntry::new(
                EntryKind::Login,
                root.clone(),
                login("GitHub", "Octo", "pw", "https://github.com/login"),
            ),
            &mut r,
        )
        .unwrap();
        let note = |text: &str| {
            vec![
                FieldSet::new(fields::TITLE, "Коды"),
                FieldSet::new(fields::NOTES, text),
            ]
        };
        add(
            &mut db,
            &existing,
            NewEntry::new(EntryKind::Note, root.clone(), note("один")),
            &mut r,
        )
        .unwrap();

        let existing = Existing::new(&db);
        let mut set = login("github", "octo", "pw", "https://GitHub.com/other");
        set[4] = FieldSet::new(fields::NOTES, "другая заметка");
        assert!(
            existing.contains(EntryKind::Login, &set, &[]),
            "регистр и путь адреса не важны"
        );
        assert!(!existing.contains(
            EntryKind::Login,
            &login("GitHub", "octo", "PW", "https://github.com"),
            &[]
        ));
        assert!(!existing.contains(
            EntryKind::Login,
            &login("GitHub", "octo", "pw", "https://gist.github.com"),
            &[]
        ));
        assert!(!existing.contains(
            EntryKind::Note,
            &login("GitHub", "octo", "pw", "https://github.com"),
            &[]
        ));
        assert!(existing.contains(EntryKind::Note, &note("один"), &[]));
        assert!(
            !existing.contains(EntryKind::Note, &note("два"), &[]),
            "заметки с разным текстом"
        );

        // в корзине записи не считаются
        let ids: Vec<String> = db
            .iter_all_entries()
            .map(|e| e.id().uuid().to_string())
            .collect();
        for id in ids {
            model::delete_entry(&mut db, &id).unwrap();
        }
        assert!(!Existing::new(&db).contains(EntryKind::Note, &note("один"), &[]));
    }

    #[test]
    fn folders_are_reused() {
        let mut db = Database::new();
        let mut r = ImportReport::default();
        let mut f = Folders::new(&mut db, "Источник").unwrap();
        let a = f.path(&mut db, "A/B", &mut r).unwrap();
        assert_eq!(r.folders, 2);
        let mut again = Folders::new(&mut db, "Источник").unwrap();
        assert_eq!(again.root, f.root);
        assert_eq!(again.path(&mut db, " A / B ", &mut r).unwrap(), a);
        assert_eq!(r.folders, 2, "новых папок нет");
        assert_eq!(db.root().groups().count(), 1);
    }

    #[test]
    fn unix_seconds_and_millis() {
        let s = unix_time(1_700_000_000).unwrap();
        assert_eq!(unix_time(1_700_000_000_000), Some(s));
        assert_eq!(unix_time(0), None);
    }
}
