//! Импорт Proton Pass: ZIP с `Proton Pass/data.json` и вложениями в `Proton Pass/files/`
//! или голый `data.json`. Зашифрованный экспорт (PGP, `data.pgp`) не читается.
//!
//! Схема сверена с кодом Proton (WebClients: packages/pass/lib/export, import/providers/protonpass)
//! и импортёром Bitwarden (protonpass-json-importer.ts). Всё кладётся в группу «Proton Pass»,
//! сейфы и папки внутри них становятся подгруппами.

use crate::bitwarden::{ImportReport, totp_uri};
use crate::import::{self, Existing, Folders, NewEntry, list, text};
use crate::model::{EntryKind, FieldSet, ModelError};
use crate::zip::{self, Zip, ZipError};
use keepass::Database;
use keepass::db::fields;
use serde_json::Value;
use std::collections::HashMap;

const DATA: &str = "Proton Pass/data.json";
const ENCRYPTED: &str = "Proton Pass/data.pgp";
const FILES: &str = "Proton Pass/files/";

#[derive(Debug, thiserror::Error)]
pub enum ProtonError {
    #[error("{}", crate::tr!("это не экспорт Proton Pass: {e}", e = .0))]
    Format(String),
    #[error(
        "{}",
        crate::tr!("экспорт Proton Pass зашифрован; выгрузите его без шифрования (ZIP или JSON, не PGP)")
    )]
    Encrypted,
    #[error(transparent)]
    Zip(#[from] ZipError),
    #[error(transparent)]
    Model(#[from] ModelError),
}

/// Поля документа Proton Pass и шаблона Keywarden. Остальные строковые поля документа
/// (день рождения, сайт, соцсети, работа) переносятся своими полями под теми же именами.
const IDENTITY: [(&str, &str); 14] = [
    ("firstName", "First Name"),
    ("middleName", "Middle Name"),
    ("lastName", "Last Name"),
    ("email", "Email"),
    ("phoneNumber", "Phone"),
    ("company", "Company"),
    ("streetAddress", "Address"),
    ("city", "City"),
    ("stateOrProvince", "State"),
    ("zipOrPostalCode", "Postal Code"),
    ("countryOrRegion", "Country"),
    ("passportNumber", "Passport Number"),
    ("licenseNumber", "License Number"),
    ("socialSecurityNumber", "SSN"),
];

pub fn import(db: &mut Database, bytes: &[u8]) -> Result<ImportReport, ProtonError> {
    let head = bytes
        .strip_prefix("\u{feff}".as_bytes())
        .unwrap_or(bytes)
        .trim_ascii_start();
    let archive = if zip::is_zip(bytes) {
        Some(Zip::open(bytes)?)
    } else {
        None
    };
    let data = match &archive {
        Some(z) if z.contains(ENCRYPTED) => return Err(ProtonError::Encrypted),
        Some(z) => z
            .read(DATA)?
            .ok_or_else(|| ProtonError::Format(crate::tr!("в архиве нет {name}", name = DATA)))?,
        // PGP в текстовом виде или двоичные пакеты OpenPGP (старший бит первого байта)
        None if head.starts_with(b"-----BEGIN PGP")
            || head.first().is_some_and(|b| b & 0x80 != 0) =>
        {
            return Err(ProtonError::Encrypted);
        }
        None => head.to_vec(),
    };
    let export: Value =
        serde_json::from_slice(&data).map_err(|e| ProtonError::Format(e.to_string()))?;
    if export["encrypted"] == Value::Bool(true) {
        return Err(ProtonError::Encrypted);
    }
    let vaults = export["vaults"]
        .as_object()
        .ok_or_else(|| ProtonError::Format(crate::tr!("в архиве нет {name}", name = "vaults")))?;

    let mut report = ImportReport::default();
    let existing = Existing::new(db);
    let mut folders = Folders::new(db, "Proton Pass")?;
    for vault in vaults.values() {
        let root = folders.root.clone();
        let vault_group = folders.child(db, &root, &text(&vault["name"]), &mut report)?;
        // папки (новые версии Proton Pass): родитель может идти в списке после потомка
        let by_id: HashMap<String, (String, String)> = list(&vault["folders"])
            .iter()
            .map(|f| {
                (
                    text(&f["folderId"]),
                    (text(&f["parentFolderId"]), text(&f["name"])),
                )
            })
            .collect();
        let mut groups: HashMap<String, String> = HashMap::new();
        for id in list(&vault["folders"]).iter().map(|f| text(&f["folderId"])) {
            let mut chain = vec![];
            let mut cur = &id;
            // 32 уровня хватит любому экспорту и не даст зациклиться на петле в родителях
            while let Some((parent, name)) = by_id.get(cur).filter(|_| chain.len() < 32) {
                chain.push(name.as_str());
                cur = parent;
            }
            let mut group = vault_group.clone();
            for name in chain.iter().rev() {
                group = folders.child(db, &group, name, &mut report)?;
            }
            groups.insert(id, group);
        }
        for item in list(&vault["items"]) {
            // 2: в корзине
            if item["state"].as_i64() == Some(2) {
                report.skipped_deleted += 1;
                continue;
            }
            let group = groups
                .get(&text(&item["folderId"]))
                .unwrap_or(&vault_group)
                .clone();
            let entry = read_item(item, archive.as_ref(), group, &mut report)?;
            import::add(db, &existing, entry, &mut report)?;
        }
    }
    db.remove_unused_attachments();
    Ok(report)
}

/// Свои поля Proton Pass (extraFields и поля разделов): text, hidden, totp, timestamp.
fn push_extra(set: &mut Vec<FieldSet>, title: &str, f: &Value, report: &mut ImportReport) {
    let data = &f["data"];
    let (value, protected) = match text(&f["type"]).as_str() {
        "totp" => (text(&data["totpUri"]), true),
        "hidden" => (text(&data["content"]), true),
        "timestamp" => {
            let t = &data["timestamp"];
            let date = t
                .as_i64()
                .and_then(import::unix_time)
                .map(|d| d.format("%Y-%m-%d").to_string());
            (date.unwrap_or_else(|| text(t)), false)
        }
        _ => (text(&data["content"]), false),
    };
    if !value.is_empty() {
        import::push_field(set, title, &text(&f["fieldName"]), value, protected, report);
    }
}

fn push_sections(
    set: &mut Vec<FieldSet>,
    title: &str,
    sections: &Value,
    report: &mut ImportReport,
) {
    for s in list(sections) {
        for f in list(&s["sectionFields"]) {
            push_extra(set, title, f, report);
        }
    }
}

/// Имя файла в экспорте: `<имя>.<id>.<расширение>` или `<имя>.<id>`, где id шестнадцатеричный.
fn original_name(exported: &str) -> String {
    let is_id = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit());
    if let Some((rest, ext)) = exported.rsplit_once('.') {
        if let Some((base, id)) = rest.rsplit_once('.')
            && is_id(id)
            && !base.is_empty()
        {
            return format!("{base}.{ext}");
        }
        if is_id(ext) && !rest.is_empty() {
            return rest.to_string();
        }
    }
    exported.to_string()
}

