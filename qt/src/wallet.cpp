#include "wallet.h"

#include "brands.h"

#include <QCoreApplication>
#include <QFile>
#include <QFileInfo>
#include <QJsonArray>
#include <QJSEngine>
#include <QJsonDocument>
#include <QQmlEngine>
#include <QSaveFile>

namespace {
/// Служба лежит рядом с окном; в разработке путь задаёт KEYWARDEN_WALLETD.
QString servicePath()
{
    const QString fromEnv = qEnvironmentVariable("KEYWARDEN_WALLETD");
    if (!fromEnv.isEmpty())
        return fromEnv;
    // рядом с программой, а у сборки со своим Qt программа лежит в подпапке: тогда на уровень выше
    const QString dir = QCoreApplication::applicationDirPath();
    for (const QString &path : {dir + "/keywarden-walletd", dir + "/../keywarden-walletd"})
        if (QFileInfo::exists(path))
            return path;
    return QStringLiteral("keywarden-walletd");
}
} // namespace

Wallet::Wallet(QObject *parent) : QObject(parent)
{
    process_.setProcessChannelMode(QProcess::ForwardedErrorChannel);
    connect(&process_, &QProcess::readyReadStandardOutput, this, &Wallet::readOutput);
    connect(&process_, &QProcess::errorOccurred, this, [this](QProcess::ProcessError error) {
        if (error == QProcess::FailedToStart) {
            failure_ = tr("Служба кошелька не запустилась: %1").arg(process_.errorString());
            // окно в ответ на изменение снова шлёт запросы: без этого запуск повторялся бы без конца
            missing_ = true;
            waiting_.clear();
        }
        emit changed();
    });
    connect(&process_, &QProcess::finished, this, [this] {
        // служба упала посреди работы: ответы на незавершённые запросы уже не придут
        waiting_.clear();
        // новая служба кошелька открытого кошелька не знает: следующая загрузка откроет его заново
        opened_.clear();
        if (failure_.isEmpty())
            failure_ = tr("Служба кошелька остановилась");
        const QString state = sending_["state"].toString();
        if (state == "busy" || state == "preparing" || state == "auth") {
            ++sendSerial_;
            sending_["state"] = "failed";
            sending_["error"] = failure_;
            emit sendingChanged();
        }
        emit changed();
    });
}

Wallet::~Wallet()
{
    // уничтожаемый объект сигналы службы уже не обработает
    process_.disconnect(this);
    // служба завершается по концу своего ввода
    process_.closeWriteChannel();
    if (!process_.waitForFinished(1500))
        process_.kill();
}

void Wallet::start()
{
    if (process_.state() != QProcess::NotRunning || missing_)
        return;
    failure_.clear();
    pending_.clear();
    process_.start(servicePath(), QStringList());
}

void Wallet::call(QJsonObject request, Reply reply)
{
    start();
    if (missing_)
        return;
    const int id = nextId_++;
    request["id"] = id;
    waiting_.insert(id, std::move(reply));
    QByteArray line = QJsonDocument(request).toJson(QJsonDocument::Compact) + '\n';
    process_.write(line);
    // в запросе может быть PIN или пароль: свою копию строки затираем
    line.fill('\0');
}

void Wallet::readOutput()
{
    pending_ += process_.readAllStandardOutput();
    for (qsizetype end; (end = pending_.indexOf('\n')) >= 0;) {
        const QJsonObject message = QJsonDocument::fromJson(pending_.left(end)).object();
        pending_.remove(0, end + 1);
        if (message.contains("event")) {
            const QString event = message["event"].toString();
            if (event == "network") {
                applyNetwork(message);
            } else if (event == "state") {
                // настройка поменяла состав сетей или режим: служба открыла кошелёк заново
                applyState(message);
            } else if (event == "send") {
                // шаг перевода: что служба делает прямо сейчас
                if (message["coin"].toString() == sending_["coin"].toString()) {
                    sending_["stage"] = message["stage"].toString();
                    emit sendingChanged();
                }
            } else if (event == "tor") {
                tor_ = message.toVariantMap();
                emit changed();
            }
            continue;
        }
        if (const Reply reply = waiting_.take(message["id"].toInt()))
            reply(message);
    }
}

