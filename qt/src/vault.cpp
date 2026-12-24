#include "vault.h"

#include "appearance.h"
#include "brands.h"
#include "emergencykit.h"

#include <QFile>
#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
#include <QProcess>
#include <QUrl>
#include <memory>
#ifdef Q_OS_LINUX
#include <sys/prctl.h>
#endif
#include <QJsonArray>
#include <QRegularExpression>
#include <QSet>
#include <QStandardPaths>

namespace {
// у службы предел по умолчанию 50 записей; окну нужна вся база, строки всё равно ленивые
constexpr int kEverything = 100000;

// служебные поля: код 2FA показан отдельным блоком, остальное правится в редакторе
bool hiddenField(const QString &name)
{
    // сид-фраза, ключ и адреса кошелька: их показывает приложение кошелька после подтверждения
    static const QStringList wallet{"Seed", "Passphrase", "Private Key", "Addresses", "xpub"};
    return wallet.contains(name) || name == "URL Match" || name == "otp" || name == "TOTP Seed" || name == "TOTP Settings"
        || name.startsWith("KeePassXC-") || name.startsWith("_") || name.startsWith("keywarden:ssh-");
}
} // namespace

Vault::Vault(QObject *parent) : QObject(parent)
{
    connect(&daemon_, &Daemon::opened, this, [this] {
        loadTemplates();
        refresh();
    });
    connect(&daemon_, &Daemon::closed, this, [this](const QString &reason) {
        locked_ = true;
        entries_.reset({});
        say(reason);
    });
    // правка из службы приходит пачкой событий (тег на 200 записей): список перечитывается один раз
    refreshTimer_.setSingleShot(true);
    refreshTimer_.setInterval(100);
    connect(&refreshTimer_, &QTimer::timeout, this, &Vault::refresh);
    connect(&daemon_, &Daemon::event, this, [this](const QString &name) {
        if (name == "locked" || name == "unlocked" || name == "changed" || name == "merged")
            refreshTimer_.start();
    });
    totpTimer_.setInterval(1000);
    // секунды считаем сами, у службы спрашиваем только новый код
    connect(&totpTimer_, &QTimer::timeout, this, [this] {
        const int remaining = totp_.value("remaining").toInt() - 1;
        if (remaining <= 0)
            return loadTotp();
        totp_["remaining"] = remaining;
        emit totpChanged();
    });
    codeTimer_.setInterval(1000);
    connect(&codeTimer_, &QTimer::timeout, this, [this] {
        // секунды окно считает само, у службы спрашивает только истёкшие коды
        for (const QString &id : codes_.tick())
            askCode(id);
    });
    hideTimer_.setSingleShot(true);
    hideTimer_.setInterval(30000);
    connect(&hideTimer_, &QTimer::timeout, this, [this] {
        if (revealed_)
            setRevealed(false);
    });
    scopeTitle_ = tr("Все записи");
    const QString wanted = qEnvironmentVariable("KEYWARDEN_PROFILE");
    if (!wanted.isEmpty())
        profile_ = wanted;
    daemon_.open(profile_);
}

QString Vault::errorOf(const QJsonObject &reply)
{
    lastError_ = reply["kind"] == "error" ? reply["message"].toString() : QString();
    return lastError_;
}

void Vault::callLong(const QJsonObject &request, Daemon::Reply reply)
{
    ++busy_;
    emit busyChanged();
    daemon_.call(request, [this, reply = std::move(reply)](const QJsonObject &answer) {
        --busy_;
        emit busyChanged();
        reply(answer);
    });
}

void Vault::say(const QString &message)
{
    // пустое сообщение прежнего не стирает: иначе ответ на следующий запрос тут же
    // убирает с экрана ошибку (например, «неверный пароль»)
    if (!message.isEmpty())
        message_ = message;
    emit changed();
    if (!message.isEmpty())
        emit notice(message, message == lastError_, false);
}

void Vault::refresh()
{
    daemon_.call({{"cmd", "status"}}, [this](const QJsonObject &reply) {
        const bool wasLocked = locked_;
        locked_ = reply["locked"].toBool(true);
        total_ = reply["entries"].toInt();
        quickUnlock_ = reply["quick_unlock"].toBool();
        keyfile_ = reply["keyfile"].toString();
        yubikey_ = reply["yubikey"].toString();
        fileName_ = QFileInfo(reply["path"].toString(reply["default_path"].toString())).fileName();
        if (locked_) {
            entries_.reset({});
            codes_.reset({});
            if (!health_.isEmpty()) {
                health_.clear();
                emit healthChanged();
            }
            emit codesChanged();
            groups_.clear();
            tags_.clear();
            openId_.clear();
            entry_.clear();
            totp_.clear();
            totpTimer_.stop();
            emit sidebarChanged();
            emit entryChanged();
            emit totpChanged();
        }
        // базу только что открыли: старая ошибка разблокировки больше не к месту.
        // При обычном обновлении сообщение не трогаем: оно может быть о только что сделанном
        if (wasLocked && !locked_)
            message_.clear();
        say(errorOf(reply));
        if (!locked_) {
            loadSidebar();
            search(query_);
            loadEntry();
            loadSync();
            loadSshOutside();
            loadCodes();
            // настройки компьютера нужны и главному окну (включён ли агент SSH)
            daemon_.call({{"cmd", "prefs"}}, [this](const QJsonObject &reply) {
                if (reply["kind"] == "prefs")
                    prefs_ = reply["prefs"].toObject();
                emit settingsChanged();
            });
        }
    });
}

void Vault::loadSidebar()
{
    daemon_.call({{"cmd", "groups"}}, [this](const QJsonObject &reply) {
        groups_.clear();
        groupChoices_.clear();
        groupIds_.clear();
        binPath_.clear();
        for (const QJsonValue &value : reply["groups"].toArray()) {
            const QJsonObject group = value.toObject();
            const bool root = group["parent"].isNull();
            groupIds_.insert(root ? QString() : group["path"].toString(), group["id"].toString());
            if (group["is_recycle_bin"].toBool())
                binPath_ = group["path"].toString();
            if (!group["is_recycle_bin"].toBool())
                groupChoices_.append(QVariantMap{
                    {"id", group["id"].toString()},
                    {"label", root ? tr("Без папки") : group["path"].toString()},
                    {"name", root ? tr("Без папки") : group["name"].toString()},
                    {"depth", root ? 0 : group["depth"].toInt() - 1}});
            // корень базы это «Все записи»
            if (root)
                continue;
            groups_.append(QVariantMap{{"id", group["id"].toString()},
                                       {"name", group["name"].toString()},
                                       {"depth", group["depth"].toInt() - 1},
                                       {"entries", group["entries"].toInt()},
                                       {"bin", group["is_recycle_bin"].toBool()}});
        }
        emit sidebarChanged();
    });
    daemon_.call({{"cmd", "tags"}}, [this](const QJsonObject &reply) {
        tags_.clear();
        for (const QJsonValue &value : reply["tags"].toArray()) {
            const QJsonArray tag = value.toArray();
            tags_.append(QVariantMap{{"name", tag[0].toString()}, {"entries", tag[1].toInt()}});
        }
        emit sidebarChanged();
    });
}

void Vault::unlock(const QString &password)
{
    // ponytail: пароль лежит в QString и не затирается; перед выпуском нужен затираемый буфер
    message_.clear();
    QJsonObject request{{"cmd", "unlock"}, {"password", password}};
    if (!keyfile_.isEmpty())
        request["keyfile"] = keyfile_;
    if (!yubikey_.isEmpty())
        request["yubikey"] = yubikey_;
    ++busy_;
    emit busyChanged();
    daemon_.callSecret(request, [this](const QJsonObject &reply) {
        --busy_;
        emit busyChanged();
        say(errorOf(reply));
        refresh();
    });
}