fn read_item(
    item: &Value,
    archive: Option<&Zip<'_>>,
    group: String,
    report: &mut ImportReport,
) -> Result<NewEntry, ZipError> {
    let data = &item["data"];
    let content = &data["content"];
    let title = import::title(&text(&data["metadata"]["name"]));
    let mut notes = text(&data["metadata"]["note"]);
    let mut set = vec![FieldSet::new(fields::TITLE, title.clone())];
    let mut entry = NewEntry::new(EntryKind::Note, group, vec![]);
    let c = |k: &str| text(&content[k]);

    entry.kind = match text(&data["type"]).as_str() {
        "login" => {
            // до версии 1.18 логин лежал в username
            let email = c("itemEmail");
            let user = [c("itemUsername"), email.clone(), c("username")]
                .into_iter()
                .find(|u| !u.is_empty())
                .unwrap_or_default();
            set.push(FieldSet::new(fields::USERNAME, user.clone()));
            set.push(FieldSet::new(fields::PASSWORD, c("password")));
            let mut urls: Vec<String> = list(&content["urls"]).iter().map(text).collect();
            urls.extend(
                list(&content["autofillUrls"])
                    .iter()
                    .map(|u| text(&u["url"])),
            );
            import::push_urls(&mut set, &urls);
            if !c("totpUri").is_empty() {
                set.push(FieldSet::new(fields::OTP, totp_uri(&c("totpUri"), &title)));
            }
            if !email.is_empty() && email != user {
                import::push_field(&mut set, &title, "Email", email, false, report);
            }
            if !list(&content["passkeys"]).is_empty() {
                report.review.push(crate::tr!(
                    "{title}: ключ доступа (passkey) не переносится, создайте его заново на сайте",
                    title = title
                ));
            }
            EntryKind::Login
        }
        "alias" => {
            set.push(FieldSet::new(fields::USERNAME, text(&item["aliasEmail"])));
            EntryKind::Login
        }
        "creditCard" => {
            // срок "2029-04" → "04/29"
            let exp = c("expirationDate");
            let exp = match exp.split_once('-') {
                Some((y, m)) if y.len() == 4 => format!("{m:0>2}/{}", &y[2..]),
                _ => exp,
            };
            set.extend([
                FieldSet::new("Cardholder", c("cardholderName")),
                FieldSet::new("Card Number", c("number")),
                FieldSet::new("Expiry", exp),
                FieldSet::new("CVV", c("verificationNumber")),
                FieldSet::new("PIN", c("pin")),
            ]);
            EntryKind::Card
        }
        "identity" => {
            for (key, field) in IDENTITY {
                if !c(key).is_empty() {
                    set.push(FieldSet::new(field, c(key)));
                }
            }
            let full = c("fullName");
            if c("firstName").is_empty() && c("lastName").is_empty() && !full.is_empty() {
                let words: Vec<&str> = full.split_whitespace().collect();
                if let [first, middle @ .., last] = words.as_slice() {
                    set.push(FieldSet::new("First Name", *first));
                    set.push(FieldSet::new("Last Name", *last));
                    if !middle.is_empty() {
                        set.push(FieldSet::new("Middle Name", middle.join(" ")));
                    }
                } else {
                    set.push(FieldSet::new("First Name", full.clone()));
                }
            }
            let known: Vec<&str> = IDENTITY.iter().map(|(k, _)| *k).collect();
            for (key, v) in content.as_object().into_iter().flatten() {
                match v {
                    Value::Array(_) if key == "extraSections" => {
                        push_sections(&mut set, &title, v, report)
                    }
                    Value::Array(extra) => {
                        for f in extra {
                            push_extra(&mut set, &title, f, report);
                        }
                    }
                    _ if known.contains(&key.as_str()) || key == "fullName" => {}
                    _ if !text(v).is_empty() => {
                        import::push_field(&mut set, &title, key, text(v), false, report)
                    }
                    _ => {}
                }
            }
            EntryKind::Identity
        }
        "sshKey" => {
            entry.ssh_key = Some(("id_protonpass", c("privateKey"))).filter(|(_, k)| !k.is_empty());
            let public = c("publicKey");
            if !public.is_empty() {
                notes = if notes.is_empty() {
                    public
                } else {
                    format!("{public}\n\n{notes}")
                };
            }
            EntryKind::SshKey
        }
        "wifi" => {
            if !c("ssid").is_empty() {
                set.push(FieldSet::new("SSID", c("ssid")));
            }
            set.push(FieldSet::new(fields::PASSWORD, c("password")));
            let security = match content["security"].as_i64() {
                Some(1) => "WPA",
                Some(2) => "WPA2",
                Some(3) => "WPA3",
                Some(4) => "WEP",
                _ => "",
            };
            if !security.is_empty() {
                set.push(FieldSet::new("Security", security));
            }
            EntryKind::Note
        }
        "note" | "custom" => EntryKind::Note,
        other => {
            report.review.push(crate::tr!(
                "{title}: неизвестный тип {t}, перенесено как заметка",
                title = title,
                t = other
            ));
            for (key, v) in content.as_object().into_iter().flatten() {
                if key != "sections" && !text(v).is_empty() {
                    import::push_field(&mut set, &title, key, text(v), false, report);
                }
            }
            EntryKind::Note
        }
    };
    push_sections(&mut set, &title, &content["sections"], report);
    for f in list(&data["extraFields"]) {
        push_extra(&mut set, &title, f, report);
    }
    set.push(FieldSet::new(fields::NOTES, notes));
    entry.set = set;

    for file in list(&item["files"]).iter().map(text) {
        // имя в архиве как у Proton: косые черты заменены на подчёркивание
        let path = format!("{FILES}{}", file.replace(['/', '\\'], "_").trim());
        match archive.map(|z| z.read(&path)).transpose()?.flatten() {
            Some(bytes) => entry.files.push((original_name(&file), bytes)),
            None => report.review.push(crate::tr!(
                "{title}: вложение «{name}» не найдено в архиве",
                title = title,
                name = file
            )),
        }
    }
    if item["pinned"] == Value::Bool(true) {
        entry.tags.push(crate::tr!("Избранное").to_string());
    }
    entry.created = item["createTime"].as_i64().and_then(import::unix_time);
    entry.modified = item["modifyTime"].as_i64().and_then(import::unix_time);
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{self, EntrySummary, detail};

    const JSON: &[u8] = include_bytes!("../tests/fixtures/import/proton.json");

    fn archive() -> Vec<u8> {
        // каталог без своей записи, как пишет client-zip у Proton
        crate::zip::build(&[
            (DATA, JSON, true),
            ("Proton Pass/files/contract.1a2b3c4d5e.pdf", b"%PDF", false),
        ])
    }

    fn by_title(db: &Database, title: &str) -> EntrySummary {
        db.iter_all_entries()
            .find(|e| e.get_title() == Some(title))
            .map(|e| model::summary(&e))
            .unwrap_or_else(|| panic!("нет записи «{title}»"))
    }

    fn get(db: &Database, id: &str, field: &str) -> Option<String> {
        model::field_value(db, id, field)
            .unwrap()
            .map(|v| v.expose().to_string())
    }

    #[test]
    fn imports_all_types() {
        let mut db = Database::new();
        let r = import(&mut db, &archive()).unwrap();
        assert_eq!(
            (r.logins, r.cards, r.identities, r.notes, r.ssh_keys),
            (3, 1, 1, 3, 1),
            "{r:?}"
        );
        assert_eq!((r.skipped_deleted, r.folders), (1, 5), "{r:?}");
        assert!(
            r.review.iter().any(|x| x.starts_with("webauthn.io:")),
            "passkey: {r:?}"
        );
        assert!(r.review.iter().any(|x| x.contains("lost.txt")), "{r:?}");

        let login = by_title(&db, "Example");
        assert_eq!(login.group, "Proton Pass/Personal/Clients/Nested");
        assert_eq!(login.username, "john");
        assert!(login.tags.contains(&"Избранное".to_string()));
        assert_eq!(
            get(&db, &login.id, "Password").as_deref(),
            Some("password123")
        );
        assert_eq!(
            get(&db, &login.id, "Email").as_deref(),
            Some("john@example.com")
        );
        assert_eq!(
            get(&db, &login.id, "KP2A_URL").as_deref(),
            Some("https://proton.me/")
        );
        assert!(
            get(&db, &login.id, "otp")
                .unwrap()
                .contains("secret=ABCDEF")
        );
        assert_eq!(get(&db, &login.id, "Recovery").as_deref(), Some("rc-1"));
        assert!(
            get(&db, &login.id, "Backup 2FA")
                .unwrap()
                .starts_with("otpauth://")
        );
        let d = detail(&db, &login.id, false).unwrap();
        assert!(
            d.fields
                .iter()
                .find(|f| f.name == "Recovery")
                .unwrap()
                .protected
        );
        assert_eq!(d.notes, "my note");
        assert_eq!(d.created.as_deref(), Some("2024-08-20 14:39:18"));
        assert_eq!(
            model::attachment(&db, &login.id, "contract.pdf").unwrap(),
            b"%PDF"
        );

        let alias = by_title(&db, "infra");
        assert_eq!(
            (alias.kind, alias.username.as_str()),
            (EntryKind::Login, "infra.x@passmail.net")
        );
        assert_eq!(alias.group, "Proton Pass/Personal/Clients");

        let card = by_title(&db, "Visa");
        assert_eq!(card.kind, EntryKind::Card);
        assert_eq!(get(&db, &card.id, "Expiry").as_deref(), Some("02/29"));
        assert_eq!(get(&db, &card.id, "PIN").as_deref(), Some("1234"));

        let id = by_title(&db, "identity");
        for (f, v) in [
            ("First Name", "john"),
            ("Middle Name", "middle"),
            ("Last Name", "doe"),
            ("Email", "john@example.com"),
            ("birthdate", "1990-01-01"),
            ("db", "dbdb"),
            ("Hobby", "chess"),
        ] {
            assert_eq!(get(&db, &id.id, f).as_deref(), Some(v), "{f}");
        }

        let ssh = by_title(&db, "server key");
        assert_eq!(ssh.kind, EntryKind::SshKey);
        assert!(
            !r.review.iter().any(|x| x.starts_with("server key:")),
            "OpenSSH: {r:?}"
        );
        assert!(
            detail(&db, &ssh.id, false)
                .unwrap()
                .notes
                .starts_with("ssh-ed25519 AAAA")
        );
        assert_eq!(get(&db, &ssh.id, "Host").as_deref(), Some("example.org"));

        let wifi = by_title(&db, "Home Wi-Fi");
        assert_eq!(wifi.kind, EntryKind::Note);
        assert_eq!(get(&db, &wifi.id, "SSID").as_deref(), Some("home"));
        assert_eq!(get(&db, &wifi.id, "Security").as_deref(), Some("WPA2"));
        assert_eq!(get(&db, &wifi.id, "Password").as_deref(), Some("wifi-pass"));

        let custom = by_title(&db, "Bank");
        assert_eq!(
            get(&db, &custom.id, "Account Number").as_deref(),
            Some("123")
        );
        assert_eq!(by_title(&db, "Work note").group, "Proton Pass/Work");
    }

    #[test]
    fn bare_json_and_reimport() {
        let mut db = Database::new();
        let first = import(&mut db, JSON).unwrap();
        assert!(
            first.review.iter().any(|x| x.contains("contract")),
            "в голом JSON файлов нет: {first:?}"
        );
        let count = db.iter_all_entries().count();
        let again = import(&mut db, JSON).unwrap();
        assert_eq!(
            (again.total(), again.skipped_duplicates),
            (0, first.total()),
            "{again:?}"
        );
        assert_eq!((again.folders, db.iter_all_entries().count()), (0, count));
    }

    #[test]
    fn rejects_encrypted_exports() {
        let pgp = b"-----BEGIN PGP MESSAGE-----\n\nwy4ECQMI\n-----END PGP MESSAGE-----\n";
        let zipped = crate::zip::build(&[(ENCRYPTED, pgp, false)]);
        let flagged = br#"{"encrypted":true,"vaults":{}}"#;
        for data in [
            &pgp[..],
            &zipped[..],
            &[0xC3, 0x2E, 0x04, 0x09][..],
            &flagged[..],
        ] {
            assert!(matches!(
                import(&mut Database::new(), data),
                Err(ProtonError::Encrypted)
            ));
        }
        assert!(matches!(
            import(&mut Database::new(), b"[1, 2]"),
            Err(ProtonError::Format(_))
        ));
        let other = crate::zip::build(&[("readme.txt", b"hi", false)]);
        assert!(matches!(
            import(&mut Database::new(), &other),
            Err(ProtonError::Format(_))
        ));
    }

    #[test]
    fn exported_file_names() {
        assert_eq!(original_name("contract.1a2b3c4d5e.pdf"), "contract.pdf");
        assert_eq!(original_name("archive.tar.ff00.gz"), "archive.tar.gz");
        assert_eq!(original_name("README.abc123"), "README");
        assert_eq!(original_name("photo.jpg"), "photo.jpg");
    }
}
