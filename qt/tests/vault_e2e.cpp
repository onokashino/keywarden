// Сквозная проверка: действия окна против настоящей службы keywardend с временной базой.
// Запуск: scripts/e2e-qt.sh (make e2e-qt). Служба должна слушать в XDG_RUNTIME_DIR,
// база заблокирована, её пароль "t".
#include "vault.h"

#include <QDir>
#include <QFile>
#include <QJsonArray>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTest>

class VaultE2e : public QObject {
    Q_OBJECT

    Vault vault;
    QTemporaryDir dir;

    QVariantMap draft(const QString &id, const QString &title, const QString &tags = {},
                      const QString &expires = {})
    {
        return {{"id", id},
                {"kind", "login"},
                {"title", title},
                {"tags", tags},
                {"expires", expires},
                {"notes", "n"},
                {"autotype", true},
                {"sequence", ""},
                {"autotypeWindows", ""},
                {"group", vault.groupChoices().value(0).toMap()["id"]},
                {"fields", QVariantList{QVariantMap{{"name", "UserName"}, {"value", "me"}},
                                        QVariantMap{{"name", "Password"}, {"value", "pw-1"}}}},
                {"existing", QStringList{}}};
    }
    QString id() { return vault.entry()["id"].toString(); }
    QString groupId(const QString &name)
    {
        for (const QVariant &group : vault.groups())
            if (group.toMap()["name"] == name)
                return group.toMap()["id"].toString();
        return {};
    }
    bool hasTag(const QString &name)
    {
        for (const QVariant &tag : vault.tags())
            if (tag.toMap()["name"] == name)
                return true;
        return false;
    }

private slots:
    // шаги идут по порядку и опираются на состояние, оставленное предыдущими
    void t01_unlock()
    {
        QTRY_VERIFY(vault.connected());
        QVERIFY(vault.locked());
        QSignalSpy notices(&vault, &Vault::notice);
        vault.unlock("неверный");
        QVERIFY(vault.busy());
        QTRY_VERIFY(!vault.message().isEmpty());
        QVERIFY(!vault.busy());
        // отказ службы это ошибка: окно не уберёт её само
        QVERIFY(notices.last()[1].toBool());
        QVERIFY(vault.locked());
        vault.unlock("t");
        QTRY_VERIFY(!vault.locked());
        QTRY_VERIFY(!vault.kindLabels().isEmpty());
        QTRY_VERIFY(!vault.groupChoices().isEmpty());
    }

    void t02_createAndEdit()
    {
        vault.save(draft({}, "E2E", "a"));
        QTRY_VERIFY2(vault.entry()["title"].toString() == "E2E", qPrintable(vault.message()));
        QCOMPARE(vault.entry()["fields"].toList().size(), 2);
        // пароль скрыт, пока не попросили показать
        QVERIFY(vault.entry()["fields"].toList()[1].toMap()["hidden"].toBool());
        vault.setRevealed(true);
        QTRY_COMPARE(vault.entry()["fields"].toList()[1].toMap()["value"].toString(), "pw-1");

        vault.save(draft(id(), "E2E two", "a", "2030-01-31"));
        QTRY_COMPARE(vault.entry()["title"].toString(), "E2E two");
        QCOMPARE(vault.entry()["expires"].toString(), "2030-01-31");
        // пустой срок снимает его
        vault.save(draft(id(), "E2E two", "a"));
        QTRY_VERIFY(vault.entry()["expires"].toString().isEmpty());

        vault.search("E2E");
        QTRY_COMPARE(vault.count(), 1);
    }

    void t03_history()
    {
        QTRY_VERIFY(vault.entry()["history"].toList().size() >= 2);
        const QVariantList history = vault.entry()["history"].toList();
        int first = -1;
        for (const QVariant &version : history)
            if (version.toMap()["title"] == "E2E")
                first = version.toMap()["index"].toInt();
        QVERIFY(first >= 0);
        vault.restoreHistory(first);
        QTRY_COMPARE(vault.entry()["title"].toString(), "E2E");
    }