QString Vault::keyHint() const
{
    QStringList parts;
    if (!keyfile_.isEmpty())
        parts.append(tr("файл-ключ %1").arg(QFileInfo(keyfile_).fileName()));
    if (!yubikey_.isEmpty())
        parts.append(tr("YubiKey, слот %1").arg(yubikey_));
    return parts.join(", ");
}

void Vault::create(const QUrl &file, const QString &password)
{
    callLong({{"cmd", "create"}, {"path", file.toLocalFile()}, {"password", password}},
                 [this](const QJsonObject &reply) {
                     say(errorOf(reply));
                     refresh();
                 });
}

void Vault::previewOtp(const QString &input)
{
    daemon_.call({{"cmd", "otp_preview"}, {"input", input},
                  {"issuer", entry_.value("title").toString()}},
                 [this](const QJsonObject &reply) {
                     emit otpPreviewed(reply["code"]["code"].toString(), errorOf(reply));
                 });
}

void Vault::setOtp(const QString &value)
{
    daemon_.call({{"cmd", "set_otp"}, {"id", openId_}, {"value", value}},
                 [this](const QJsonObject &reply) {
                     const QString error = errorOf(reply);
                     say(error.isEmpty() ? tr("2FA добавлена") : error);
                     loadEntry();
                 });
}

void Vault::scanOtp(const QUrl &file)
{
    QJsonObject request{{"cmd", "otp_scan"}};
    if (!file.isEmpty())
        request["path"] = file.toLocalFile();
    daemon_.call(request, [this](const QJsonObject &reply) {
        if (reply["kind"] == "otp_scanned")
            emit otpScanned(reply["text"].toString());
        else
            say(errorOf(reply));
    });
}

void Vault::unlockPin(const QString &pin)
{
    message_.clear();
    callLong({{"cmd", "quick_unlock"}, {"pin", pin}}, [this](const QJsonObject &reply) {
        say(errorOf(reply));
        refresh();
    });
}

void Vault::sshConnect(const QString &id)
{
    daemon_.call({{"cmd", "ssh_connect"}, {"id", id}}, [this](const QJsonObject &reply) {
        const QString error = errorOf(reply);
        if (error.isEmpty())
            emit delivered();
        else
            say(error);
    });
}

void Vault::autotype(const QString &id)
{
    daemon_.call({{"cmd", "auto_type"}, {"id", id}}, [this](const QJsonObject &reply) {
        const QString error = errorOf(reply);
        if (error.isEmpty())
            emit delivered();
        else
            say(tr("автоввод: %1").arg(error));
    });
}

void Vault::lock()
{
    daemon_.call({{"cmd", "lock"}}, [this](const QJsonObject &reply) {
        say(errorOf(reply));
        refresh();
    });
}

void Vault::search(const QString &query)
{
    query_ = query;
    QJsonObject filter;
    QString text = query;
    // «Коды 2FA» это не папка и не тип, а условие поиска
    if (scope_ == "otp")
        text = "is:otp " + query;
    else if (scope_ != "all")
        filter[scope_] = scopeValue_;
    if (!kindFilter_.isEmpty() && !filter.contains("kind"))
        filter["kind"] = kindFilter_;
    // первый тег идёт условием службы (в нём допустимы пробелы), остальные словами запроса
    for (const QString &tag : tagFilter_) {
        if (!filter.contains("tag"))
            filter["tag"] = tag;
        else
            text = "#" + tag + " " + text;
    }
    filter["manual"] = sort_ == "manual";
    const quint64 mine = ++searches_;
    emit searchingChanged();
    daemon_.call({{"cmd", "search"}, {"query", text}, {"limit", kEverything}, {"filter", filter}},
                 [this, mine](const QJsonObject &reply) {
                     if (mine != searches_)
                         return;
                     entries_.reset(sorted(reply["entries"].toArray(), sort_));
                     answered_ = mine;
                     emit searchingChanged();
                     say(errorOf(reply));
                     for (const QString &uuid : entries_.missingIcons()) {
                         // отметка «запрошена», чтобы следующий поиск не спрашивал её снова
                         entries_.setIcon(uuid, {});
                         daemon_.call({{"cmd", "icon_data"}, {"uuid", uuid}},
                                      [this, uuid](const QJsonObject &icon) {
                                          if (icon["kind"] == "icon_data")
                                              entries_.setIcon(uuid, icon["data"].toString());
                                      });
                     }
                 });
}

void Vault::setScope(const QString &scope, const QString &value, const QString &title)
{
    scope_ = scope;
    scopeValue_ = value;
    scopeTitle_ = title;
    emit scopeChanged();
    search(query_);
}

void Vault::setKindFilter(const QString &kind)
{
    if (kind == kindFilter_)
        return;
    kindFilter_ = kind;
    emit scopeChanged();
    search(query_);
}

void Vault::toggleTag(const QString &tag)
{
    if (!tagFilter_.removeOne(tag))
        tagFilter_.append(tag);
    emit scopeChanged();
    search(query_);
}

void Vault::open(const QString &id)
{
    if (id == openId_)
        return;
    openId_ = id;
    revealed_ = false;
    loadEntry();
}

void Vault::watchCodes(bool on, const QString &query)
{
    codesShown_ = on;
    codeQuery_ = query;
    if (!on) {
        codeTimer_.stop();
        return;
    }
    codeTimer_.start();
    loadCodes();
}

void Vault::loadCodes()
{
    if (!codesShown_ || locked_)
        return;
    const QString query = codeQuery_;
    daemon_.call({{"cmd", "search"}, {"query", "is:otp " + query}, {"limit", kEverything},
                  {"filter", QJsonObject{{"manual", query.isEmpty()}}}},
                 [this, query](const QJsonObject &reply) {
                     if (query != codeQuery_ || reply["kind"] != "entries")
                         return;
                     codes_.reset(reply["entries"].toArray());
                     emit codesChanged();
                     for (const QString &id : codes_.pending())
                         askCode(id);
                 });
}

void Vault::askCode(const QString &id)
{
    daemon_.call({{"cmd", "totp"}, {"id", id}}, [this, id](const QJsonObject &reply) {
        if (reply["kind"] == "totp")
            codes_.setCode(id, reply["code"].toObject());
    });
}

void Vault::close()
{
    if (openId_.isEmpty())
        return;
    openId_.clear();
    entry_.clear();
    totp_.clear();
    totpTimer_.stop();
    revealed_ = false;
    emit entryChanged();
    emit totpChanged();
}

void Vault::setRevealed(bool revealed)
{
    revealed_ = revealed;
    revealed ? hideTimer_.start() : hideTimer_.stop();
    loadEntry();
}

void Vault::loadEntry()
{
    if (openId_.isEmpty())
        return;
    const QString id = openId_;
    daemon_.call({{"cmd", "get"}, {"id", id}, {"reveal", revealed_}},
                 [this, id](const QJsonObject &reply) {
                     if (id != openId_)
                         return;
                     // запись могли удалить, пока окно было открыто
                     const QJsonObject detail = reply["entry"].toObject();
                     const QString kind = detail["summary"]["kind"].toString();
                     entry_ = reply["kind"] == "entry" ? describe(detail, templateOf(kind))
                                                        : QVariantMap();
                     emit entryChanged();
                     const bool hasOtp = entry_.value("hasOtp").toBool();
                     if (hasOtp && !totpTimer_.isActive()) {
                         totpTimer_.start();
                         loadTotp();
                     } else if (!hasOtp) {
                         totpTimer_.stop();
                         totp_.clear();
                         emit totpChanged();
                     }
                 });
}

void Vault::loadTotp()
{
    const QString id = openId_;
    daemon_.call({{"cmd", "totp"}, {"id", id}}, [this, id](const QJsonObject &reply) {
        if (id != openId_ || reply["kind"] != "totp")
            return;
        const QJsonObject code = reply["code"].toObject();
        totp_ = {{"code", code["code"].toString()},
                 {"remaining", code["remaining"].toInt()},
                 {"period", code["period"].toInt(30)}};
        emit totpChanged();
    });
}

