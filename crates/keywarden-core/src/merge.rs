//! Слияние двух версий одной базы (синхронизация через Syncthing), как Merge в KeePassXC:
//! записи и группы сопоставляются по UUID, побеждает более поздняя правка, проигравшая версия
//! уходит в историю, удаления берутся из DeletedObjects.
//!
//! Основа: `Database::merge` из keepass-rs (с нашим патчем вложений, см. vendor/keepass).
//! Сверху: custom data базы (там ключи подключённых браузеров), объединение по ключу.

use keepass::Database;
use keepass::db::CustomDataItem;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MergeReport {
    pub created: usize,
    pub updated: usize,
    pub deleted: usize,
    pub moved: usize,
    /// правки с двух устройств в одну и ту же секунду: осталась эта, другая ушла в историю
    pub same_second: usize,
    /// записи и папки, которые не перенеслись: их папки нет в этой базе
    pub skipped: usize,
    /// сообщения keepass-rs как есть (для журнала службы)
    pub warnings: Vec<String>,
    /// какие записи изменились: по ним журнал показывает слияние по записям
    pub changes: Vec<crate::ipc::SyncChange>,
}

/// Изменения записей из событий слияния. Правки с двух сторон в одну секунду помечаются
/// отдельно: у такой записи версия с другого устройства лежит в истории.
fn entry_changes(
    dest: &Database,
    other: &Database,
    events: &[keepass::db::merge::MergeEvent],
    warnings: &[String],
) -> Vec<crate::ipc::SyncChange> {
    use keepass::db::merge::{MergeEventTarget, MergeEventType as T};
    let title = |id: keepass::db::EntryId| {
        dest.entry(id)
            .or_else(|| other.entry(id))
            .map(|e| {
                e.get(keepass::db::fields::TITLE)
                    .unwrap_or_default()
                    .to_string()
            })
            .unwrap_or_default()
    };
    let mut out: Vec<crate::ipc::SyncChange> = vec![];
    for ev in events {
        let MergeEventTarget::Entry(id) = ev.target else {
            continue;
        };
        let change = match ev.event_type {
            T::Created => "created",
            T::Updated => "updated",
            T::Deleted => "deleted",
            T::LocationUpdated => "moved",
            _ => continue,
        };
        let key = id.uuid().to_string();
        if out.iter().any(|c| c.id == key) {
            continue;
        }
        let conflict = warnings.iter().any(|w| {
            w.starts_with(&format!("Entry {key} ")) && w.contains("changed on both sides")
        });
        out.push(crate::ipc::SyncChange {
            id: key,
            title: title(id),
            change: if conflict { "conflict" } else { change }.into(),
        });
    }
    out
}

impl MergeReport {
    pub fn is_empty(&self) -> bool {
        self.created + self.updated + self.deleted + self.moved == 0
    }