void Wallet::applyState(const QJsonObject &state)
{
    tor_ = state["tor"].toObject().toVariantMap();
    testnet_ = state["testnet"].toBool();
    fiat_ = state["hide_balances"].toBool() ? QString() : state["fiat"].toString();
    showEmpty_ = state["show_empty"].toBool();
    setCoins(state["coins"].toArray());
    emit changed();
}

void Wallet::setCoins(const QJsonArray &coins)
{
    QVariantList next;
    for (const QJsonValue &value : coins) {
        QVariantMap coin = value.toObject().toVariantMap();
        // известное о сети переживает повторный ответ о составе сетей
        for (const QVariant &old : std::as_const(networks_))
            if (old.toMap()["id"] == coin["id"])
                coin = old.toMap();
        if (!coin.contains("state"))
            coin["state"] = "waiting";
        const Brands::Brand *brand =
            Brands::shared ? Brands::shared->find(coin["name"].toString(), {}) : nullptr;
        coin["brand"] = brand ? brand->slug : QString();
        coin["brandInk"] = brand ? Brands::inkOnDark(brand->color) : QColor(Qt::white);
        next.append(coin);
    }
    networks_ = next;
    emit networksChanged();
}

void Wallet::applyNetwork(const QJsonObject &event)
{
    if (event["wallet"].toString() != walletId_)
        return;
    for (QVariant &item : networks_) {
        QVariantMap network = item.toMap();
        if (network["id"].toString() != event["coin"].toString())
            continue;
        // обновление баланса не стирает прежнюю сумму, пока не пришла новая
        if (event.contains("state") && event["state"].toString() != "loading")
            network.remove("error");
        // после нового обхода операции могли измениться: окно спросит их заново
        if (event["state"].toString() == "ready") {
            network.remove("activity");
            network.remove("activity_state");
        }
        for (auto field = event.begin(); field != event.end(); ++field)
            if (field.key() != "event" && field.key() != "coin" && field.key() != "wallet")
                network[field.key()] = field.value().toVariant();
        item = network;
        emit networksChanged();
        return;
    }
}

void Wallet::load(bool rescan)
{
    call({{"cmd", "wallets"}}, [this, rescan](const QJsonObject &reply) {
        wallets_ = reply["ok"]["wallets"].toArray().toVariantList();
        if (reply.contains("error"))
            failure_ = reply["error"].toString();
        else
            failure_.clear();
        emit changed();
        // открытый кошелёк пропал из списка (база заблокирована, запись удалена)
        bool still = false;
        for (const QVariant &wallet : std::as_const(wallets_))
            still = still || wallet.toMap()["id"].toString() == walletId_;
        if (!still && !wallets_.isEmpty())
            open(wallets_.first().toMap()["id"].toString());
        else if (still && opened_ != walletId_)
            open(walletId_);
        else if (still && rescan)
            refresh();
    });
}

void Wallet::open(const QString &id)
{
    walletId_ = id;
    opened_ = id;
    // балансы прежнего кошелька новому не принадлежат
    QVariantList cleared;
    for (const QVariant &item : std::as_const(networks_)) {
        const QVariantMap old = item.toMap();
        cleared.append(QVariantMap{{"id", old["id"]}, {"name", old["name"]}, {"symbol", old["symbol"]},
                                   {"brand", old["brand"]}, {"brandInk", old["brandInk"]},
                                   {"state", "waiting"}});
    }
    networks_ = cleared;
    emit networksChanged();
    emit changed();
    call({{"cmd", "open"}, {"wallet", id}}, [this](const QJsonObject &reply) {
        if (reply.contains("ok"))
            applyState(reply["ok"].toObject());
    });
}

void Wallet::refresh(const QString &coin)
{
    QJsonObject request{{"cmd", "refresh"}};
    if (!coin.isEmpty())
        request["coin"] = coin;
    call(request, [](const QJsonObject &) {});
}