void Vault::copy(const QString &id, const QString &field)
{
    daemon_.call({{"cmd", "copy"}, {"id", id}, {"field", field}}, [this](const QJsonObject &reply) {
        const QString error = errorOf(reply);
        if (error.isEmpty())
            emit delivered();
        say(error.isEmpty() ? tr("Скопировано, буфер очистится сам") : error);
    });
}

void Vault::loadTemplates()
{
    daemon_.call({{"cmd", "templates"}}, [this](const QJsonObject &reply) {
        templates_.clear();
        for (const QJsonValue &value : reply["kinds"].toArray()) {
            const QJsonObject kind = value.toObject();
            templates_.insert(kind["kind"].toString(), kind.toVariantMap());
        }
        emit templatesChanged();
    });
}

Vault::Template Vault::templateOf(const QString &kind) const
{
    Template fields;
    for (const QVariant &field : templates_.value(kind).value("fields").toList())
        fields.append(field.toMap());
    return fields;
}

QVariantMap Vault::kindLabels() const
{
    QVariantMap labels;
    for (auto it = templates_.begin(); it != templates_.end(); ++it)
        labels.insert(it.key(), it.value().value("label"));
    return labels;
}

void Vault::compose(const QString &kind)
{
    const QString group = scope_ == "group" ? scopeValue_ : groupIds_.value(QString());
    emit editorReady(draft({}, templateOf(kind), kind, group));
}

void Vault::rate(const QString &password, const QStringList &hints, const QString &entry)
{
    QJsonObject request{{"cmd", "strength"}, {"password", password}, {"hints", QJsonArray::fromStringList(hints)}};
    if (!entry.isEmpty())
        request["entry"] = entry;
    daemon_.callSecret(request, [this](const QJsonObject &reply) {
        if (reply["kind"] != "strength")
            return;
        QStringList reused;
        for (const QJsonValue &title : reply["reused"].toArray())
            reused.append(title.toString());
        emit rated(reply["score"].toInt(), reused, reply["reused_count"].toInt());
    });
}

void Vault::edit(const QString &wanted)
{
    if (openId_.isEmpty())
        return;
    daemon_.call({{"cmd", "get"}, {"id", openId_}, {"reveal", true}},
                 [this, wanted](const QJsonObject &reply) {
                     if (reply["kind"] != "entry")
                         return say(errorOf(reply));
                     const QJsonObject detail = reply["entry"].toObject();
                     const QJsonObject summary = detail["summary"].toObject();
                     // другой тип: те же значения, но поля шаблона нового типа
                     const QString kind = wanted.isEmpty() ? summary["kind"].toString() : wanted;
                     emit editorReady(draft(detail, templateOf(kind), kind,
                                            groupIds_.value(summary["group"].toString())));
                 });
}

void Vault::save(const QVariantMap &draft)
{
    const QString id = draft.value("id").toString();
    QJsonObject request{{"cmd", id.isEmpty() ? "add" : "update"}, {"patch", patch(draft)}};
    if (!id.isEmpty())
        request["id"] = id;
    daemon_.call(request, [this](const QJsonObject &reply) {
        const QString error = errorOf(reply);
        if (!error.isEmpty())
            return say(error);
        // новую запись сразу открываем; список обновится по событию службы
        if (reply["kind"] == "created")
            openId_ = reply["id"].toString();
        revealed_ = false;
        loadEntry();
        say(tr("Сохранено"));
        emit saved();
    });
}

void Vault::remove(const QString &id)
{
    removeMany({id});
}

void Vault::removeMany(const QStringList &ids)
{
    if (ids.isEmpty())
        return;
    // сначала узнаём папки: из корзины и в базе без корзины удаление окончательное, о нём спрашиваем
    auto groups = std::make_shared<QHash<QString, QString>>();
    auto left = std::make_shared<int>(ids.size());
    for (const QString &id : ids) {
        daemon_.call({{"cmd", "get"}, {"id", id}}, [this, id, groups, left](const QJsonObject &got) {
            if (errorOf(got).isEmpty())
                groups->insert(id, got["entry"]["summary"]["group"].toString());
            if (--*left > 0 || groups->isEmpty())
                return;
            pendingRemove_ = *groups;
            int permanent = 0;
            for (const QString &path : std::as_const(*groups))
                permanent += removesForever(path) ? 1 : 0;
            if (permanent > 0)
                emit confirmForever(permanent);
            else
                confirmRemove();
        });
    }
}

void Vault::saveEmergencyKit(const QUrl &file)
{
    daemon_.call({{"cmd", "status"}}, [this, file](const QJsonObject &status) {
        daemon_.call({{"cmd", "sync_journal"}}, [this, file, status](const QJsonObject &sync) {
            EmergencyKit kit;
            kit.database = status["path"].toString();
            if (kit.database.isEmpty())
                kit.database = status["default_path"].toString();
            kit.keyfile = status["keyfile"].toString();
            kit.yubikey = status["yubikey"].toString();
            kit.webdav = sync["remote"]["webdav_url"].toString();
            kit.profile = profile_;
            const QString error = writeEmergencyKit(file.toLocalFile(), kit);
            say(error.isEmpty() ? tr("Аварийный лист сохранён: распечатайте его и удалите файл") : error);
        });
    });
}

void Vault::emptyBin(const QString &binId)
{
    daemon_.call({{"cmd", "search"}, {"query", ""}, {"limit", kEverything}, {"filter", QJsonObject{{"group", binId}}}},
                 [this](const QJsonObject &reply) {
                     QStringList ids;
                     for (const QJsonValue &entry : reply["entries"].toArray())
                         ids.append(entry["id"].toString());
                     if (ids.isEmpty())
                         return say(errorOf(reply).isEmpty() ? tr("Корзина уже пуста") : errorOf(reply));
                     removeMany(ids);
                 });
}

bool Vault::removesForever(const QString &groupPath) const
{
    if (!database_.value("recycle_bin").toBool(true))
        return true;
    return !binPath_.isEmpty() && (groupPath == binPath_ || groupPath.startsWith(binPath_ + '/'));
}

void Vault::confirmRemove()
{
    const QHash<QString, QString> groups = std::exchange(pendingRemove_, {});
    removed_.clear();
    auto left = std::make_shared<int>(groups.size());
    auto gone = std::make_shared<int>(0);
    for (auto it = groups.cbegin(); it != groups.cend(); ++it) {
        const QString id = it.key();
        const bool permanent = removesForever(it.value());
        const QString group = groupIds_.value(it.value());
        daemon_.call({{"cmd", "delete"}, {"id", id}}, [this, id, group, permanent, left, gone](const QJsonObject &reply) {
            const QString error = errorOf(reply);
            if (!error.isEmpty())
                say(error);
            else if (permanent)
                ++*gone;
            else
                removed_.append({id, group});
            if (id == openId_ && error.isEmpty()) {
                openId_.clear();
                entry_.clear();
                emit entryChanged();
            }
            if (--*left > 0)
                return;
            // «Отменить» только для того, что лежит в корзине: удалённое насовсем не вернуть
            if (!removed_.isEmpty())
                emit notice(removed_.size() == 1 ? tr("Запись в корзине")
                                                 : tr("В корзине записей: %1").arg(removed_.size()),
                            false, true);
            else if (*gone > 0)
                say(*gone == 1 ? tr("Запись удалена насовсем") : tr("Удалено насовсем записей: %1").arg(*gone));
        });
    }
}

void Vault::cancelRemove()
{
    pendingRemove_.clear();
}

void Vault::undoRemove()
{
    for (const auto &[id, group] : std::exchange(removed_, {}))
        change({{"cmd", "move_entry"}, {"id", id}, {"group", group}});
}

void Vault::moveMany(const QStringList &ids, const QString &groupId)
{
    for (const QString &id : ids)
        change({{"cmd", "move_entry"}, {"id", id}, {"group", groupId}});
    say(tr("Перемещено записей: %1").arg(ids.size()));
}