    void t04_otp()
    {
        QSignalSpy preview(&vault, &Vault::otpPreviewed);
        vault.previewOtp("JBSWY3DPEHPK3PXP");
        QTRY_COMPARE(preview.count(), 1);
        QCOMPARE(preview[0][0].toString().size(), 6);
        vault.previewOtp("не секрет!");
        QTRY_COMPARE(preview.count(), 2);
        QVERIFY(preview[1][0].toString().isEmpty());
        QVERIFY(!preview[1][1].toString().isEmpty());

        vault.setOtp("JBSWY3DPEHPK3PXP");
        QTRY_VERIFY(vault.entry()["hasOtp"].toBool());
        QTRY_COMPARE(vault.totp()["code"].toString().size(), 6);
        QVERIFY(vault.totp()["remaining"].toInt() > 0);
        // страница кодов: код записи виден без её открытия
        vault.watchCodes(true);
        QTRY_COMPARE(vault.codeCount(), 1);
        QTRY_COMPARE(vault.codes()->data(vault.codes()->index(0), CodeModel::Code).toString().size(), 6);
        QVERIFY(vault.codes()->data(vault.codes()->index(0), CodeModel::Remaining).toInt() > 0);
        vault.watchCodes(true, "нет такой записи");
        QTRY_COMPARE(vault.codeCount(), 0);
        vault.watchCodes(false);
        // QR-код 2FA для окна: квадрат из 0 и 1
        QSignalSpy qr(&vault, &Vault::otpQrReady);
        vault.requestOtpQr();
        QTRY_COMPARE(qr.count(), 1);
        const int side = qr[0][0].toInt();
        QVERIFY(side >= 21);
        QCOMPARE(qr[0][1].toString().size(), side * side);
    }

    void t04b_moveOtp()
    {
        const QString source = id();
        vault.save(draft({}, "Target"));
        QTRY_COMPARE(vault.entry()["title"].toString(), "Target");
        const QString target = id();
        vault.open(source);
        QTRY_VERIFY(vault.entry()["hasOtp"].toBool());
        QSignalSpy found(&vault, &Vault::lookedUp);
        vault.lookup("Target");
        QTRY_COMPARE(found.count(), 1);
        QCOMPARE(found[0][0].toList().value(0).toMap()["id"].toString(), target);
        vault.moveOtp(target);
        QTRY_VERIFY(!vault.entry()["hasOtp"].toBool());
        vault.open(target);
        QTRY_VERIFY(vault.entry()["hasOtp"].toBool());
        // обратно: дальше шаги работают с исходной записью, а получатель больше не нужен
        vault.moveOtp(source);
        QTRY_VERIFY(!vault.entry()["hasOtp"].toBool());
        vault.remove(target);
        vault.open(source);
        QTRY_COMPARE(id(), source);
        QTRY_VERIFY(vault.entry()["hasOtp"].toBool());
    }

    void t05_attachments()
    {
        QFile source(dir.filePath("note.txt"));
        QVERIFY(source.open(QIODevice::WriteOnly));
        source.write("hello");
        source.close();
        vault.addAttachment(QUrl::fromLocalFile(source.fileName()));
        QTRY_COMPARE(vault.entry()["attachments"].toList().size(), 1);
        vault.saveAttachment("note.txt", QUrl::fromLocalFile(dir.filePath("copy.txt")));
        QTRY_VERIFY(QFile::exists(dir.filePath("copy.txt")));
        QFile copy(dir.filePath("copy.txt"));
        QVERIFY(copy.open(QIODevice::ReadOnly));
        QCOMPARE(copy.readAll(), "hello");
        vault.removeAttachment("note.txt");
        QTRY_VERIFY(vault.entry()["attachments"].toList().isEmpty());
    }