void Wallet::ask(const QVariantMap &request, const QJSValue &callback)
{
    call(QJsonObject::fromVariantMap(request), [this, callback](const QJsonObject &reply) mutable {
        QJSEngine *engine = qjsEngine(this);
        if (!engine || !callback.isCallable())
            return;
        QVariantMap result = reply["ok"].toObject().toVariantMap();
        if (reply.contains("error"))
            result = {{"error", reply["error"].toString()}};
        callback.call({engine->toScriptValue(result)});
    });
}

void Wallet::restart()
{
    QProcess::startDetached(QCoreApplication::applicationFilePath(), QCoreApplication::arguments().mid(1));
    QCoreApplication::quit();
}

void Wallet::act(const QJsonObject &request)
{
    call(request, [this](const QJsonObject &reply) {
        if (reply.contains("error"))
            emit problem(reply["error"].toString());
    });
}

void Wallet::setScript(const QString &coin, const QString &script)
{
    act({{"cmd", "set_script"}, {"coin", coin}, {"script", script}});
}

void Wallet::shiftAccount(const QString &coin, int by)
{
    act({{"cmd", "set_account"}, {"coin", coin}, {"by", by}});
}

void Wallet::addAddress(const QString &coin)
{
    act({{"cmd", "add_address"}, {"coin", coin}});
}

void Wallet::applySettings(const QJsonObject &request)
{
    call(request, [this](const QJsonObject &reply) {
        if (reply.contains("error"))
            return emit problem(reply["error"].toString());
        settings_ = reply["ok"].toObject().toVariantMap();
        emit settingsChanged();
    });
}

void Wallet::loadSettings()
{
    applySettings({{"cmd", "settings"}});
}

void Wallet::setSetting(const QString &key, const QVariant &value)
{
    applySettings({{"cmd", "set_setting"}, {"key", key}, {"value", QJsonValue::fromVariant(value)}});
}

void Wallet::showNetwork(const QString &coin, bool on)
{
    applySettings({{"cmd", "show_network"}, {"coin", coin}, {"on", on}});
}

void Wallet::setServer(const QString &coin, const QString &url, bool history)
{
    applySettings({{"cmd", "set_server"}, {"coin", coin}, {"url", url}, {"history", history}});
}

void Wallet::pingServers(const QString &coin)
{
    call({{"cmd", "ping_servers"}, {"coin", coin}}, [this, coin](const QJsonObject &reply) {
        if (reply.contains("error"))
            emit problem(reply["error"].toString());
        emit serversPinged(coin, reply["ok"]["servers"].toArray().toVariantList());
    });
}

void Wallet::newIdentity()
{
    call({{"cmd", "new_identity"}}, [this](const QJsonObject &) {
        emit done(tr("Все следующие запросы пойдут новыми цепочками"));
    });
}

void Wallet::unfreezeAll()
{
    applySettings({{"cmd", "unfreeze_all"}});
}

void Wallet::renameWallet(const QString &title)
{
    call({{"cmd", "rename_wallet"}, {"title", title}}, [this](const QJsonObject &reply) {
        if (reply.contains("error"))
            return emit problem(reply["error"].toString());
        emit done(tr("Кошелёк переименован"));
        load();
    });
}

void Wallet::deleteWallet()
{
    call({{"cmd", "delete_wallet"}}, [this](const QJsonObject &reply) {
        if (reply.contains("error"))
            return emit problem(reply["error"].toString());
        emit done(tr("Кошелёк удалён: запись лежит в корзине хранилища"));
        // открытого кошелька больше нет: список придёт без него, откроется первый из оставшихся
        walletId_.clear();
        opened_.clear();
        networks_.clear();
        emit networksChanged();
        load();
    });
}

void Wallet::setKeywardenPrefs(const QVariantMap &prefs)
{
    QJsonObject request = QJsonObject::fromVariantMap(prefs);
    request["cmd"] = "set_keywarden_prefs";
    applySettings(request);
}

void Wallet::requestSeed(const QString &secret, bool byPin)
{
    QJsonObject request{{"cmd", "seed"}, {"by_pin", byPin}};
    if (!secret.isEmpty())
        request["secret"] = secret;
    call(request, [this](const QJsonObject &reply) {
        if (reply.contains("error"))
            return emit seedReady({{"error", reply["error"].toString()}});
        emit seedReady(reply["ok"].toObject().toVariantMap());
    });
}