void Vault::tagMany(const QStringList &ids, const QString &tag)
{
    for (const QString &id : ids)
        addTag(id, tag);
    say(tr("Тег добавлен записям: %1").arg(ids.size()));
}


void Vault::change(const QJsonObject &request)
{
    daemon_.call(request, [this](const QJsonObject &reply) {
        const QString error = errorOf(reply);
        if (!error.isEmpty())
            say(error);
    });
}

void Vault::perform(const QJsonObject &request, const QString &done)
{
    callLong(request, [this, done](const QJsonObject &reply) {
        const QString error = errorOf(reply);
        say(error.isEmpty() ? done : error);
        if (error.isEmpty())
            loadSettings();
    });
}

void Vault::setSort(const QString &sort)
{
    sort_ = sort;
    emit scopeChanged();
    search(query_);
}

QJsonArray Vault::sorted(QJsonArray entries, const QString &sort)
{
    if (sort != "title" && sort != "modified" && sort != "created")
        return entries;
    QList<QJsonValue> list(entries.begin(), entries.end());
    std::stable_sort(list.begin(), list.end(), [&](const QJsonValue &a, const QJsonValue &b) {
        if (sort == "title")
            return a["title"].toString().toLower() < b["title"].toString().toLower();
        // время в ISO: строки сравниваются как даты; новые сверху
        return a[sort].toString() > b[sort].toString();
    });
    QJsonArray result;
    for (const QJsonValue &value : list)
        result.append(value);
    return result;
}

void Vault::moveEntry(const QString &id, const QString &groupId)
{
    perform({{"cmd", "move_entry"}, {"id", id}, {"group", groupId}}, tr("Запись перемещена"));
}

void Vault::reorderEntry(const QString &id, const QString &targetId, bool after)
{
    if (id != targetId)
        change({{"cmd", "reorder_entry"}, {"id", id}, {"target", targetId}, {"after", after}});
}

void Vault::tagEntry(const QString &id, const QString &tag)
{
    addTag(id, tag);
    say(tr("Тег добавлен"));
}

void Vault::addTag(const QString &id, const QString &tag)
{
    daemon_.call({{"cmd", "get"}, {"id", id}}, [this, id, tag](const QJsonObject &reply) {
        QJsonArray tags = reply["entry"]["summary"]["tags"].toArray();
        if (reply["kind"] != "entry" || tags.contains(tag))
            return;
        tags.append(tag);
        change({{"cmd", "update"}, {"id", id}, {"patch", QJsonObject{{"tags", tags}}}});
    });
}

QString Vault::favoriteTag() const
{
    return tr("Избранное");
}

void Vault::untagEntry(const QString &id, const QString &tag)
{
    daemon_.call({{"cmd", "get"}, {"id", id}}, [this, id, tag](const QJsonObject &reply) {
        QJsonArray tags;
        for (const QJsonValue &value : reply["entry"]["summary"]["tags"].toArray())
            if (value.toString() != tag)
                tags.append(value);
        if (reply["kind"] != "entry")
            return;
        perform({{"cmd", "update"}, {"id", id}, {"patch", QJsonObject{{"tags", tags}}}},
                tr("Тег убран"));
    });
}

void Vault::requestOtpQr()
{
    daemon_.call({{"cmd", "otp_qr"}, {"id", openId_}}, [this](const QJsonObject &reply) {
        if (reply["kind"] != "otp_qr")
            return say(errorOf(reply));
        emit otpQrReady(reply["size"].toInt(), reply["cells"].toString());
    });
}

void Vault::duplicate(const QString &id)
{
    perform({{"cmd", "duplicate"}, {"id", id}}, tr("Копия создана"));
}

void Vault::renameTag(const QString &from, const QString &to)
{
    if (scope_ == "tag" && scopeValue_ == from)
        setScope("tag", to.trimmed(), "#" + to.trimmed());
    if (tagFilter_.contains(from))
        toggleTag(from);
    change({{"cmd", "rename_tag"}, {"from", from}, {"to", to.trimmed()}});
}

void Vault::removeTag(const QString &tag)
{
    if (scope_ == "tag" && scopeValue_ == tag)
        setScope("all", {}, tr("Все записи"));
    if (tagFilter_.contains(tag))
        toggleTag(tag);
    change({{"cmd", "delete_tag"}, {"tag", tag}});
}

void Vault::saveAttachment(const QString &name, const QUrl &file)
{
    const QString path = file.toLocalFile();
    daemon_.call({{"cmd", "attachment_get"}, {"id", openId_}, {"name", name}},
                 [this, path](const QJsonObject &reply) {
                     if (reply["kind"] != "attachment")
                         return say(errorOf(reply));
                     QFile out(path);
                     const QByteArray data = QByteArray::fromBase64(reply["data"].toString().toLatin1());
                     if (!out.open(QIODevice::WriteOnly) || out.write(data) != data.size())
                         return say(tr("Не удалось записать %1: %2").arg(path, out.errorString()));
                     say(tr("Сохранено в %1").arg(path));
                 });
}

void Vault::addAttachment(const QUrl &file)
{
    QFile in(file.toLocalFile());
    if (!in.open(QIODevice::ReadOnly))
        return say(tr("Не удалось прочитать %1: %2").arg(in.fileName(), in.errorString()));
    const QString data = QString::fromLatin1(in.readAll().toBase64());
    daemon_.call({{"cmd", "attachment_add"}, {"id", openId_},
                  {"name", QFileInfo(in.fileName()).fileName()}, {"data", data}},
                 [this](const QJsonObject &reply) {
                     const QString error = errorOf(reply);
                     say(error.isEmpty() ? tr("Вложение добавлено") : error);
                     loadEntry();
                 });
}

void Vault::removeAttachment(const QString &name)
{
    daemon_.call({{"cmd", "attachment_remove"}, {"id", openId_}, {"name", name}},
                 [this](const QJsonObject &reply) {
                     const QString error = errorOf(reply);
                     if (!error.isEmpty())
                         say(error);
                     loadEntry();
                 });
}

void Vault::restoreHistory(int index)
{
    daemon_.call({{"cmd", "restore_history"}, {"id", openId_}, {"index", index}},
                 [this](const QJsonObject &reply) {
                     const QString error = errorOf(reply);
                     say(error.isEmpty() ? tr("Версия восстановлена") : error);
                     loadEntry();
                 });
}

void Vault::loadWaiters()
{
    daemon_.call({{"cmd", "unlock_waiters"}}, [this](const QJsonObject &reply) {
        QStringList reasons;
        for (const QJsonValue &reason : reply["reasons"].toArray())
            reasons.append(reason.toString());
        if (reasons == waiters_)
            return;
        waiters_ = reasons;
        emit waitersChanged();
    });
}

QStringList Vault::profilesIn(const QString &dir)
{
    static const QRegularExpression valid("^[A-Za-z0-9_-]{1,32}$");
    QStringList names;
    for (const QString &file : QDir(dir).entryList({"*.toml"}, QDir::Files, QDir::Name)) {
        const QString name = file.chopped(5);
        if (name != "default" && valid.match(name).hasMatch())
            names.append(name);
    }
    return names;
}

QStringList Vault::profiles() const
{
    return QStringList{"default"}
        + profilesIn(QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation)
                     + "/keywarden/profiles");
}

void Vault::switchProfile(const QString &name)
{
    if (name == profile_)
        return;
    profile_ = name;
    // данные прежней базы в окне не должны пережить переключение
    locked_ = true;
    openId_.clear();
    entry_.clear();
    entries_.reset({});
    emit entryChanged();
    // отчёт о паролях прежней базы к новой не относится; без него проверка запустится сама
    health_.clear();
    emit healthChanged();
    daemon_.open(profile_);
    // оборванные запросы к прежней базе оставили «служба отключилась»: к новой это не относится
    message_.clear();
    emit changed();
}

