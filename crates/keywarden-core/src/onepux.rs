//! Импорт 1Password из .1pux (1Password Unencrypted Export): ZIP с `export.data` (JSON:
//! accounts → vaults → items) и файлами вложений в `files/<documentId>__<имя>`.
//!
//! Формат: support.1password.com/1pux-format, поля сверены с импортёрами KeePassXC
//! (OPUXReader.cpp) и Bitwarden (onepassword-1pux-importer.ts). Всё кладётся в группу
//! «1Password», сейфы становятся подгруппами.

use crate::bitwarden::{ImportReport, totp_uri};
use crate::import::{self, Existing, Folders, NewEntry, list, text};
use crate::model::{EntryKind, FieldSet, ModelError};
use crate::zip::{Zip, ZipError};
use keepass::Database;
use keepass::db::fields;
use serde_json::Value;

#[derive(Debug, thiserror::Error)]
pub enum OnePuxError {
    #[error("{}", crate::tr!("это не экспорт 1Password (.1pux): {e}", e = .0))]
    Format(String),
    #[error(transparent)]
    Zip(#[from] ZipError),
    #[error(transparent)]
    Model(#[from] ModelError),
}

pub fn import(db: &mut Database, bytes: &[u8]) -> Result<ImportReport, OnePuxError> {
    let zip = Zip::open(bytes)?;
    let data = zip.read("export.data")?.ok_or_else(|| {
        OnePuxError::Format(crate::tr!("в архиве нет {name}", name = "export.data"))
    })?;
    let export: Value =
        serde_json::from_slice(&data).map_err(|e| OnePuxError::Format(e.to_string()))?;
    let accounts = export["accounts"]
        .as_array()
        .ok_or_else(|| OnePuxError::Format(crate::tr!("в архиве нет {name}", name = "accounts")))?;

    let mut report = ImportReport::default();
    let existing = Existing::new(db);
    let mut folders = Folders::new(db, "1Password")?;
    for vault in accounts.iter().flat_map(|a| list(&a["vaults"])) {
        let root = folders.root.clone();
        let group = folders.child(db, &root, &text(&vault["attrs"]["name"]), &mut report)?;
        for item in list(&vault["items"]) {
            // в формате есть только active и archived; прочее считаем удалённым
            if !matches!(text(&item["state"]).as_str(), "" | "active" | "archived") {
                report.skipped_deleted += 1;
                continue;
            }
            let entry = read_item(item, &zip, group.clone(), &mut report)?;
            import::add(db, &existing, entry, &mut report)?;
        }
    }
    db.remove_unused_attachments();
    Ok(report)
}

/// Значение поля раздела: вид (первый ключ объекта `value`) и само значение.
fn field_value(field: &Value) -> Option<(&str, &Value)> {
    field["value"]
        .as_object()?
        .iter()
        .find(|(_, v)| !v.is_null())
        .map(|(k, v)| (k.as_str(), v))
}

/// 202904 → "04/29" (срок карты, как в шаблоне Keywarden) или "04/2029".
fn month_year(v: &Value, short: bool) -> String {
    let n = text(v);
    if n.len() != 6 {
        return n;
    }
    let (y, m) = n.split_at(4);
    if short {
        format!("{m}/{}", &y[2..])
    } else {
        format!("{m}/{y}")
    }
}

fn read_item(
    item: &Value,
    zip: &Zip<'_>,
    group: String,
    report: &mut ImportReport,
) -> Result<NewEntry, OnePuxError> {
    let overview = &item["overview"];
    let details = &item["details"];
    let kind = match text(&item["categoryUuid"]).as_str() {
        "001" | "005" => EntryKind::Login,
        "002" => EntryKind::Card,
        "004" => EntryKind::Identity,
        "114" => EntryKind::SshKey,
        _ => EntryKind::Note,
    };
    let title = import::title(&text(&overview["title"]));
    let mut set = vec![FieldSet::new(fields::TITLE, title.clone())];
    let (mut user, mut pass, mut otp) = (String::new(), String::new(), String::new());
    let mut extra: Vec<(String, String, bool)> = vec![];
    let mut notes = text(&details["notesPlain"]);
    let mut entry = NewEntry::new(kind, group, vec![]);

    for f in list(&details["loginFields"]) {
        let value = text(&f["value"]);
        match text(&f["designation"]).to_lowercase().as_str() {
            "username" => user = value,
            "password" => pass = value,
            _ if !value.is_empty() => {
                let name = [text(&f["name"]), text(&f["id"])]
                    .into_iter()
                    .find(|n| !n.is_empty())
                    .unwrap_or_default();
                extra.push((name, value, text(&f["fieldType"]) == "P"));
            }
            _ => {}
        }
    }
    if pass.is_empty() {
        pass = text(&details["password"]);
    }

    for section in list(&details["sections"]) {
        for f in list(&section["fields"]) {
            let Some((what, v)) = field_value(f) else {
                continue;
            };
            let id = text(&f["id"]);
            let name = [text(&f["title"]), id.clone(), text(&section["title"])]
                .into_iter()
                .find(|n| !n.trim().is_empty())
                .unwrap_or_default();
            let value = match what {
                "email" => match v {
                    Value::Object(_) => text(&v["email_address"]),
                    _ => text(v),
                },
                "date" => v
                    .as_i64()
                    .and_then(import::unix_time)
                    .map(|t| t.format("%Y-%m-%d").to_string())
                    .unwrap_or_else(|| text(v)),
                "monthYear" => month_year(v, kind == EntryKind::Card && id == "expiry"),
                "address" => {
                    let a = |k: &str| text(&v[k]);
                    if kind == EntryKind::Identity {
                        for (field, key) in [
                            ("Address", "street"),
                            ("City", "city"),
                            ("State", "state"),
                            ("Postal Code", "zip"),
                            ("Country", "country"),
                        ] {
                            if !a(key).is_empty() {
                                set.push(FieldSet::new(field, a(key)));
                            }
                        }
                        continue;
                    }
                    let line = [a("city"), a("state"), a("zip")]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(", ");
                    [a("street"), line, a("country")]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n")
                }
                "sshKey" => {
                    // в metadata ключ всегда PKCS#8, а privateKey бывает в разном виде
                    let key = [&v["metadata"]["privateKey"], &v["privateKey"]]
                        .into_iter()
                        .map(text)
                        .find(|k| !k.is_empty());
                    if let Some(k) = key {
                        entry.ssh_key = Some(("id_1password", k));
                    }
                    let public = text(&v["metadata"]["publicKey"]);
                    if !public.is_empty() {
                        notes = if notes.is_empty() {
                            public
                        } else {
                            format!("{public}\n\n{notes}")
                        };
                    }
                    continue;
                }
                "file" => {
                    attach(
                        zip,
                        &title,
                        &v["fileName"],
                        &v["documentId"],
                        &mut entry,
                        report,
                    )?;
                    continue;
                }
                "string" | "concealed" | "totp" | "phone" | "url" | "menu" | "gender"
                | "creditCardType" | "creditCardNumber" | "reference" => text(v),
                other => {
                    report.review.push(crate::tr!(
                        "{title}: поле «{name}» вида {kind} не переносится",
                        title = title,
                        name = name,
                        kind = other
                    ));
                    continue;
                }
            };
            if value.is_empty() {
                continue;
            }
            let template = match (kind, id.as_str(), what) {
                (_, _, "totp") if otp.is_empty() => {
                    otp = value;
                    continue;
                }
                (EntryKind::Login, _, _) if user.is_empty() && name == "username" => {
                    user = value;
                    continue;
                }
                (EntryKind::Login, _, _) if pass.is_empty() && name == "password" => {
                    pass = value;
                    continue;
                }
                (EntryKind::Card, "cardholder", _) => "Cardholder",
                (EntryKind::Card, "ccnum", _) => "Card Number",
                (EntryKind::Card, "cvv", _) => "CVV",
                (EntryKind::Card, "expiry", _) => "Expiry",
                (EntryKind::Card, "type", _) => "Brand",
                (EntryKind::Card, "pin", _) => "PIN",
                (EntryKind::Identity, "firstname", _) => "First Name",
                (EntryKind::Identity, "initial", _) => "Middle Name",
                (EntryKind::Identity, "lastname", _) => "Last Name",
                (EntryKind::Identity, "defphone", _) => "Phone",
                (EntryKind::Identity, "company", _) => "Company",
                (EntryKind::Identity, "email", _) => "Email",
                (EntryKind::Identity, "username", _) if user.is_empty() => {
                    user = value;
                    continue;
                }
                _ => {
                    extra.push((name, value, matches!(what, "concealed" | "totp")));
                    continue;
                }
            };
            if set.iter().any(|f| f.name == template) {
                extra.push((name, value, what == "concealed"));
            } else {
                set.push(FieldSet::new(template, value));
            }
        }
    }

    let doc = &details["documentAttributes"];
    if doc.is_object() {
        attach(
            zip,
            &title,
            &doc["fileName"],
            &doc["documentId"],
            &mut entry,
            report,
        )?;
    }

    set.push(FieldSet::new(fields::USERNAME, user));
    set.push(FieldSet::new(fields::PASSWORD, pass));
    let urls: Vec<String> = std::iter::once(text(&overview["url"]))
        .chain(list(&overview["urls"]).iter().map(|u| text(&u["url"])))
        .collect();
    import::push_urls(&mut set, &urls);
    if !otp.is_empty() {
        set.push(FieldSet::new(fields::OTP, totp_uri(&otp, &title)));
    }
    for (name, value, protected) in extra {
        import::push_field(&mut set, &title, &name, value, protected, report);
    }
    set.push(FieldSet::new(fields::NOTES, notes));
    entry.set = set;

    entry.tags = list(&overview["tags"])
        .iter()
        .map(text)
        .filter(|t| !t.is_empty())
        .collect();
    if !matches!(text(&item["favIndex"]).as_str(), "" | "0") {
        entry.tags.push(crate::tr!("Избранное").to_string());
    }
    if text(&item["state"]) == "archived" {
        entry.tags.push(crate::tr!("Архив").to_string());
    }
    entry.history = list(&details["passwordHistory"])
        .iter()
        .map(|h| {
            (
                text(&h["value"]),
                h["time"].as_i64().and_then(import::unix_time),
            )
        })
        .collect();
    entry.created = item["createdAt"].as_i64().and_then(import::unix_time);
    entry.modified = item["updatedAt"].as_i64().and_then(import::unix_time);
    Ok(entry)
}

/// Файл из `files/`: KeePassXC ищет `<documentId>__<имя>`, но в примерах 1Password бывают
/// и три подчёркивания, поэтому берём любой файл с этим documentId.
fn attach(
    zip: &Zip<'_>,
    title: &str,
    name: &Value,
    doc: &Value,
    entry: &mut NewEntry,
    report: &mut ImportReport,
) -> Result<(), ZipError> {
    let (name, doc) = (text(name), text(doc));
    let exact = format!("files/{doc}__{name}");
    let path = if zip.contains(&exact) {
        Some(exact)
    } else {
        let prefix = format!("files/{doc}_");
        zip.names()
            .find(|n| !doc.is_empty() && n.starts_with(&prefix))
            .map(String::from)
    };
    match path {
        Some(p) => {
            if let Some(data) = zip.read(&p)? {
                entry.files.push((import::title(&name), data));
            }
        }
        None => report.review.push(crate::tr!(
            "{title}: вложение «{name}» не найдено в архиве",
            title = title,
            name = name
        )),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{self, EntrySummary, detail};

    fn by_title(db: &Database, title: &str) -> EntrySummary {
        db.iter_all_entries()
            .find(|e| e.get_title() == Some(title))
            .map(|e| model::summary(&e))
            .unwrap_or_else(|| panic!("нет записи «{title}»"))
    }

    const DATA: &[u8] = include_bytes!("../tests/fixtures/import/1password.json");

    fn archive() -> Vec<u8> {
        crate::zip::build(&[
            (
                "export.attributes",
                br#"{"version":3,"description":"1Password Unencrypted Export"}"#,
                false,
            ),
            ("export.data", DATA, true),
            ("files/doc1__passport.pdf", b"%PDF-1", true),
            ("files/doc2__scan.png", b"PNG", false),
        ])
    }

    fn get(db: &Database, id: &str, field: &str) -> Option<String> {
        model::field_value(db, id, field)
            .unwrap()
            .map(|v| v.expose().to_string())
    }

    #[test]
    fn imports_all_categories() {
        let mut db = Database::new();
        let r = import(&mut db, &archive()).unwrap();
        assert_eq!(
            (r.logins, r.cards, r.identities, r.notes, r.ssh_keys),
            (2, 1, 1, 3, 1),
            "{r:?}"
        );
        assert_eq!((r.skipped_deleted, r.folders), (1, 2), "{r:?}");

        let login = &by_title(&db, "Dropbox");
        assert_eq!(login.group, "1Password/Personal");
        assert_eq!(login.kind, EntryKind::Login);
        assert_eq!(login.username, "wendy@example.com");
        assert!(login.tags.contains(&"Избранное".to_string()));
        assert!(login.tags.contains(&"work".to_string()));
        assert_eq!(
            get(&db, &login.id, "Password").as_deref(),
            Some("most-secure-password-ever!")
        );
        assert_eq!(
            get(&db, &login.id, "KP2A_URL").as_deref(),
            Some("https://dropbox.com/login")
        );
        assert!(
            get(&db, &login.id, "otp")
                .unwrap()
                .contains("secret=JBSWY3DPEHPK3PXP")
        );
        assert_eq!(get(&db, &login.id, "PIN").as_deref(), Some("12345"));
        assert_eq!(
            get(&db, &login.id, "Recovery email").as_deref(),
            Some("backup@example.com")
        );
        assert_eq!(get(&db, &login.id, "Since").as_deref(), Some("2021-02-26"));
        assert_eq!(get(&db, &login.id, "remember").as_deref(), Some("✓"));
        let d = detail(&db, &login.id, false).unwrap();
        assert!(d.fields.iter().find(|f| f.name == "PIN").unwrap().protected);
        assert_eq!(d.history.len(), 1);
        assert_eq!(d.notes, "This is a note. *bold*!");
        assert_eq!(d.created.as_deref(), Some("2021-02-26 00:22:36"));
        assert_eq!(d.attachments[0].name, "scan.png");

        let pw = &by_title(&db, "Router admin");
        assert_eq!(
            get(&db, &pw.id, "Password").as_deref(),
            Some("GBq[AGb]4*Si3tjwuab^")
        );
        assert!(pw.tags.contains(&"Архив".to_string()));

        let card = &by_title(&db, "Visa");
        assert_eq!(card.kind, EntryKind::Card);
        assert_eq!(card.group, "1Password/Shared");
        for (f, v) in [
            ("Cardholder", "Fred Engels"),
            ("Card Number", "4111111111111111"),
            ("CVV", "1312"),
            ("Expiry", "12/29"),
            ("Brand", "visa"),
            ("valid from", "01/2001"),
        ] {
            assert_eq!(get(&db, &card.id, f).as_deref(), Some(v), "{f}");
        }

        let id = &by_title(&db, "Wendy");
        assert_eq!(id.kind, EntryKind::Identity);
        for (f, v) in [
            ("First Name", "Wendy"),
            ("Last Name", "Appleseed"),
            ("Address", "1 Main St"),
            ("City", "Toronto"),
            ("Country", "ca"),
            ("Email", "wendy@example.com"),
            ("occupation", "Engineer"),
        ] {
            assert_eq!(get(&db, &id.id, f).as_deref(), Some(v), "{f}");
        }

        let ssh = &by_title(&db, "Deploy key");
        assert_eq!(ssh.kind, EntryKind::SshKey);
        assert!(
            model::attachment(&db, &ssh.id, "id_1password")
                .unwrap()
                .starts_with(b"-----BEGIN PRIVATE KEY")
        );
        assert!(
            detail(&db, &ssh.id, false)
                .unwrap()
                .notes
                .starts_with("ssh-ed25519 AAAA")
        );
        assert!(
            r.review.iter().any(|x| x.starts_with("Deploy key:")),
            "PKCS#8, не OpenSSH: {r:?}"
        );

        let doc = &by_title(&db, "Passport scan");
        assert_eq!(doc.kind, EntryKind::Note);
        assert_eq!(
            model::attachment(&db, &doc.id, "passport.pdf").unwrap(),
            b"%PDF-1"
        );

        let server = &by_title(&db, "Prod DB");
        assert_eq!(
            server.kind,
            EntryKind::Note,
            "прочие категории: заметка с полями"
        );
        assert_eq!(get(&db, &server.id, "password").as_deref(), Some("db-pass"));
        assert!(r.review.iter().any(|x| x.contains("missing.txt")), "{r:?}");
    }

    #[test]
    fn reimport_skips_duplicates() {
        let mut db = Database::new();
        let first = import(&mut db, &archive()).unwrap();
        let count = db.iter_all_entries().count();
        let again = import(&mut db, &archive()).unwrap();
        assert_eq!(
            (again.total(), again.skipped_duplicates),
            (0, first.total()),
            "{again:?}"
        );
        assert_eq!(db.iter_all_entries().count(), count);
    }

    #[test]
    fn rejects_other_files() {
        assert!(matches!(
            import(&mut Database::new(), b"{}"),
            Err(OnePuxError::Zip(ZipError::NotZip))
        ));
        let no_data = crate::zip::build(&[("readme.txt", b"hi", false)]);
        assert!(matches!(
            import(&mut Database::new(), &no_data),
            Err(OnePuxError::Format(_))
        ));
        let bad = crate::zip::build(&[("export.data", b"not json", false)]);
        assert!(matches!(
            import(&mut Database::new(), &bad),
            Err(OnePuxError::Format(_))
        ));
    }

    #[test]
    fn month_year_formats() {
        assert_eq!(month_year(&serde_json::json!(202904), true), "04/29");
        assert_eq!(month_year(&serde_json::json!(200101), false), "01/2001");
        assert_eq!(month_year(&serde_json::json!(5), false), "5");
    }
}