void Wallet::copySeed()
{
    call({{"cmd", "copy_seed"}}, [this](const QJsonObject &reply) {
        if (reply.contains("error"))
            return emit problem(reply["error"].toString());
        emit done(tr("Скопировано, буфер очистится сам"));
    });
}

void Wallet::generate(int words)
{
    call({{"cmd", "generate"}, {"words", words}}, [this](const QJsonObject &reply) {
        if (reply.contains("error"))
            return emit createFailed(reply["error"].toString());
        emit generated(reply["ok"]["phrase"].toString());
    });
}

void Wallet::forgetGenerated()
{
    call({{"cmd", "forget_generated"}}, [](const QJsonObject &) {});
}

void Wallet::checkSeed(const QString &text)
{
    call({{"cmd", "check_seed"}, {"text", text}}, [this, text](const QJsonObject &reply) {
        emit seedChecked(text, reply["ok"].toObject().toVariantMap());
    });
}

void Wallet::createWallet(const QVariantMap &draft)
{
    QJsonObject request = QJsonObject::fromVariantMap(draft);
    request["cmd"] = "create_wallet";
    call(request, [this](const QJsonObject &reply) {
        if (reply.contains("error"))
            return emit createFailed(reply["error"].toString());
        // новая запись появится в списке: открываем её, как только он придёт
        walletId_ = reply["ok"]["id"].toString();
        emit created();
        load();
    });
}

void Wallet::replaceSend(bool cancel)
{
    sending_["state"] = "busy";
    sending_.remove("error");
    emit sendingChanged();
    call({{"cmd", "send_replace"}, {"coin", sending_["coin"].toString()}, {"cancel", cancel}},
         [this, serial = sendSerial_](const QJsonObject &reply) { finishSend(reply, serial); });
}

void Wallet::replaceStuck(const QString &coin, const QString &txid, bool cancel)
{
    ++sendSerial_;
    sending_ = {{"coin", coin}, {"state", "busy"}, {"bare", "replace"}};
    emit sendingChanged();
    call({{"cmd", "send_replace"}, {"coin", coin}, {"txid", txid}, {"cancel", cancel}},
         [this, serial = sendSerial_](const QJsonObject &reply) { finishSend(reply, serial); });
}

void Wallet::speedUpIncoming(const QString &coin, const QString &txid)
{
    ++sendSerial_;
    sending_ = {{"coin", coin}, {"state", "busy"}, {"bare", "child"}};
    emit sendingChanged();
    call({{"cmd", "send_replace"}, {"coin", coin}, {"txid", txid}, {"child", true}},
         [this, serial = sendSerial_](const QJsonObject &reply) { finishSend(reply, serial); });
}

void Wallet::contactCall(QJsonObject request)
{
    const QString coin = sending_["coin"].toString();
    request["coin"] = coin;
    call(request, [this, coin](const QJsonObject &reply) {
        if (reply.contains("error"))
            return emit problem(reply["error"].toString());
        if (sending_["coin"].toString() != coin)
            return;
        const QVariantMap found = reply["ok"].toObject().toVariantMap();
        for (auto field = found.begin(); field != found.end(); ++field)
            sending_[field.key()] = field.value();
        emit sendingChanged();
    });
}

void Wallet::checkContact(const QString &address)
{
    contactCall({{"cmd", "contacts"}, {"address", address}});
}

void Wallet::saveContact(const QString &name, const QString &address)
{
    contactCall({{"cmd", "save_contact"}, {"name", name}, {"address", address}});
}

void Wallet::forgetContact(const QString &name, const QString &address)
{
    contactCall({{"cmd", "forget_contact"}, {"name", name}, {"address", address}});
}