void Vault::changeKey(const QString &current, const QString &next, const QUrl &newKeyfile,
                      const QString &yubikey)
{
    QJsonObject was{{"password", current}};
    if (!keyfile_.isEmpty())
        was["keyfile"] = keyfile_;
    if (!yubikey_.isEmpty())
        was["yubikey"] = yubikey_;
    QJsonObject now;
    if (!next.isEmpty())
        now["password"] = next;
    if (!newKeyfile.isEmpty())
        now["keyfile"] = newKeyfile.toLocalFile();
    if (!yubikey.trimmed().isEmpty())
        now["yubikey"] = yubikey.trimmed();
    else if (!yubikey_.isEmpty())
        now["yubikey"] = yubikey_;
    perform({{"cmd", "change_key"}, {"current", was}, {"new", now}}, tr("Ключ базы изменён"));
}

void Vault::generateKeyfile(const QUrl &file)
{
    perform({{"cmd", "generate_keyfile"}, {"path", file.toLocalFile()}},
            tr("Файл-ключ создан. Сохраните его копию: без него базу не открыть"));
}

void Vault::copyOtpUri()
{
    daemon_.call({{"cmd", "otp_uri"}, {"id", openId_}}, [this](const QJsonObject &reply) {
        if (reply["kind"] != "otp_uri")
            return say(errorOf(reply));
        copyText(reply["uri"].toString(), false);
    });
}

void Vault::lookup(const QString &query)
{
    const QString open = openId_;
    daemon_.call({{"cmd", "search"}, {"query", query}, {"limit", 20}},
                 [this, open](const QJsonObject &reply) {
                     QVariantList found;
                     for (const QJsonValue &value : reply["entries"].toArray()) {
                         const QJsonObject entry = value.toObject();
                         // саму открытую запись получателем не предлагаем
                         if (entry["id"].toString() != open)
                             found.append(QVariantMap{{"id", entry["id"].toString()},
                                                      {"title", entry["title"].toString()},
                                                      {"username", entry["username"].toString()}});
                     }
                     emit lookedUp(found);
                 });
}

void Vault::moveOtp(const QString &toId)
{
    daemon_.call({{"cmd", "otp_move"}, {"from", openId_}, {"to", toId}, {"delete_source", false}},
                 [this](const QJsonObject &reply) {
                     const QString error = errorOf(reply);
                     say(error.isEmpty() ? tr("2FA перенесена") : error);
                     loadEntry();
                 });
}

void Vault::exportTwoFas(const QUrl &file)
{
    perform({{"cmd", "export_two_fas"}, {"path", file.toLocalFile()}},
            tr("Экспорт готов. В файле секреты 2FA открытым текстом: удалите его после переноса"));
}

void Vault::openWallet()
{
    // кошелёк: эта же программа в другом режиме
    if (!QProcess::startDetached(QCoreApplication::applicationFilePath(), {"--wallet"}))
        say(tr("Окно кошелька не открылось"));
}

void Vault::setPin(const QString &pin, const QString &password)
{
    if (pin.isEmpty())
        return perform({{"cmd", "set_pin"}}, tr("PIN убран"));
    perform({{"cmd", "set_pin"}, {"pin", pin}, {"key", QJsonObject{{"password", password}}}},
            tr("PIN задан"));
}

QVariantList Vault::languages() const
{
    QVariantList list{QVariantMap{{"code", ""}, {"name", tr("Как в системе")}}};
    for (const auto &[code, name] : interfaceLanguages())
        list.append(QVariantMap{{"code", code}, {"name", name}});
    return list;
}

QString Vault::language() const
{
    QFile saved(QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation)
                + "/keywarden/language");
    return saved.open(QIODevice::ReadOnly) ? QString::fromUtf8(saved.readAll()).trimmed() : QString();
}

void Vault::setLanguage(const QString &code)
{
    say(saveInterfaceLanguage(code) ? tr("Язык сменится после перезапуска окна")
                                    : tr("Не удалось сохранить выбор языка"));
    emit settingsChanged();
}

void Vault::loadSync()
{
    daemon_.call({{"cmd", "sync_journal"}}, [this](const QJsonObject &reply) {
        if (reply["kind"] == "error")
            return;
        remote_ = reply["remote"].toObject().toVariantMap();
        sync_ = reply.toVariantMap();
        emit settingsChanged();
    });
}

void Vault::allowPortal(bool allow)
{
    portals_ = qMax(0, portals_ + (allow ? 1 : -1));
#ifdef Q_OS_LINUX
    prctl(PR_SET_DUMPABLE, portals_ > 0 ? 1 : 0, 0, 0, 0);
#endif
}

void Vault::loadSshOutside()
{
    daemon_.call({{"cmd", "ssh_local_keys"}}, [this](const QJsonObject &reply) {
        sshKeys_ = reply["keys"].toArray().toVariantList();
        emit settingsChanged();
    });
    daemon_.call({{"cmd", "ssh_config_hosts"}}, [this](const QJsonObject &reply) {
        sshConfigHosts_ = reply["hosts"].toArray().toVariantList();
        emit settingsChanged();
    });
}

QVariantMap Vault::sshOutside() const
{
    QStringList names;
    int keys = 0, hosts = 0;
    for (const QVariant &key : sshKeys_)
        if (!key.toMap()["in_vault"].toBool()) {
            ++keys;
            names.append(key.toMap()["path"].toString());
        }
    for (const QVariant &host : sshConfigHosts_)
        if (!host.toMap()["in_vault"].toBool()) {
            ++hosts;
            names.append(host.toMap()["alias"].toString());
        }
    names.sort();
    return {{"keys", keys}, {"hosts", hosts}, {"names", names.join("\n")}};
}

void Vault::setCapture(bool hidden)
{
    daemon_.call({{"cmd", "capture"}, {"app", "keywarden"}, {"set", hidden},
                  {"niri", qEnvironmentVariableIsSet("NIRI_SOCKET")}},
                 [this](const QJsonObject &reply) {
                     const QString error = errorOf(reply);
                     if (error.isEmpty())
                         capture_ = reply.toVariantMap();
                     emit settingsChanged();
                     say(error.isEmpty() ? tr("Настройки сохранены") : error);
                 });
}

void Vault::setSshSetup(bool enabled)
{
    daemon_.call({{"cmd", "ssh_setup"}, {"set", enabled}}, [this, enabled](const QJsonObject &reply) {
        const QString error = errorOf(reply);
        if (error.isEmpty())
            sshSetup_ = reply.toVariantMap();
        emit settingsChanged();
        say(!error.isEmpty() ? error
                : enabled ? tr("Агент прописан. Программы увидят его после перезахода в систему")
                          : tr("Агент убран из окружения программ"));
    });
}

void Vault::importSshConfig()
{
    daemon_.call({{"cmd", "ssh_import_config"}}, [this](const QJsonObject &reply) {
        if (reply["kind"] != "ssh_imported")
            return say(errorOf(reply));
        say(tr("Перенесено серверов: %1, пропущено: %2")
                .arg(reply["added"].toInt())
                .arg(reply["skipped"].toInt()));
        loadSettings();
    });
}

void Vault::revokeAccess(const QString &key)
{
    daemon_.call({{"cmd", "keyring_access"}, {"revoke", key}}, [this](const QJsonObject &reply) {
        if (reply["kind"] == "keyring_access")
            access_ = reply.toVariantMap();
        emit settingsChanged();
    });
}

void Vault::tuneKdf()
{
    perform({{"cmd", "tune_kdf"}}, tr("Стойкость шифрования подобрана под этот компьютер"));
}

void Vault::moveDatabase(const QUrl &folder)
{
    perform({{"cmd", "move_database"}, {"dir", folder.toLocalFile()}},
            tr("База перенесена. Старый файл лежит в резервных копиях"));
}