    void t06_foldersAndTags()
    {
        vault.addGroup({}, "Dir");
        QTRY_VERIFY(!groupId("Dir").isEmpty());
        vault.renameGroup(groupId("Dir"), "Dir2");
        QTRY_VERIFY(!groupId("Dir2").isEmpty());
        vault.addGroup(groupId("Dir2"), "Inner");
        QTRY_VERIFY(!groupId("Inner").isEmpty());
        vault.addGroup({}, "Other");
        QTRY_VERIFY(!groupId("Other").isEmpty());
        // папку внутрь другой и запись в папку
        vault.moveGroup(groupId("Inner"), groupId("Other"));
        vault.moveEntry(id(), groupId("Dir2"));
        QTRY_COMPARE(vault.entry()["group"].toString(), "Dir2");
        vault.setScope("group", groupId("Dir2"), "Dir2");
        QTRY_COMPARE(vault.count(), 1);
        vault.setScope("all", {}, "Все");

        QTRY_VERIFY(hasTag("a"));
        vault.renameTag("a", "b");
        QTRY_VERIFY(hasTag("b") && !hasTag("a"));
        vault.tagEntry(id(), "c");
        QTRY_VERIFY(hasTag("c"));
        // отбор складывается: папка, оба тега и тип вместе оставляют одну запись
        const int everything = vault.count();
        vault.setScope("group", groupId("Dir2"), "Dir2");
        vault.toggleTag("b");
        vault.toggleTag("c");
        vault.setKindFilter(vault.entry()["kind"].toString());
        QTRY_COMPARE(vault.count(), 1);
        vault.setKindFilter("card");
        QTRY_COMPARE(vault.count(), 0);
        vault.setKindFilter({});
        vault.toggleTag("b");
        vault.toggleTag("c");
        vault.setScope("all", {}, "Все");
        QTRY_COMPARE(vault.count(), everything);
        vault.removeTag("b");
        QTRY_VERIFY(!hasTag("b"));
        // тег снимается с одной записи; избранное это тег с известным именем
        vault.untagEntry(id(), "c");
        QTRY_VERIFY(!hasTag("c"));
        vault.tagEntry(id(), vault.favoriteTag());
        QTRY_VERIFY(hasTag(vault.favoriteTag()));
        vault.untagEntry(id(), vault.favoriteTag());
        QTRY_VERIFY(!hasTag(vault.favoriteTag()));
    }

    void t07_duplicateOrderDelete()
    {
        vault.duplicate(id());
        // свой порядок действует только без поиска: с запросом записи идут по совпадению
        vault.search("");
        QTRY_COMPARE(vault.count(), 2);
        // ручной порядок: вторую запись ставим перед первой
        const QString first = vault.entries()->data(vault.entries()->index(0), EntryModel::Id).toString();
        const QString second = vault.entries()->data(vault.entries()->index(1), EntryModel::Id).toString();
        vault.reorderEntry(second, first, false);
        QTRY_COMPARE(vault.entries()->data(vault.entries()->index(0), EntryModel::Id).toString(), second);
        vault.setSort("title");
        QTRY_COMPARE(vault.count(), 2);
        vault.setSort("manual");

        const QString mine = id();
        const QString other = mine == first ? second : first;
        // удаление можно отменить: запись возвращается из корзины
        QSignalSpy notices(&vault, &Vault::notice);
        vault.remove(other);
        QTRY_COMPARE(vault.count(), 1);
        QCOMPARE(id(), mine);
        QTRY_VERIFY(!notices.isEmpty() && notices.last()[2].toBool());
        vault.undoRemove();
        QTRY_COMPARE(vault.count(), 2);
        vault.removeMany({other});
        QTRY_COMPARE(vault.count(), 1);
    }

    void t08_generatorAndHealth()
    {
        QSignalSpy rated(&vault, &Vault::rated);
        vault.rate("123456", {});
        vault.rate("correct horse battery staple long phrase", {});
        QTRY_COMPARE(rated.count(), 2);
        QCOMPARE(rated[0][0].toInt(), 0);
        QCOMPARE(rated[1][0].toInt(), 4);
        QSignalSpy drafts(&vault, &Vault::editorReady);
        // смена типа: черновик той же записи с полями другого шаблона
        vault.edit("card");
        QTRY_COMPARE(drafts.count(), 1);
        QCOMPARE(drafts[0][0].toMap()["kind"].toString(), "card");
        QCOMPARE(drafts[0][0].toMap()["id"].toString(), id());

        QSignalSpy made(&vault, &Vault::generated);
        vault.generate({{"mode", "password"}, {"length", 24}});
        QTRY_COMPARE(made.count(), 1);
        QCOMPARE(made[0][0].toString().size(), 24);
        vault.generate({{"mode", "passphrase"}, {"words", 4}});
        QTRY_COMPARE(made.count(), 2);
        QCOMPARE(made[1][0].toString().split('-').size(), 4);

        vault.checkHealth(false);
        QTRY_VERIFY(vault.health()["checked"].toInt() >= 1);
        // пароль "pw-1" слабый: запись в отчёте, после исключения её там нет
        const auto reported = [this] {
            for (const QVariant &item : vault.health()["items"].toList())
                if (item.toMap()["id"] == id())
                    return true;
            return false;
        };
        QTRY_VERIFY(reported());
        vault.excludeFromHealth(id(), true);
        QTRY_VERIFY(!reported());
    }