void Wallet::loadApprovals(const QString &coin, int index)
{
    if (approvals_["coin"].toString() != coin)
        approvals_ = {{"coin", coin}};
    approvals_["loading"] = true;
    approvals_.remove("error");
    emit approvalsChanged();
    call({{"cmd", "approvals"}, {"coin", coin}, {"index", index}}, [this, coin](const QJsonObject &reply) {
        if (approvals_["coin"].toString() != coin)
            return;
        if (reply.contains("error")) {
            approvals_["error"] = reply["error"].toString();
        } else {
            approvals_ = reply["ok"].toObject().toVariantMap();
            approvals_["coin"] = coin;
        }
        approvals_["loading"] = false;
        emit approvalsChanged();
    });
}

void Wallet::watchSpender(const QString &coin, const QString &address, bool on)
{
    call({{"cmd", "watch_spender"}, {"coin", coin}, {"address", address}, {"on", on}},
         [this, coin](const QJsonObject &reply) {
             if (reply.contains("error"))
                 return emit problem(reply["error"].toString());
             loadApprovals(coin, 0);
         });
}

void Wallet::revokeApproval(const QString &coin, int index, const QString &token, const QString &spender)
{
    ++sendSerial_;
    sending_ = {{"coin", coin}, {"state", "busy"}, {"bare", "revoke"}};
    emit sendingChanged();
    call({{"cmd", "revoke"}, {"coin", coin}, {"index", index}, {"token", token}, {"spender", spender}},
         [this, serial = sendSerial_](const QJsonObject &reply) { finishSend(reply, serial); });
}

void Wallet::loadStake(const QString &coin, int fromIndex, bool keep)
{
    if (!keep || staking_["coin"].toString() != coin)
        staking_ = {{"coin", coin}};
    staking_["loading"] = true;
    staking_.remove("error");
    emit stakingChanged();
    call({{"cmd", "stake_load"}, {"coin", coin}, {"from_index", fromIndex}}, [this, coin](const QJsonObject &reply) {
        if (staking_["coin"].toString() != coin)
            return;
        if (reply.contains("error")) {
            staking_["error"] = reply["error"].toString();
        } else {
            staking_ = reply["ok"].toObject().toVariantMap();
            staking_["coin"] = coin;
        }
        staking_["loading"] = false;
        emit stakingChanged();
    });
}

void Wallet::stakeAct(const QVariantMap &request)
{
    const QString coin = staking_["coin"].toString();
    ++sendSerial_;
    sending_ = {{"coin", coin}, {"state", "busy"}, {"bare", "stake"}};
    emit sendingChanged();
    QJsonObject line = QJsonObject::fromVariantMap(request);
    line["cmd"] = "stake_act";
    line["coin"] = coin;
    call(line, [this, serial = sendSerial_](const QJsonObject &reply) { finishSend(reply, serial); });
}

void Wallet::openSwap(const QString &coin, int fromIndex)
{
    ++quoteSerial_;
    swapping_ = {{"coin", coin}, {"state", "opening"}, {"preparing", true}};
    emit swappingChanged();
    // что на что меняется, служба знает без сети: форма рисуется сразу
    call({{"cmd", "swap_info"}, {"coin", coin}}, [this, coin](const QJsonObject &reply) {
        if (swapping_["coin"].toString() != coin)
            return;
        if (reply.contains("error")) {
            swapping_["state"] = "failed";
            swapping_["error"] = reply["error"].toString();
        } else {
            const QVariantMap ready = reply["ok"].toObject().toVariantMap();
            for (auto field = ready.begin(); field != ready.end(); ++field)
                swapping_[field.key()] = field.value();
            swapping_["state"] = "ready";
        }
        emit swappingChanged();
    });
    // адрес, остаток и монеты отправителя приходят следом
    call({{"cmd", "swap_open"}, {"coin", coin}, {"from_index", fromIndex}}, [this, coin](const QJsonObject &reply) {
        if (swapping_["coin"].toString() != coin)
            return;
        swapping_["preparing"] = false;
        if (reply.contains("error"))
            swapping_["prepareError"] = reply["error"].toString();
        emit swappingChanged();
    });
}