void Vault::mergeFile(const QUrl &file, const QString &password)
{
    QJsonObject request{{"cmd", "merge_file"}, {"path", file.toLocalFile()}};
    if (!password.isEmpty())
        request["key"] = QJsonObject{{"password", password}};
    callLong(request, [this](const QJsonObject &reply) {
        say(reply["kind"] == "merged" ? reply["summary"].toString() : errorOf(reply));
    });
}

void Vault::saveCopy(const QUrl &file, const QString &password)
{
    perform({{"cmd", "save_copy"}, {"path", file.toLocalFile()},
             {"key", QJsonObject{{"password", password}}}},
            tr("Копия сохранена"));
}

void Vault::checkLan()
{
    daemon_.call({{"cmd", "lan_check"}}, [this](const QJsonObject &) { loadSync(); });
}

void Vault::setAutostart(bool enabled)
{
    perform({{"cmd", "autostart"}, {"set", enabled}}, tr("Настройки сохранены"));
}

void Vault::migrateSshKeys(const QStringList &paths, bool remove)
{
    daemon_.call({{"cmd", "ssh_migrate"}, {"paths", QJsonArray::fromStringList(paths)},
                  {"delete", remove}},
                 [this](const QJsonObject &reply) {
                     if (reply["kind"] != "ssh_imported")
                         return say(errorOf(reply));
                     say(tr("Перенесено ключей: %1, пропущено: %2")
                             .arg(reply["added"].toInt())
                             .arg(reply["skipped"].toInt()));
                     loadSettings();
                 });
}

void Vault::decideSync(bool accept)
{
    perform({{"cmd", "sync_decide"}, {"accept", accept}},
            accept ? tr("Удаления приняты") : tr("Входящая версия отклонена"));
}

void Vault::revertSync(qulonglong id)
{
    perform({{"cmd", "sync_revert"}, {"id", qint64(id)}}, tr("Слияние отменено"));
}

void Vault::syncNow()
{
    callLong({{"cmd", "sync_now"}}, [this](const QJsonObject &reply) {
        say(reply["kind"] == "merged" ? reply["summary"].toString() : errorOf(reply));
        loadSync();
    });
}

void Vault::trustNetwork(bool on)
{
    perform({{"cmd", "lan_trust"}, {"on", on}}, tr("Настройки сохранены"));
}

void Vault::offerVault(bool on)
{
    perform({{"cmd", "lan_offer"}, {"on", on}},
            on ? tr("Код показан ниже: введите его на новом компьютере") : tr("Передача отменена"));
}

void Vault::receiveVault(const QString &code, const QUrl &folder)
{
    daemon_.call({{"cmd", "lan_receive"}, {"code", code.trimmed()}, {"dir", folder.toLocalFile()}},
                 [this](const QJsonObject &reply) {
                     if (reply["kind"] != "lan_received")
                         return say(errorOf(reply));
                     say(tr("База получена: %1").arg(reply["path"].toString()));
                     refresh();
                 });
}

void Vault::moveGroup(const QString &id, const QString &parentId)
{
    if (id != parentId)
        change({{"cmd", "move_group"}, {"id", id}, {"parent", parentId}});
}

void Vault::reorderGroup(const QString &id, const QString &targetId, bool after)
{
    if (id != targetId)
        change({{"cmd", "reorder_group"}, {"id", id}, {"target", targetId}, {"after", after}});
}

void Vault::excludeFromHealth(const QString &id, bool exclude)
{
    daemon_.call({{"cmd", "health_exclude"}, {"id", id}, {"exclude", exclude}},
                 [this](const QJsonObject &reply) {
                     const QString error = errorOf(reply);
                     if (!error.isEmpty())
                         return say(error);
                     checkHealth(false);
                 });
}

void Vault::fetchIcon(bool fetch)
{
    daemon_.call({{"cmd", fetch ? "fetch_favicon" : "clear_icon"}, {"id", openId_}},
                 [this, fetch](const QJsonObject &reply) {
                     const QString error = errorOf(reply);
                     say(!error.isEmpty() ? error : fetch ? tr("Значок сайта сохранён")
                                                          : tr("Значок убран"));
                 });
}

void Vault::detachOtp()
{
    daemon_.call({{"cmd", "otp_detach"}, {"id", openId_}}, [this](const QJsonObject &reply) {
        const QString error = errorOf(reply);
        say(error.isEmpty() ? tr("2FA вынесена в отдельную запись") : error);
        loadEntry();
    });
}

void Vault::setKeyring(bool enabled)
{
    perform({{"cmd", "secret_service"}, {"enable", enabled}},
            tr("Сохранено. Вступит в силу после перезапуска keywardend"));
}

void Vault::migrateKeyring()
{
    daemon_.call({{"cmd", "secrets_migrate"}}, [this](const QJsonObject &reply) {
        if (reply["kind"] != "secrets_migrated")
            return say(errorOf(reply));
        say(tr("Перенесено секретов: %1, пропущено: %2")
                .arg(reply["items"].toInt())
                .arg(reply["skipped"].toInt()));
    });
}

void Vault::setWebdav(const QString &url, const QString &user, const QString &password)
{
    QJsonObject request{{"cmd", "webdav_set"}, {"url", url.trimmed()}, {"user", user.trimmed()}};
    if (!password.isEmpty())
        request["password"] = password;
    sendWebdav(request);
}

void Vault::sendWebdav(const QJsonObject &request)
{
    const bool off = request["url"].toString().isEmpty();
    callLong(request, [this, request, off](const QJsonObject &reply) {
        // свой сертификат сервера: запрос ждёт, пока человек сверит отпечаток
        if (reply["kind"] == "webdav_certificate") {
            pendingWebdav_ = request;
            webdavCertificate_ = reply["fingerprint"].toString();
            emit webdavCertificateChanged();
            return;
        }
        pendingWebdav_ = {};
        webdavCertificate_.clear();
        emit webdavCertificateChanged();
        const QString error = errorOf(reply);
        say(!error.isEmpty() ? error : off ? tr("Сервер отключён") : tr("Сервер подключён: база синхронизируется с ним"));
        loadSync();
    });
}

void Vault::answerWebdavCertificate(bool trust)
{
    QJsonObject request = pendingWebdav_;
    const QString fingerprint = webdavCertificate_;
    pendingWebdav_ = {};
    webdavCertificate_.clear();
    emit webdavCertificateChanged();
    if (!trust || request.isEmpty())
        return;
    request["cert"] = fingerprint;
    sendWebdav(request);
}

void Vault::created(const QJsonObject &request, const QString &done)
{
    daemon_.call(request, [this, done](const QJsonObject &reply) {
        if (reply["kind"] != "created")
            return say(errorOf(reply));
        openId_ = reply["id"].toString();
        revealed_ = false;
        loadEntry();
        say(done);
    });
}

void Vault::generateSshKey(const QString &title, const QString &algorithm, bool confirm)
{
    QJsonObject request{{"cmd", "ssh_generate"}, {"title", title.trimmed()},
                        {"algorithm", algorithm}, {"confirm", confirm}};
    if (scope_ == "group")
        request["group"] = scopeValue_;
    created(request, tr("Ключ SSH создан"));
}

void Vault::importSshKey(const QString &title, const QUrl &file, const QString &passphrase,
                         bool confirm)
{
    QFile in(file.toLocalFile());
    // приватный ключ это килобайты; больше мегабайта в таком файле быть нечему
    if (!in.open(QIODevice::ReadOnly) || in.size() > (1 << 20))
        return say(tr("Не удалось прочитать %1: %2").arg(in.fileName(), in.errorString()));
    QJsonObject request{{"cmd", "ssh_import"},
                        {"title", title.trimmed()},
                        {"key", QString::fromLatin1(in.readAll().toBase64())},
                        {"file_name", QFileInfo(in.fileName()).fileName()},
                        {"confirm", confirm}};
    if (!passphrase.isEmpty())
        request["passphrase"] = passphrase;
    if (scope_ == "group")
        request["group"] = scopeValue_;
    created(request, tr("Ключ SSH добавлен в базу"));
}

