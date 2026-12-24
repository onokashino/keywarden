#include "appearance.h"
#include "brands.h"
#include "codemodel.h"
#include "emergencykit.h"
#include "entrymodel.h"
#include "vault.h"
#include "wallet.h"

#include <QJsonArray>
#include <QJsonObject>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTest>

class EntryModelTest : public QObject {
    Q_OBJECT
private slots:
    void emergencyKitIsAPdfWithTheVaultPath()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath("kit.pdf");
        EmergencyKit kit;
        kit.database = "/home/u/Keywarden.kdbx";
        kit.keyfile = "/media/usb/key.keyx";
        kit.profile = "default";
        QCOMPARE(writeEmergencyKit(file, kit), QString());
        QFile pdf(file);
        QVERIFY(pdf.open(QIODevice::ReadOnly));
        const QByteArray head = pdf.read(5);
        QCOMPARE(head, QByteArray("%PDF-"));
        QVERIFY(pdf.size() > 2000);
        // каталог, куда не записать: ошибка словами, а не пустой файл
        QVERIFY(!writeEmergencyKit("/nonexistent-dir/kit.pdf", kit).isEmpty());
    }

    void fillsFromDaemonReply()
    {
        const QJsonArray entries{
            QJsonObject{{"id", "a"}, {"kind", "login"}, {"title", "Mail"}, {"has_otp", true}},
            QJsonObject{{"id", "b"}, {"kind", "note"}, {"title", "Note"}, {"has_otp", false}},
        };
        EntryModel model;
        model.reset(entries);
        QCOMPARE(model.rowCount(), 2);
        QCOMPARE(model.data(model.index(0), EntryModel::Title).toString(), "Mail");
        QCOMPARE(model.data(model.index(0), EntryModel::HasOtp).toBool(), true);
        QCOMPARE(model.data(model.index(1), EntryModel::Kind).toString(), "note");
        QVERIFY(!model.data(model.index(2), EntryModel::Title).isValid());
        QCOMPARE(model.rowOf("b"), 1);
        QCOMPARE(model.rowOf("нет"), -1);
        model.reset({});
        QCOMPARE(model.rowCount(), 0);
    }

    void backgroundRefreshKeepsRows()
    {
        const auto entry = [](const char *id, const char *title) {
            return QJsonObject{{"id", id}, {"kind", "login"}, {"title", title}};
        };
        EntryModel model;
        model.reset(QJsonArray{entry("a", "One"), entry("b", "Two")});
        QSignalSpy resets(&model, &QAbstractItemModel::modelReset);
        QSignalSpy changes(&model, &QAbstractItemModel::dataChanged);
        // те же записи: строки остаются, меняется только та, что изменилась
        model.reset(QJsonArray{entry("a", "One"), entry("b", "Two renamed")});
        QCOMPARE(resets.count(), 0);
        QCOMPARE(changes.count(), 1);
        QCOMPARE(changes[0][0].toModelIndex().row(), 1);
        QCOMPARE(model.data(model.index(1), EntryModel::Title).toString(), "Two renamed");
        model.reset(QJsonArray{entry("a", "One"), entry("b", "Two renamed")});
        QCOMPARE(changes.count(), 1);
        // другой состав или порядок: полный сброс
        model.reset(QJsonArray{entry("b", "Two renamed"), entry("a", "One")});
        QCOMPARE(resets.count(), 1);
        model.reset(QJsonArray{entry("b", "Two renamed")});
        QCOMPARE(resets.count(), 2);
    }

    void walletNetworksMergeEvents()
    {
        Wallet wallet;
        wallet.setCoins(QJsonArray{QJsonObject{{"id", "btc"}, {"name", "Bitcoin"}, {"symbol", "BTC"}}});
        const auto network = [&wallet] { return wallet.networks().value(0).toMap(); };
        QCOMPARE(wallet.networks().size(), 1);
        QCOMPARE(network()["state"].toString(), QString("waiting"));
        // событие другого кошелька к открытому не относится
        wallet.applyNetwork({{"wallet", "other"}, {"coin", "btc"}, {"state", "ready"}, {"text", "9 BTC"}});
        QCOMPARE(network()["state"].toString(), QString("waiting"));
        wallet.applyNetwork({{"wallet", ""}, {"coin", "btc"}, {"state", "ready"}, {"text", "1 BTC"}});
        QCOMPARE(network()["text"].toString(), QString("1 BTC"));
        // идёт обновление: прежняя сумма видна, пока не пришла новая
        wallet.applyNetwork({{"wallet", ""}, {"coin", "btc"}, {"state", "loading"}});
        QCOMPARE(network()["state"].toString(), QString("loading"));
        QCOMPARE(network()["text"].toString(), QString("1 BTC"));
        // ошибка показывается и уходит со следующим удачным ответом
        wallet.applyNetwork({{"wallet", ""}, {"coin", "btc"}, {"state", "failed"}, {"error", "нет связи"}});
        QCOMPARE(network()["error"].toString(), QString("нет связи"));
        wallet.applyNetwork({{"wallet", ""}, {"coin", "btc"}, {"state", "ready"}, {"text", "2 BTC"}});
        QVERIFY(!network().contains("error"));
        QCOMPARE(network()["text"].toString(), QString("2 BTC"));
        // состав сетей пришёл повторно: известное о сети не теряется
        wallet.setCoins(QJsonArray{QJsonObject{{"id", "btc"}, {"name", "Bitcoin"}, {"symbol", "BTC"}},
                                   QJsonObject{{"id", "eth"}, {"name", "Ethereum"}, {"symbol", "ETH"}}});
        QCOMPARE(wallet.networks().size(), 2);
        QCOMPARE(network()["text"].toString(), QString("2 BTC"));
    }

    void codesCountDownAndExpire()
    {
        CodeModel model;
        model.reset(QJsonArray{QJsonObject{{"id", "a"}, {"kind", "login"}, {"title", "Mail"}},
                               QJsonObject{{"id", "b"}, {"kind", "login"}, {"title", "Bank"}}});
        QCOMPARE(model.pending(), (QStringList{"a", "b"}));
        model.setCode("a", QJsonObject{{"code", "123456"}, {"next", "654321"}, {"remaining", 2}, {"period", 30}});
        QCOMPARE(model.pending(), QStringList{"b"});
        // запись без кода не отсчитывается и не считается истёкшей
        QVERIFY(model.tick().isEmpty());
        QCOMPARE(model.data(model.index(0), CodeModel::Remaining).toInt(), 1);
        QCOMPARE(model.tick(), QStringList{"a"});
        // список обновился: уже известный код остаётся на месте
        model.reset(QJsonArray{QJsonObject{{"id", "b"}, {"kind", "login"}, {"title", "Bank"}},
                               QJsonObject{{"id", "a"}, {"kind", "login"}, {"title", "Mail renamed"}}});
        QCOMPARE(model.data(model.index(1), CodeModel::Code).toString(), "123456");
        QCOMPARE(model.data(model.index(1), CodeModel::Title).toString(), "Mail renamed");
    }

    void tileLetterAndColour()
    {
        QCOMPARE(EntryModel::letter("  mail"), "M");
        QCOMPARE(EntryModel::letter("«яндекс»"), "Я");
        QCOMPARE(EntryModel::letter("--"), "?");
        // 'A' = 65: оттенок 65 из 360, как считало прежнее окно
        QCOMPARE(EntryModel::tint("A").hslHue(), 65);
        QCOMPARE(EntryModel::tint("Mail"), EntryModel::tint("Mail"));
    }

    void entryCardHidesServiceFields()
    {
        const QJsonObject detail{
            {"summary", QJsonObject{{"id", "a"}, {"kind", "login"}, {"title", "Mail"}, {"has_otp", true}}},
            {"notes", "n"},
            {"fields", QJsonArray{
                 QJsonObject{{"name", "UserName"}, {"value", "me"}, {"protected", false}},
                 QJsonObject{{"name", "Password"}, {"value", QJsonValue::Null}, {"protected", true}},
                 QJsonObject{{"name", "URL"}, {"value", ""}, {"protected", false}},
                 QJsonObject{{"name", "otp"}, {"value", QJsonValue::Null}, {"protected", true}},
             }},
        };
        const QVariantMap card = Vault::describe(detail, {});
        QCOMPARE(card["fields"].toList()[0].toMap()["label"].toString(), "Логин");
        const QVariantList fields = card["fields"].toList();
        QCOMPARE(fields.size(), 2);
        QCOMPARE(fields[0].toMap()["copyAs"].toString(), "username");
        QCOMPARE(fields[1].toMap()["hidden"].toBool(), true);
        QCOMPARE(fields[1].toMap()["copyAs"].toString(), "password");
        QCOMPARE(card["hasOtp"].toBool(), true);
    }

    void brandLookup()
    {
        const Brands brands("github\t181717\tGitHub\t\tM0 0\n"
                            "steam\t000000\tSteam\t\tM1 1\n"
                            "mailru\t005FF9\tMail.Ru\tmail.ru\tM2 2\n");
        QCOMPARE(brands.find("GitHub", "")->slug, "github");
        QCOMPARE(brands.find("Работа", "https://gist.github.com/x")->slug, "github");
        QCOMPARE(brands.find("Игры", "https://store.steampowered.com")->slug, "steam");
        // служебный поддомен сам по себе логотип не выбирает
        QVERIFY(!brands.find("Почта", "https://mail.example.com"));
        QVERIFY(!brands.find("X", "не адрес"));
        QCOMPARE(brands.bySlug("mailru")->path, "M2 2");
        QVERIFY(brands.forEntry("login", "GitHub", ""));
        QVERIFY(!brands.forEntry("note", "GitHub", ""));
        // почти чёрный логотип на тёмной плитке белый, тёмный цветной осветляется
        QCOMPARE(Brands::inkOnDark(QColor("#181717")), QColor(Qt::white));
        QVERIFY(Brands::inkOnDark(QColor("#005FF9")).lightnessF() > 0.6);
        QCOMPARE(Brands::inkOnDark(QColor("#FFE066")), QColor("#FFE066"));
    }

    void themeFromFile()
    {
        QTemporaryDir dir;
        QFile file(dir.filePath("a.json"));
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write("{\"themes\":[{\"name\":\"Other\",\"colors\":{\"background\":\"#000000\"}},"
                   "{\"name\":\"Mine\",\"colors\":{\"background\":\"#FAFAFA\","
                   "\"border\":\"#11223344\",\"foreground\":\"bad\"}}]}");
        file.close();
        const QHash<QString, QString> colors = themeColors(dir.path(), "Mine");
        QCOMPARE(colors.value("window"), "#FAFAFA");
        // светлая тема не применяется: окна только тёмные
        QFile light(dir.filePath("b.json"));
        QVERIFY(light.open(QIODevice::WriteOnly));
        light.write("{\"themes\":[{\"name\":\"Day\",\"mode\":\"light\",\"colors\":{\"background\":\"#FFFFFF\"}}]}");
        light.close();
        QVERIFY(themeColors(dir.path(), "Day").isEmpty());
        // прозрачность переезжает из конца в начало
        QCOMPARE(colors.value("border"), "#44112233");
        QVERIFY(!colors.contains("text"));
        QVERIFY(themeColors(dir.path(), "Нет такой").isEmpty());
    }

    void autotypeWindows()
    {
        const QJsonArray windows = Vault::windowsFrom("Firefox*\n  \n*a = b* = {PASSWORD}{ENTER}\n");
        QCOMPARE(windows.size(), 2);
        QCOMPARE(windows[0].toArray()[0].toString(), "Firefox*");
        QCOMPARE(windows[0].toArray()[1].toString(), "");
        QCOMPARE(windows[1].toArray()[0].toString(), "*a = b*");
        QCOMPARE(windows[1].toArray()[1].toString(), "{PASSWORD}{ENTER}");
        QCOMPARE(Vault::windowsFrom(Vault::windowsText(windows)), windows);
    }

    void profilesFromFolder()
    {
        QTemporaryDir dir;
        for (const char *name : {"work.toml", "default.toml", "bad name.toml", "note.txt"}) {
            QFile file(dir.filePath(name));
            QVERIFY(file.open(QIODevice::WriteOnly));
        }
        QCOMPARE(Vault::profilesIn(dir.path()), QStringList{"work"});
        QVERIFY(Daemon::socketPath("work").endsWith("/keywarden/profiles/work/daemon.sock"));
        QVERIFY(Daemon::socketPath("default").endsWith("/keywarden/daemon.sock"));
    }

    void sortOrders()
    {
        const QJsonArray entries{
            QJsonObject{{"title", "beta"}, {"modified", "2026-01-02"}, {"created", "2026-01-01"}},
            QJsonObject{{"title", "Alpha"}, {"modified", "2026-01-01"}, {"created", "2026-01-03"}},
        };
        const auto first = [&](const QString &sort) {
            return Vault::sorted(entries, sort).at(0).toObject()["title"].toString();
        };
        QCOMPARE(first("manual"), "beta");
        QCOMPARE(first("title"), "Alpha");
        QCOMPARE(first("modified"), "beta");
        QCOMPARE(first("created"), "Alpha");
    }

    void importFormatByExtension()
    {
        QCOMPARE(Vault::importFormat("/a/Old.KDBX"), "keepass");
        QCOMPARE(Vault::importFormat("bitwarden_export.json"), "bitwarden");
        QCOMPARE(Vault::importFormat("codes.2fas"), "two_fas");
        QCOMPARE(Vault::importFormat("chrome.csv"), "csv");
    }

    void draftAndPatch()
    {
        const Vault::Template login{
            {{"name", "UserName"}, {"label", "Логин"}, {"protected", false}, {"hint", ""}},
            {{"name", "Password"}, {"label", "Пароль"}, {"protected", true}, {"hint", ""}},
            {{"name", "URL"}, {"label", "Адрес"}, {"protected", false}, {"hint", "https://"}},
        };
        const QJsonObject detail{
            {"summary", QJsonObject{{"id", "a"}, {"kind", "login"}, {"title", "Mail"},
                                    {"tags", QJsonArray{"work"}}}},
            {"notes", "n"},
            {"fields", QJsonArray{
                 QJsonObject{{"name", "UserName"}, {"value", "me"}, {"protected", false}},
                 QJsonObject{{"name", "Password"}, {"value", "pw"}, {"protected", true}},
                 QJsonObject{{"name", "PIN code"}, {"value", "1"}, {"protected", true}},
                 QJsonObject{{"name", "TOTP Seed"}, {"value", "s"}, {"protected", true}},
             }},
        };
        QVariantMap draft = Vault::draft(detail, login, "login", "g1");
        QVariantList fields = draft["fields"].toList();
        draft["autotypeWindows"] = QString();
        // три поля шаблона и одно своё; служебное в редактор не попадает
        QCOMPARE(fields.size(), 4);
        QCOMPARE(fields[2].toMap()["value"].toString(), "");
        QCOMPARE(fields[3].toMap()["custom"].toBool(), true);
        QCOMPARE(draft["existing"].toStringList(), (QStringList{"UserName", "Password", "PIN code"}));
        QCOMPARE(draft["tags"].toString(), "work");

        // логин стёрли, своё поле убрали, адрес заполнили, теги переписали
        QVariantMap user = fields[0].toMap();
        user["value"] = "";
        QVariantMap url = fields[2].toMap();
        url["value"] = "https://x";
        draft["fields"] = QVariantList{user, fields[1], url};
        draft["tags"] = "#a, b c ;a";
        const QJsonObject patch = Vault::patch(draft);
        QCOMPARE(patch["remove"].toArray(), (QJsonArray{"UserName", "PIN code"}));
        QCOMPARE(patch["tags"].toArray(), (QJsonArray{"a", "b c"}));
        QCOMPARE(patch["group"].toString(), "g1");
        QVERIFY(patch.contains("expires") && patch["expires"].isNull());
        QCOMPARE(patch["autotype"]["enabled"].toBool(), true);
        QVERIFY(patch["autotype"]["sequence"].isNull());
        draft["autotype"] = false;
        draft["sequence"] = "{PASSWORD}{ENTER}";
        const QJsonObject typed = Vault::patch(draft)["autotype"].toObject();
        QCOMPARE(typed["enabled"].toBool(), false);
        QCOMPARE(typed["sequence"].toString(), "{PASSWORD}{ENTER}");
        draft["expires"] = " 2027-01-31 ";
        QCOMPARE(Vault::patch(draft)["expires"].toString(), "2027-01-31");
        const QJsonArray set = patch["set"].toArray();
        QCOMPARE(set.size(), 4);
        QCOMPARE(set[0].toObject()["name"].toString(), "Title");
        QCOMPARE(set[3].toObject()["value"].toString(), "https://x");
        QVERIFY(!set[2].toObject().contains("protected"));

        // новая запись: пустые поля не отправляются, удалять нечего
        const QJsonObject blank = Vault::patch(Vault::draft({}, login, "login", "g1"));
        QCOMPARE(blank["set"].toArray().size(), 2);
        QVERIFY(blank["remove"].toArray().isEmpty());
    }
};

// аварийному листу нужны шрифты, а они есть только у приложения с графикой
QTEST_MAIN(EntryModelTest)
#include "entrymodel_test.moc"