void Wallet::quoteSwap(const QVariantMap &form)
{
    const int serial = ++quoteSerial_;
    swapping_["asking"] = true;
    swapping_.remove("quote");
    swapping_.remove("quoteError");
    emit swappingChanged();
    QJsonObject line = QJsonObject::fromVariantMap(form);
    line["cmd"] = "swap_quote";
    line["coin"] = swapping_["coin"].toString();
    call(line, [this, serial](const QJsonObject &reply) {
        // пока шёл запрос, форму могли поправить: такая оценка не нужна
        if (serial != quoteSerial_)
            return;
        const QJsonObject ok = reply["ok"].toObject();
        swapping_["asking"] = false;
        if (ok.contains("own"))
            swapping_["own"] = ok["own"].toArray().toVariantList();
        if (ok.contains("get"))
            swapping_["quote"] = ok.toVariantMap();
        const QString error = reply.contains("error") ? reply["error"].toString() : ok["error"].toString();
        if (!error.isEmpty())
            swapping_["quoteError"] = error;
        emit swappingChanged();
    });
}

void Wallet::moreSwap(const QString &to)
{
    act({{"cmd", "swap_more"}, {"to", to}});
}

void Wallet::goSwap()
{
    const QString coin = swapping_["coin"].toString();
    // оценка уходит в обмен: вторая подпись по ней не нужна
    swapping_.remove("quote");
    emit swappingChanged();
    ++sendSerial_;
    sending_ = {{"coin", coin}, {"state", "busy"}, {"bare", "swap"}};
    emit sendingChanged();
    call({{"cmd", "swap_go"}, {"coin", coin}}, [this, serial = sendSerial_](const QJsonObject &reply) { finishSend(reply, serial); });
}

void Wallet::prepareSend(const QString &coin, int fromIndex)
{
    ++sendSerial_;
    sending_ = {{"coin", coin}, {"state", "preparing"}};
    emit sendingChanged();
    call({{"cmd", "send_prepare"}, {"coin", coin}, {"from_index", fromIndex}}, [this, coin](const QJsonObject &reply) {
        if (sending_["coin"].toString() != coin)
            return;
        if (reply.contains("error")) {
            sending_["state"] = "failed";
            sending_["error"] = reply["error"].toString();
        } else {
            const QVariantMap ready = reply["ok"].toObject().toVariantMap();
            for (auto field = ready.begin(); field != ready.end(); ++field)
                sending_[field.key()] = field.value();
            sending_["state"] = "edit";
        }
        emit sendingChanged();
    });
}

QJsonObject Wallet::draftRequest(const char *cmd, const QVariantMap &draft) const
{
    QJsonObject request = QJsonObject::fromVariantMap(draft);
    request["cmd"] = cmd;
    request["coin"] = sending_["coin"].toString();
    return request;
}

void Wallet::planSend(const QVariantMap &draft)
{
    const int serial = ++planSerial_;
    call(draftRequest("send_plan", draft), [this, serial](const QJsonObject &reply) {
        if (serial != planSerial_ || sending_["state"].toString() != "edit")
            return;
        sending_["plan"] = reply["ok"].toObject().toVariantMap();
        sending_["planError"] = reply["error"].toString();
        emit sendingChanged();
    });
}

void Wallet::finishSend(const QJsonObject &reply, int serial)
{
    // ответ на прежнюю операцию (человек уже начал другой перевод) в новую форму не попадает
    if (serial != sendSerial_)
        return;
    const QJsonObject ok = reply["ok"].toObject();
    sending_.remove("stage");
    if (reply.contains("error")) {
        // после отказа человек возвращается к полям: исправить и повторить; у операции
        // без формы полей нет, а отданный на подпись перевод ждёт подписанного дальше
        sending_["state"] = sending_.contains("bare") ? "failed" : sending_.contains("export") ? "export" : "edit";
        sending_["error"] = reply["error"].toString();
    } else if (ok.contains("export")) {
        sending_["state"] = "export";
        sending_["export"] = ok["export"].toString();
        sending_["qr"] = ok["qr"].toBool();
        sending_.remove("error");
    } else if (ok["need_auth"].toBool()) {
        // PIN или пароль не подошёл: шаг подтверждения остаётся, ошибка видна на нём
        sending_["state"] = "auth";
        sending_["pin"] = ok["pin"].toBool();
        if (ok.contains("error"))
            sending_["error"] = ok["error"].toString();
        else
            sending_.remove("error");
    } else {
        sending_["state"] = "done";
        sending_["txid"] = ok["txid"].toString();
        sending_.remove("error");
    }
    emit sendingChanged();
}