void Vault::restoreBackup(const QString &name)
{
    perform({{"cmd", "restore_backup"}, {"name", name}}, tr("База восстановлена из копии"));
}

void Vault::exportCsv(const QUrl &file)
{
    perform({{"cmd", "export_csv"}, {"path", file.toLocalFile()}},
            tr("Экспорт готов. В файле пароли открытым текстом: удалите его после переноса"));
}

QString Vault::importFormat(const QString &fileName)
{
    const QString suffix = QFileInfo(fileName).suffix().toLower();
    if (suffix == "kdbx" || suffix == "kdb")
        return "keepass";
    if (suffix == "json")
        return "bitwarden";
    if (suffix == "2fas")
        return "two_fas";
    if (suffix == "1pux")
        return "one_password";
    if (suffix == "zip")
        return "proton_pass";
    return "csv";
}

void Vault::importFile(const QUrl &file, const QString &password)
{
    const QString path = file.toLocalFile();
    QJsonObject request{{"cmd", "import_file"}, {"path", path}, {"format", importFormat(path)}};
    if (!password.isEmpty())
        request["key"] = QJsonObject{{"password", password}};
    callLong(request, [this](const QJsonObject &reply) {
        const QString error = errorOf(reply);
        const int same = reply["report"]["skipped_duplicates"].toInt();
        if (!error.isEmpty())
            return say(error);
        say(same > 0 ? tr("Импорт завершён, уже бывших в базе пропущено: %1").arg(same) : tr("Импорт завершён"));
    });
}

void Vault::exportBitwarden(const QUrl &file)
{
    callLong({{"cmd", "export_bitwarden"}, {"path", file.toLocalFile()}}, [this](const QJsonObject &reply) {
        const QString error = errorOf(reply);
        if (!error.isEmpty())
            return say(error);
        const int lost = reply["report"]["review"].toArray().size();
        say(lost > 0 ? tr("Выгружено. Не перенесётся в %1 записях: вложения и особые поля").arg(lost)
                     : tr("Выгружено. В файле пароли открытым текстом: удалите его после переноса"));
    });
}

void Vault::addGroup(const QString &parentId, const QString &name)
{
    QJsonObject request{{"cmd", "add_group"}, {"name", name.trimmed()}};
    if (!parentId.isEmpty())
        request["parent"] = parentId;
    change(request);
}

void Vault::renameGroup(const QString &id, const QString &name)
{
    change({{"cmd", "rename_group"}, {"id", id}, {"name", name.trimmed()}});
}

void Vault::removeGroup(const QString &id)
{
    if (scope_ == "group" && scopeValue_ == id)
        setScope("all", {}, tr("Все записи"));
    change({{"cmd", "delete_group"}, {"id", id}});
}

void Vault::checkHealth(bool breaches)
{
    healthBusy_ = true;
    emit healthChanged();
    callLong({{"cmd", "health"}, {"breaches", breaches}}, [this](const QJsonObject &reply) {
        healthBusy_ = false;
        if (reply["kind"] == "health")
            health_ = reply["report"].toObject().toVariantMap();
        else
            say(errorOf(reply));
        emit healthChanged();
    });
}

void Vault::loadSettings()
{
    daemon_.call({{"cmd", "prefs"}}, [this](const QJsonObject &reply) {
        if (reply["kind"] != "prefs")
            return say(errorOf(reply));
        prefs_ = reply["prefs"].toObject();
        emit settingsChanged();
    });
    daemon_.call({{"cmd", "autostart"}}, [this](const QJsonObject &reply) {
        autostart_ = reply["enabled"].toBool();
        emit settingsChanged();
    });
    if (locked_)
        return;
    daemon_.call({{"cmd", "secret_service"}}, [this](const QJsonObject &reply) {
        if (reply["kind"] == "secret_service")
            keyring_ = reply.toVariantMap();
        emit settingsChanged();
    });
    loadSync();
    daemon_.call({{"cmd", "capture"}, {"app", "keywarden"}, {"niri", qEnvironmentVariableIsSet("NIRI_SOCKET")}},
                 [this](const QJsonObject &reply) {
                     if (reply["kind"] == "capture")
                         capture_ = reply.toVariantMap();
                     emit settingsChanged();
                 });
    daemon_.call({{"cmd", "ssh_setup"}}, [this](const QJsonObject &reply) {
        if (reply["kind"] == "ssh_setup")
            sshSetup_ = reply.toVariantMap();
        emit settingsChanged();
    });
    daemon_.call({{"cmd", "ssh_hosts"}}, [this](const QJsonObject &reply) {
        sshHosts_ = reply["hosts"].toArray().toVariantList();
        emit settingsChanged();
    });
    loadSshOutside();
    daemon_.call({{"cmd", "keyring_access"}}, [this](const QJsonObject &reply) {
        if (reply["kind"] == "keyring_access")
            access_ = reply.toVariantMap();
        emit settingsChanged();
    });

    daemon_.call({{"cmd", "backups"}}, [this](const QJsonObject &reply) {
        backups_ = reply["backups"].toArray().toVariantList();
        emit settingsChanged();
    });
    daemon_.call({{"cmd", "get_settings"}}, [this](const QJsonObject &reply) {
        if (reply["kind"] != "settings")
            return say(errorOf(reply));
        database_ = reply["settings"].toObject();
        emit settingsChanged();
    });
}

void Vault::setPref(const QString &key, const QVariant &value)
{
    QJsonObject next = prefs_;
    next[key] = QJsonValue::fromVariant(value);
    daemon_.call({{"cmd", "prefs"}, {"set", next}}, [this](const QJsonObject &reply) {
        // при отказе показываем то, что на самом деле действует
        if (reply["kind"] == "prefs")
            prefs_ = reply["prefs"].toObject();
        emit settingsChanged();
        say(reply["kind"] == "prefs" ? tr("Настройки сохранены") : errorOf(reply));
    });
}

void Vault::loadSshOptions(const QString &id)
{
    sshOptionsCall({{"cmd", "ssh_key_options"}, {"id", id}}, id);
}

void Vault::setSshOption(const QString &id, const QString &name, bool on)
{
    sshOptionsCall({{"cmd", "ssh_key_options"}, {"id", id}, {name, on}}, id);
}

void Vault::setSshHosts(const QString &id, const QString &hosts)
{
    sshOptionsCall({{"cmd", "ssh_key_options"}, {"id", id}, {"hosts", hosts}}, id);
}

void Vault::sshOptionsCall(const QJsonObject &request, const QString &id)
{
    daemon_.call(request, [this, id](const QJsonObject &reply) {
        if (reply["kind"] != "ssh_key_options") {
            say(errorOf(reply));
            return;
        }
        sshOptions_ = reply.toVariantMap();
        sshOptions_["id"] = id;
        emit sshOptionsChanged();
    });
}

void Vault::setDatabase(const QString &key, const QVariant &value)
{
    QJsonObject next = database_;
    next[key] = QJsonValue::fromVariant(value);
    daemon_.call({{"cmd", "set_settings"}, {"settings", next}}, [this, next](const QJsonObject &reply) {
        const QString error = errorOf(reply);
        if (error.isEmpty())
            database_ = next;
        emit settingsChanged();
        say(error.isEmpty() ? tr("Настройки сохранены") : error);
    });
}

void Vault::generate(const QVariantMap &options)
{
    daemon_.call({{"cmd", "generate"}, {"options", QJsonObject::fromVariantMap(options)}},
                 [this](const QJsonObject &reply) {
                     const QJsonObject made = reply["generated"].toObject();
                     if (reply["kind"] != "generated")
                         return say(errorOf(reply));
                     emit generated(made["value"].toString(), made["entropy_bits"].toDouble());
                 });
}

void Vault::copyText(const QString &value, bool remember)
{
    daemon_.call({{"cmd", "copy_text"}, {"value", value}, {"remember", remember}},
                 [this](const QJsonObject &reply) {
                     const QString error = errorOf(reply);
                     say(error.isEmpty() ? tr("Скопировано, буфер очистится сам") : error);
                 });
}