    void t09_settings()
    {
        vault.loadSettings();
        QTRY_VERIFY(vault.prefs().contains("autolock_minutes"));
        vault.setPref("autolock_minutes", 7);
        QTRY_COMPARE(vault.prefs()["autolock_minutes"].toInt(), 7);
        QTRY_VERIFY(vault.database().contains("recycle_bin"));
        vault.setDatabase("name", "Stand");
        QTRY_COMPARE(vault.database()["name"].toString(), "Stand");
        QTRY_VERIFY(vault.keyring().contains("enabled"));
        QTRY_VERIFY(vault.capture().contains("supported"));
        QTRY_VERIFY(vault.sshSetup().contains("state"));
        QTRY_VERIFY(vault.access().contains("journal"));
        vault.tuneKdf();
        QTRY_COMPARE(vault.message(), "Стойкость шифрования подобрана под этот компьютер");
        QTRY_VERIFY(!vault.busy());
        vault.saveCopy(QUrl::fromLocalFile(dir.filePath("copy.kdbx")), "other");
        QTRY_VERIFY(QFile(dir.filePath("copy.kdbx")).size() > 0);
        QVERIFY(vault.sync().contains("records"));
    }

    void t10_exportImport()
    {
        const int before = vault.total();
        vault.exportCsv(QUrl::fromLocalFile(dir.filePath("out.csv")));
        QTRY_VERIFY(QFile(dir.filePath("out.csv")).size() > 0);
        vault.exportTwoFas(QUrl::fromLocalFile(dir.filePath("codes.2fas")));
        QTRY_VERIFY(QFile(dir.filePath("codes.2fas")).size() > 0);

        QFile csv(dir.filePath("in.csv"));
        QVERIFY(csv.open(QIODevice::WriteOnly));
        csv.write("name,url,username,password\nOne,https://one.example,u,p\nTwo,https://two.example,u,p\n");
        csv.close();
        vault.importFile(QUrl::fromLocalFile(csv.fileName()), {});
        QTRY_COMPARE(vault.total(), before + 2);
        // тот же файл второй раз: записи уже есть, новых не появляется
        QSignalSpy notices(&vault, &Vault::notice);
        vault.importFile(QUrl::fromLocalFile(csv.fileName()), {});
        QTRY_VERIFY(!notices.isEmpty());
        QCOMPARE(vault.total(), before + 2);
        // всё в JSON для Bitwarden
        vault.exportBitwarden(QUrl::fromLocalFile(dir.filePath("out.json")));
        QTRY_VERIFY(QFile(dir.filePath("out.json")).size() > 0);
    }

    void t11_sshKey()
    {
        vault.generateSshKey("E2E key", "ed25519", false);
        QTRY_COMPARE(vault.entry()["kind"].toString(), "ssh_key");
        QCOMPARE(vault.entry()["title"].toString(), "E2E key");
        // настройки ключа для агента: серверы, только для них, спрашивать перед подписью
        const QString id = vault.entry()["id"].toString();
        vault.loadSshOptions(id);
        QTRY_COMPARE(vault.sshOptions()["id"].toString(), id);
        QCOMPARE(vault.sshOptions()["offer"].toBool(), true);
        vault.setSshHosts(id, "git.example.org *.corp.example");
        QTRY_COMPARE(vault.sshOptions()["hosts"].toList().size(), 2);
        vault.setSshOption(id, "only_hosts", true);
        QTRY_COMPARE(vault.sshOptions()["only_hosts"].toBool(), true);
        vault.setSshOption(id, "confirm", true);
        QTRY_COMPARE(vault.sshOptions()["confirm"].toBool(), true);
    }