    pub fn summary(&self) -> String {
        let parts: Vec<String> = [
            (self.created, crate::tr!("добавлено")),
            (self.updated, crate::tr!("изменено")),
            (self.deleted, crate::tr!("удалено")),
            (self.moved, crate::tr!("перемещено")),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, w)| format!("{w} {n}"))
        .collect();
        let mut text = if parts.is_empty() {
            crate::tr!("изменений нет").into()
        } else {
            parts.join(", ")
        };
        // о том, что слилось не гладко, человек должен узнать: иначе версия молча уходит в историю
        if self.same_second > 0 {
            text.push_str(&crate::tr!(
                "; правки в одну секунду на двух устройствах: {n}, оставлена эта, другая в истории записи",
                n = self.same_second
            ));
        }
        if self.skipped > 0 {
            text.push_str(&crate::tr!(
                "; не перенесено: {n}, их папки нет в этой базе (подробности в журнале службы)",
                n = self.skipped
            ));
        }
        text
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{}", crate::tr!("слияние не удалось: {e}", e = .0))]
pub struct MergeError(String);

impl MergeError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

/// Влить другую базу (не копию этой), как «Слить с базой» в KeePassXC: её корень
/// становится нашим, папки и записи сопоставляются по UUID, остальное добавляется.
/// Корзина той базы не переносится: удалённое там не должно появиться здесь.
pub fn merge_foreign(dest: &mut Database, other: &Database) -> Result<MergeReport, MergeError> {
    if dest.root().id() == other.root().id() {
        return merge(dest, other);
    }
    let mut other = other.clone();
    if let Some(bin) = other.recycle_bin().map(|g| g.id())
        && let Some(group) = other.group_mut(bin)
    {
        group.remove();
    }
    other.meta.recyclebin_uuid = None;
    other.set_root_id(dest.root().id());
    // свойства корня (название, время) остаются нашими: иначе корень переименуется
    let (name, notes, times) = {
        let root = dest.root();
        (root.name.clone(), root.notes.clone(), root.times.clone())
    };
    let mut root = other.root_mut();
    root.name = name;
    root.notes = notes;
    root.times = times;
    merge(dest, &other)
}

/// Влить `other` в `dest`.
pub fn merge(dest: &mut Database, other: &Database) -> Result<MergeReport, MergeError> {
    use keepass::db::merge::MergeEventType as T;
    // у другой базы (не копии этой) свой корень: keepass-rs на нём падает, а падение
    // службы закрыло бы базу. Сливать можно только копии одной базы
    if dest.root().id() != other.root().id() {
        return Err(MergeError(
            crate::tr!("это другая база, а не копия этой: у неё свой корень").into(),
        ));
    }
    let log = dest.merge(other).map_err(|e| MergeError(e.to_string()))?;
    let changes = entry_changes(dest, other, &log.events, &log.warnings);
    // тексты предупреждений задаёт наша копия keepass-rs (vendor/keepass/src/db/merge.rs)
    let mut r = MergeReport {
        same_second: log
            .warnings
            .iter()
            .filter(|w| w.contains("changed on both sides at the same time"))
            .count(),
        skipped: log
            .warnings
            .iter()
            .filter(|w| w.starts_with("Cannot add entry") || w.starts_with("Cannot move"))
            .count(),
        warnings: log.warnings,
        changes,
        ..Default::default()
    };
    for ev in log.events {
        match ev.event_type {
            T::Created => r.created += 1,
            T::Updated => r.updated += 1,
            T::Deleted => r.deleted += 1,
            T::LocationUpdated => r.moved += 1,
            _ => {}
        }
    }
    merge_custom_data(&mut dest.meta.custom_data, &other.meta.custom_data);
    merge_recycle_bin(dest, other);
    Ok(r)
}

/// Какая группа корзина, хранится в метаданных, а их keepass-rs не сливает: без этого корзина,
/// впервые созданная на другом устройстве, приезжала бы обычной папкой.
fn merge_recycle_bin(dest: &mut Database, other: &Database) {
    let Some(bin) = other.meta.recyclebin_uuid else {
        return;
    };
    let newer = match (dest.meta.recyclebin_uuid, dest.meta.recyclebin_changed) {
        (None, _) => true,
        (Some(mine), _) if mine == bin => false,
        (Some(_), mine) => other.meta.recyclebin_changed > mine,
    };
    if newer && dest.group(bin.into()).is_some() {
        dest.meta.recyclebin_uuid = Some(bin);
        dest.meta.recyclebin_changed = other.meta.recyclebin_changed;
        if dest.meta.recyclebin_enabled.is_none() {
            dest.meta.recyclebin_enabled = other.meta.recyclebin_enabled;
        }
    }
}

/// Объединение по ключу, при совпадении ключа побеждает более позднее изменение.
fn merge_custom_data(
    dest: &mut std::collections::HashMap<String, CustomDataItem>,
    other: &std::collections::HashMap<String, CustomDataItem>,
) {
    for (k, v) in other {
        match dest.get(k) {
            Some(mine) if mine.last_modification_time >= v.last_modification_time => {}
            _ => {
                dest.insert(k.clone(), v.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{self, EntryPatch, FieldSet, attachment, create_entry, field_value};
    use chrono::NaiveDateTime;
    use keepass::db::{CustomDataValue, Times};

    fn t(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    fn set_mtime(db: &mut Database, id: &str, when: &str) {
        let mut e = db.entry_mut(model::parse_entry_id(id).unwrap()).unwrap();
        e.times.last_modification = Some(t(when));
    }

    fn entry(db: &mut Database, title: &str, pw: &str) -> String {
        let id = create_entry(
            db,
            &EntryPatch {
                set: vec![FieldSet::new("Title", title), FieldSet::new("Password", pw)],
                ..Default::default()
            },
        )
        .unwrap();
        set_mtime(db, &id, "2026-01-01 00:00:00");
        id
    }

    /// Через сохранение и загрузку, как это происходит при синхронизации файлом.
    fn roundtrip(db: &Database) -> Database {
        let key = keepass::DatabaseKey::new().with_password("p");
        let mut db = db.clone();
        db.config.kdf_config = crate::vault::test_kdf();
        let mut buf = vec![];
        db.save(&mut buf, key.clone()).unwrap();
        let mut back = Database::parse(&buf, key).unwrap();
        back.remove_unused_attachments();
        back
    }

    #[test]
    fn two_devices() {
        let mut base = Database::new();
        let edited = entry(&mut base, "Почта", "old");
        let deleted = entry(&mut base, "Старое", "x");
        model::add_attachment(&mut base, &edited, "a.txt", b"AAA".to_vec()).unwrap();
        set_mtime(&mut base, &edited, "2026-01-01 00:00:00");

        // устройство A меняет пароль
        let mut a = roundtrip(&base);
        model::update_entry(
            &mut a,
            &edited,
            &EntryPatch {
                set: vec![FieldSet::new("Password", "new")],
                ..Default::default()
            },
        )
        .unwrap();
        set_mtime(&mut a, &edited, "2026-02-01 00:00:00");

        // устройство B добавляет запись с вложением (номер вложения совпадёт с номером a.txt в A)
        // и окончательно удаляет запись
        let mut b = roundtrip(&base);
        let added = entry(&mut b, "Новая", "nn");
        model::remove_attachment(&mut b, &edited, "a.txt").ok(); // B не трогает вложения A
        model::delete_entry(&mut b, &deleted).unwrap();
        model::delete_entry(&mut b, &deleted).unwrap(); // из корзины насовсем
        let b = roundtrip(&b);
        let mut b = b;
        model::add_attachment(&mut b, &added, "b.bin", b"BBBB".to_vec()).unwrap();
        set_mtime(&mut b, &added, "2026-01-15 00:00:00");
        // запись с вложением в B «старше» правки A, правка A должна победить
        set_mtime(&mut b, &edited, "2026-01-10 00:00:00");
        let b = roundtrip(&b);

        let r = merge(&mut a, &b).unwrap();
        assert!(r.created >= 1, "{r:?}");
        assert_eq!(
            field_value(&a, &edited, "Password")
                .unwrap()
                .unwrap()
                .expose(),
            "new",
            "более поздняя правка победила"
        );
        assert_eq!(
            attachment(&a, &edited, "a.txt").unwrap(),
            b"AAA",
            "вложение A на месте"
        );
        assert_eq!(
            attachment(&a, &added, "b.bin").unwrap(),
            b"BBBB",
            "вложение B указывает на свои данные"
        );
        assert!(
            model::detail(&a, &deleted, false).is_err(),
            "удаление с B применилось"
        );

        // и всё это переживает сохранение
        let back = roundtrip(&a);
        assert_eq!(attachment(&back, &added, "b.bin").unwrap(), b"BBBB");
        assert_eq!(attachment(&back, &edited, "a.txt").unwrap(), b"AAA");
    }

    #[test]
    fn deleted_folder_keeps_entry_edited_deep_inside_later() {
        // «Работа/VPN/Сервер»: телефон удалил «Работу» насовсем, компьютер позже правил запись
        let mut base = Database::new();
        let work = model::add_group(&mut base, None, "Работа").unwrap();
        let vpn = model::add_group(&mut base, Some(&work), "VPN").unwrap();
        let id = create_entry(
            &mut base,
            &EntryPatch {
                group: Some(vpn.clone()),
                set: vec![FieldSet::new("Title", "Сервер")],
                ..Default::default()
            },
        )
        .unwrap();
        set_mtime(&mut base, &id, "2026-01-01 00:00:00");
        for g in [&work, &vpn] {
            let gid = model::parse_group_id(g).unwrap();
            base.group_mut(gid).unwrap().times.last_modification = Some(t("2026-01-01 00:00:00"));
        }
        let base = roundtrip(&base);

        let mut phone = roundtrip(&base);
        let deleted = Some(t("2026-02-01 00:00:00"));
        for uuid in [
            model::parse_group_id(&work).unwrap().uuid(),
            model::parse_group_id(&vpn).unwrap().uuid(),
            model::parse_entry_id(&id).unwrap().uuid(),
        ] {
            phone.deleted_objects.insert(uuid, deleted);
        }
        phone
            .group_mut(model::parse_group_id(&work).unwrap())
            .unwrap()
            .remove();
        let phone = roundtrip(&phone);

        let mut desktop = roundtrip(&base);
        set_mtime(&mut desktop, &id, "2026-03-01 00:00:00");
        merge(&mut desktop, &phone).unwrap();
        assert!(
            model::detail(&desktop, &id, false).is_ok(),
            "запись, правленная после удаления папки, на месте"
        );
    }

    #[test]
    fn concurrent_edits_keep_both() {
        let mut base = Database::new();
        let id = entry(&mut base, "Банк", "base");
        let mut a = roundtrip(&base);
        let mut b = roundtrip(&base);
        model::update_entry(
            &mut a,
            &id,
            &EntryPatch {
                set: vec![FieldSet::new("Password", "from-a")],
                ..Default::default()
            },
        )
        .unwrap();
        set_mtime(&mut a, &id, "2026-03-01 00:00:00");
        model::update_entry(
            &mut b,
            &id,
            &EntryPatch {
                set: vec![FieldSet::new("Password", "from-b")],
                ..Default::default()
            },
        )
        .unwrap();
        set_mtime(&mut b, &id, "2026-03-02 00:00:00");

        merge(&mut a, &b).unwrap();
        assert_eq!(
            field_value(&a, &id, "Password").unwrap().unwrap().expose(),
            "from-b"
        );
        let hist = a
            .entry(model::parse_entry_id(&id).unwrap())
            .unwrap()
            .history
            .clone()
            .unwrap();
        assert!(
            hist.get_entries()
                .iter()
                .any(|v| v.get("Password") == Some("from-a")),
            "проигравшая версия в истории"
        );
    }

    #[test]
    fn same_second_edits_are_reported() {
        let mut base = Database::new();
        let id = entry(&mut base, "Банк", "base");
        let mut a = roundtrip(&base);
        let mut b = roundtrip(&base);
        for (db, pw) in [(&mut a, "from-a"), (&mut b, "from-b")] {
            model::update_entry(
                db,
                &id,
                &EntryPatch {
                    set: vec![FieldSet::new("Password", pw)],
                    ..Default::default()
                },
            )
            .unwrap();
            set_mtime(db, &id, "2026-03-01 00:00:00");
        }
        let r = merge(&mut a, &b).unwrap();
        assert_eq!(r.same_second, 1, "{r:?}");
        assert!(r.summary().contains("в одну секунду"), "{}", r.summary());
        // журнал по записям: правка с двух сторон помечена отдельно и с названием
        assert_eq!(r.changes.len(), 1, "{:?}", r.changes);
        assert_eq!(r.changes[0].change, "conflict");
        assert!(!r.changes[0].title.is_empty());
    }

    #[test]
    fn foreign_database_merges_into_our_root_without_its_trash() {
        use crate::model::{self, EntryPatch, FieldSet};
        let mut ours = Database::new();
        let mine = model::create_entry(
            &mut ours,
            &EntryPatch {
                set: vec![FieldSet::new("Title", "mine")],
                ..Default::default()
            },
        )
        .unwrap();
        let mut theirs = Database::new();
        let folder = model::add_group(&mut theirs, None, "Work").unwrap();
        model::create_entry(
            &mut theirs,
            &EntryPatch {
                group: Some(folder),
                set: vec![FieldSet::new("Title", "theirs")],
                ..Default::default()
            },
        )
        .unwrap();
        let gone = model::create_entry(
            &mut theirs,
            &EntryPatch {
                set: vec![FieldSet::new("Title", "trashed")],
                ..Default::default()
            },
        )
        .unwrap();
        model::delete_entry(&mut theirs, &gone).unwrap();
        let root_name = ours.root().name.clone();
        merge_foreign(&mut ours, &theirs).unwrap();
        let titles: Vec<String> = ours
            .iter_all_entries()
            .map(|e| {
                e.get(keepass::db::fields::TITLE)
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        assert!(titles.contains(&"theirs".to_string()), "{titles:?}");
        assert!(!titles.contains(&"trashed".to_string()), "{titles:?}");
        assert!(ours.entry(model::parse_entry_id(&mine).unwrap()).is_some());
        assert_eq!(ours.root().name, root_name);
    }

    #[test]
    fn other_database_is_refused_not_crashing() {
        let mut mine = Database::new();
        let other = Database::new();
        assert!(merge(&mut mine, &other).is_err());
    }

    #[test]
    fn meta_custom_data_union() {
        let mut a = Database::new();
        let mut b = roundtrip(&a);
        let item = |v: &str, when: &str| CustomDataItem {
            value: Some(CustomDataValue::String(v.into())),
            last_modification_time: Some(t(when)),
        };
        a.meta.custom_data.insert(
            "keywarden.browser.client.firefox".into(),
            item("A", "2026-01-01 00:00:00"),
        );
        b.meta.custom_data.insert(
            "keywarden.browser.client.chrome".into(),
            item("B", "2026-01-01 00:00:00"),
        );
        b.meta
            .custom_data
            .insert("shared".into(), item("new", "2026-02-01 00:00:00"));
        a.meta
            .custom_data
            .insert("shared".into(), item("old", "2026-01-01 00:00:00"));
        let _ = Times::now();
        merge(&mut a, &b).unwrap();
        assert!(
            a.meta
                .custom_data
                .contains_key("keywarden.browser.client.firefox")
        );
        assert!(
            a.meta
                .custom_data
                .contains_key("keywarden.browser.client.chrome")
        );
        assert_eq!(
            a.meta.custom_data["shared"].value,
            Some(CustomDataValue::String("new".into()))
        );
    }
}