QString Vault::fieldLabel(const Template &fields, const QString &name)
{
    for (const QVariantMap &field : fields)
        if (field["name"] == name)
            return field["label"].toString();
    if (name == "UserName")
        return tr("Логин");
    if (name == "Password")
        return tr("Пароль");
    if (name == "URL")
        return tr("Адрес");
    if (name.startsWith("KP2A_URL"))
        return tr("Ещё адрес");
    return name;
}

QVariantMap Vault::describe(const QJsonObject &detail, const Template &templateFields)
{
    const QJsonObject summary = detail["summary"].toObject();
    const QString title = summary["title"].toString();
    QVariantList fields;
    for (const QJsonValue &value : detail["fields"].toArray()) {
        const QJsonObject field = value.toObject();
        const QString name = field["name"].toString();
        const bool hidden = field["value"].isNull();
        // скрытое показываем точками, пустое не показываем вовсе
        if (hiddenField(name) || (!hidden && field["value"].toString().isEmpty()))
            continue;
        QString copyAs = name;
        if (name == "Password")
            copyAs = "password";
        else if (name == "UserName")
            copyAs = "username";
        fields.append(QVariantMap{{"name", name},
                                  {"label", fieldLabel(templateFields, name)},
                                  {"value", field["value"].toString()},
                                  {"hidden", hidden},
                                  {"protected", field["protected"].toBool()},
                                  {"copyAs", copyAs}});
    }
    QStringList tags;
    for (const QJsonValue &tag : summary["tags"].toArray())
        tags.append(tag.toString());
    const Brands::Brand *brand =
        Brands::shared ? Brands::shared->forEntry(summary["kind"].toString(), title,
                                                  summary["url"].toString())
                       : nullptr;
    return {{"id", summary["id"].toString()},
            {"kind", summary["kind"].toString()},
            {"title", title},
            {"brand", brand ? brand->slug : QString()},
            {"brandInk", brand ? Brands::inkOnDark(brand->color) : QColor()},
            {"icon", summary["icon"].toString()},
            {"group", summary["group"].toString()},
            {"tags", tags},
            {"hasOtp", summary["has_otp"].toBool()},
            {"letter", EntryModel::letter(title)},
            {"tint", EntryModel::tint(title)},
            {"notes", detail["notes"].toString()},
            {"fields", fields},
            {"attachments", detail["attachments"].toArray().toVariantList()},
            {"history", detail["history"].toArray().toVariantList()},
            {"expires", detail["expires"].toString()},
            {"expired", summary["expired"].toBool()},
            {"url", summary["url"].toString()},
            {"created", detail["created"].toString()},
            {"modified", detail["modified"].toString()}};
}

QString Vault::windowsText(const QJsonArray &windows)
{
    QStringList lines;
    for (const QJsonValue &pair : windows) {
        const QString sequence = pair[1].toString();
        lines.append(sequence.isEmpty() ? pair[0].toString() : pair[0].toString() + " = " + sequence);
    }
    return lines.join("\n");
}

QJsonArray Vault::windowsFrom(const QString &text)
{
    QJsonArray windows;
    for (const QString &line : text.split('\n', Qt::SkipEmptyParts)) {
        // делим по последнему « = »: в заголовке окна знак равенства встречается, в начале последовательности нет
        const qsizetype at = line.lastIndexOf(" = ");
        const QString window = (at < 0 ? line : line.left(at)).trimmed();
        if (!window.isEmpty())
            windows.append(QJsonArray{window, at < 0 ? QString() : line.mid(at + 3).trimmed()});
    }
    return windows;
}

QVariantMap Vault::draft(const QJsonObject &detail, const Template &templateFields,
                         const QString &kind, const QString &groupId)
{
    const QJsonObject summary = detail["summary"].toObject();
    QHash<QString, QJsonObject> present;
    QStringList order;
    for (const QJsonValue &value : detail["fields"].toArray()) {
        const QJsonObject field = value.toObject();
        present.insert(field["name"].toString(), field);
        order.append(field["name"].toString());
    }
    QVariantList fields;
    QStringList existing;
    const auto add = [&](const QString &name, const QString &label, bool isProtected,
                         const QString &hint, bool custom) {
        if (present.contains(name))
            existing.append(name);
        fields.append(QVariantMap{{"name", name},
                                  {"label", label},
                                  {"value", present.value(name)["value"].toString()},
                                  {"protected", isProtected},
                                  {"hint", hint},
                                  {"custom", custom}});
    };
    QSet<QString> templated;
    for (const QVariantMap &field : templateFields) {
        const QString name = field["name"].toString();
        templated.insert(name);
        add(name, field["label"].toString(), field["protected"].toBool(),
            field["hint"].toString(), false);
    }
    for (const QString &name : order)
        if (!templated.contains(name) && !hiddenField(name))
            add(name, name, present[name]["protected"].toBool(), {}, true);
    QStringList tags;
    for (const QJsonValue &tag : summary["tags"].toArray())
        tags.append(tag.toString());
    return {{"id", summary["id"].toString()},
            {"kind", kind},
            {"title", summary["title"].toString()},
            {"group", groupId},
            {"tags", tags.join(", ")},
            {"notes", detail["notes"].toString()},
            {"expires", detail["expires"].toString()},
            // у новой записи автоввод включён, как у службы по умолчанию
            {"autotype", detail["autotype"].toObject().value("enabled").toBool(true)},
            {"sequence", detail["autotype"].toObject().value("sequence").toString()},
            {"autotypeWindows", windowsText(detail["autotype"].toObject().value("windows").toArray())},
            {"fields", fields},
            {"existing", existing}};
}

QJsonObject Vault::patch(const QVariantMap &draft)
{
    QJsonArray set{QJsonObject{{"name", "Title"}, {"value", draft["title"].toString().trimmed()}},
                   QJsonObject{{"name", "Notes"}, {"value", draft["notes"].toString()}}};
    QStringList gone = draft["existing"].toStringList();
    for (const QVariant &item : draft["fields"].toList()) {
        const QVariantMap field = item.toMap();
        const QString name = field["name"].toString().trimmed();
        const QString value = field["value"].toString();
        // пустое поле не храним: если оно было в записи, оно останется в списке на удаление
        if (name.isEmpty() || value.isEmpty())
            continue;
        gone.removeAll(name);
        QJsonObject one{{"name", name}, {"value", value}};
        // у полей шаблона защиту определяет служба
        if (field["custom"].toBool())
            one["protected"] = field["protected"].toBool();
        set.append(one);
    }
    QJsonArray tags;
    // тег бывает из нескольких слов («Work Projects»): делим только по запятой и точке с запятой
    static const QRegularExpression separators("[,;]");
    for (QString tag : draft["tags"].toString().split(separators, Qt::SkipEmptyParts)) {
        tag = tag.trimmed();
        if (tag.startsWith('#'))
            tag = tag.mid(1).trimmed();
        if (!tag.isEmpty() && !tags.contains(tag))
            tags.append(tag);
    }
    const QString expires = draft["expires"].toString().trimmed();
    const QString sequence = draft["sequence"].toString().trimmed();
    const QJsonObject autotype{
        {"enabled", draft.value("autotype", true).toBool()},
        {"sequence", sequence.isEmpty() ? QJsonValue(QJsonValue::Null) : QJsonValue(sequence)},
        {"windows", windowsFrom(draft["autotypeWindows"].toString())}};
    return {{"kind", draft["kind"].toString()},
            {"autotype", autotype},
            // пустой срок уходит как null: служба снимает его
            {"expires", expires.isEmpty() ? QJsonValue(QJsonValue::Null) : QJsonValue(expires)},
            {"group", draft["group"].toString()},
            {"tags", tags},
            {"set", set},
            {"remove", QJsonArray::fromStringList(gone)}};
}