bool Wallet::savePsbt(const QUrl &file)
{
    // по BIP 174 файл PSBT двоичный: так его открывают Sparrow и Electrum
    const QByteArray raw = QByteArray::fromBase64(sending_["export"].toString().toLatin1());
    QSaveFile out(file.toLocalFile());
    if (raw.isEmpty() || !out.open(QIODevice::WriteOnly) || out.write(raw) != raw.size() || !out.commit()) {
        emit problem(tr("Файл не записан"));
        return false;
    }
    emit done(tr("PSBT сохранён: откройте его в кошельке, который подписывает"));
    return true;
}

QString Wallet::readSigned(const QUrl &file)
{
    QFile in(file.toLocalFile());
    if (!in.open(QIODevice::ReadOnly)) {
        emit problem(tr("Файл не прочитан"));
        return {};
    }
    const QByteArray raw = in.read(1 << 20);
    // двоичный PSBT начинается с «psbt» и 0xff; base64 и hex передаются как есть
    if (raw.startsWith(QByteArray("psbt\xff", 5)))
        return QString::fromLatin1(raw.toBase64());
    return QString::fromUtf8(raw).trimmed();
}

void Wallet::submitSigned(const QString &text)
{
    sending_["state"] = "busy";
    sending_.remove("error");
    emit sendingChanged();
    call({{"cmd", "send_signed"}, {"coin", sending_["coin"].toString()}, {"text", text}},
         [this, serial = sendSerial_](const QJsonObject &reply) { finishSend(reply, serial); });
}

void Wallet::submitSend(const QVariantMap &draft)
{
    sending_["state"] = "busy";
    sending_.remove("error");
    emit sendingChanged();
    call(draftRequest("send_submit", draft), [this, serial = sendSerial_](const QJsonObject &reply) { finishSend(reply, serial); });
}

void Wallet::authSend(const QString &secret)
{
    sending_.remove("error");
    sending_["stage"] = QString();
    emit sendingChanged();
    call({{"cmd", "send_auth"}, {"coin", sending_["coin"].toString()}, {"secret", secret}},
         [this, serial = sendSerial_](const QJsonObject &reply) { finishSend(reply, serial); });
}

void Wallet::toggleFrozen(const QString &id)
{
    call({{"cmd", "toggle_frozen"}, {"coin", sending_["coin"].toString()}, {"id", id}},
         [this](const QJsonObject &reply) {
             if (reply.contains("error"))
                 return emit problem(reply["error"].toString());
             const QVariantMap ready = reply["ok"].toObject().toVariantMap();
             for (auto field = ready.begin(); field != ready.end(); ++field)
                 sending_[field.key()] = field.value();
             emit sendingChanged();
         });
}

void Wallet::closeSend()
{
    ++sendSerial_;
    sending_.clear();
    ++planSerial_;
    emit sendingChanged();
}

void Wallet::requestActivity(const QString &coin, bool again)
{
    act({{"cmd", "activity"}, {"coin", coin}, {"again", again}});
}

void Wallet::addToken(const QString &coin, const QString &contract)
{
    act({{"cmd", "add_token"}, {"coin", coin}, {"contract", contract}});
}

void Wallet::removeToken(const QString &coin, const QString &contract)
{
    act({{"cmd", "remove_token"}, {"coin", coin}, {"contract", contract}});
}

void Wallet::setLabel(const QString &coin, const QString &address, const QString &label)
{
    act({{"cmd", "set_label"}, {"coin", coin}, {"address", address}, {"label", label}});
}

void Wallet::requestQr(const QString &text)
{
    call({{"cmd", "qr"}, {"text", text}}, [this, text](const QJsonObject &reply) {
        const QJsonObject ok = reply["ok"].toObject();
        emit qrReady(text, ok["size"].toInt(), ok["cells"].toString());
    });
}