    void t11b_markedEntryAsksEveryTime()
    {
        const auto asked = [] {
            QFile log(qEnvironmentVariable("KEYWARDEN_E2E_ASKED"));
            return log.open(QIODevice::ReadOnly) ? log.readAll().count('\n') : 0;
        };
        QVariantMap marked = draft({}, "Marked");
        QVariantList fields = marked["fields"].toList();
        fields.append(QVariantMap{{"name", "keywarden:confirm"}, {"value", "each"}, {"custom", true}, {"protected", false}});
        marked["fields"] = fields;
        vault.save(marked);
        QTRY_COMPARE(vault.entry()["title"].toString(), "Marked");
        const int before = asked();
        // показать секреты такой записи можно только после окна подтверждения
        vault.setRevealed(true);
        QTRY_COMPARE(asked(), before + 1);
        QTRY_COMPARE(vault.entry()["fields"].toList()[1].toMap()["value"].toString(), "pw-1");
        vault.setRevealed(false);
        vault.setRevealed(true);
        QTRY_COMPARE(asked(), before + 2);
        // обращения попали в журнал
        vault.loadSettings();
        QTRY_VERIFY(!vault.access()["journal"].toList().isEmpty());
        QCOMPARE(vault.access()["journal"].toList()[0].toMap()["what"].toString(), "Marked");
        vault.setRevealed(false);
    }

    void t11c_sshConfig()
    {
        // главное окно узнаёт о сервере вне базы само, без захода в настройки
        QTRY_COMPARE(vault.sshOutside()["hosts"].toInt(), 1);
        QCOMPARE(vault.sshOutside()["names"].toString(), "stand");
        vault.loadSettings();
        QTRY_COMPARE(vault.sshConfigHosts().size(), 1);
        QCOMPARE(vault.sshConfigHosts()[0].toMap()["alias"].toString(), "stand");
        QVERIFY(!vault.sshConfigHosts()[0].toMap()["in_vault"].toBool());
        vault.importSshConfig();
        QTRY_VERIFY(vault.sshConfigHosts().size() == 1 && vault.sshConfigHosts()[0].toMap()["in_vault"].toBool());
        QTRY_VERIFY(!vault.sshHosts().isEmpty());
        QTRY_COMPARE(vault.sshOutside()["hosts"].toInt(), 0);
    }

    void t12_pin()
    {
        vault.setPin("1234", "t");
        QTRY_VERIFY(vault.prefs()["pin_set"].toBool());
        vault.lock();
        QTRY_VERIFY(vault.locked());
        QTRY_VERIFY(vault.quickUnlock());
        vault.unlockPin("1234");
        QTRY_VERIFY(!vault.locked());
        vault.setPin({}, {});
        QTRY_VERIFY(!vault.prefs()["pin_set"].toBool());
    }

    void t13_changeKey()
    {
        vault.changeKey("t", "u", {});
        QTRY_COMPARE(vault.message(), "Ключ базы изменён");
        vault.lock();
        QTRY_VERIFY(vault.locked());
        vault.unlock("t");
        QTRY_VERIFY(!vault.message().isEmpty());
        QVERIFY(vault.locked());
        vault.unlock("u");
        QTRY_VERIFY(!vault.locked());
        QTRY_VERIFY(vault.total() >= 3);
    }

    void t14_backups()
    {
        vault.loadSettings();
        QTRY_VERIFY(!vault.backups().isEmpty());
    }

    void t15_mergeAndMove()
    {
        // копия под паролем "other" сохранена раньше: сливаем её обратно
        const int before = vault.total();
        QSignalSpy notices(&vault, &Vault::notice);
        vault.mergeFile(QUrl::fromLocalFile(dir.filePath("copy.kdbx")), "other");
        QTRY_VERIFY(!notices.isEmpty());
        QVERIFY2(!notices.last()[1].toBool(), qPrintable(notices.last()[0].toString()));
        QVERIFY(vault.total() >= before);

        QVERIFY(QDir().mkpath(dir.filePath("moved")));
        vault.moveDatabase(QUrl::fromLocalFile(dir.filePath("moved")));
        QTRY_COMPARE(vault.message(), "База перенесена. Старый файл лежит в резервных копиях");
        QVERIFY(!QDir(dir.filePath("moved")).entryList({"*.kdbx"}).isEmpty());
        QTRY_VERIFY(!vault.locked());
        QTRY_VERIFY(vault.total() >= before);
    }
};

QTEST_GUILESS_MAIN(VaultE2e)
#include "vault_e2e.moc"
