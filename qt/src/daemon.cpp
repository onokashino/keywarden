#include "daemon.h"

#include <QJsonDocument>
#include <QStandardPaths>

namespace {
QByteArray line(const QJsonObject &message)
{
    return QJsonDocument(message).toJson(QJsonDocument::Compact) + '\n';
}
} // namespace

Daemon::Daemon(QObject *parent) : QObject(parent)
{
    connect(&requests_, &QLocalSocket::readyRead, this, &Daemon::readReplies);
    connect(&events_, &QLocalSocket::readyRead, this, &Daemon::readEvents);
    connect(&requests_, &QLocalSocket::connected, this, [this] {
        down_ = false;
        emit opened();
    });
    retry_.setSingleShot(true);
    retry_.setInterval(2000);
    connect(&retry_, &QTimer::timeout, this, [this] {
        if (!isOpen())
            open(profile_);
    });
    connect(&events_, &QLocalSocket::connected, this,
            [this] { events_.write(line({{"cmd", "subscribe"}})); });
    connect(&requests_, &QLocalSocket::disconnected, this, [this] {
        // ответов на отправленные запросы уже не будет
        const QJsonObject lost{{"kind", "error"}, {"message", tr("служба Keywarden отключилась")}};
        while (!waiting_.isEmpty())
            waiting_.dequeue()(lost);
        this->lost(lost["message"].toString());
    });
    connect(&requests_, &QLocalSocket::errorOccurred, this, [this] {
        if (requests_.state() == QLocalSocket::UnconnectedState)
            lost(requests_.errorString());
    });
}

void Daemon::lost(const QString &reason)
{
    retry_.start();
    if (down_)
        return;
    down_ = true;
    emit closed(reason);
}

Daemon::~Daemon()
{
    // сокеты закрываются при уничтожении и сообщают об этом уже разобранному объекту
    requests_.disconnect(this);
    events_.disconnect(this);
}

QString Daemon::socketPath(const QString &profile)
{
    const QString base =
        QStandardPaths::writableLocation(QStandardPaths::RuntimeLocation) + "/keywarden";
    const bool named = !profile.isEmpty() && profile != "default";
    return (named ? base + "/profiles/" + profile : base) + "/daemon.sock";
}

void Daemon::open(const QString &profile)
{
    profile_ = profile;
    requests_.abort();
    events_.abort();
    requests_.connectToServer(socketPath(profile));
    events_.connectToServer(socketPath(profile));
}

bool Daemon::isOpen() const
{
    return requests_.state() == QLocalSocket::ConnectedState;
}

void Daemon::call(const QJsonObject &request, Reply reply)
{
    if (!isOpen()) {
        reply({{"kind", "error"}, {"message", tr("служба Keywarden не запущена")}});
        return;
    }
    waiting_.enqueue(std::move(reply));
    requests_.write(line(request));
}

void Daemon::callSecret(const QJsonObject &request, Reply reply)
{
    if (!isOpen())
        return call(request, std::move(reply));
    waiting_.enqueue(std::move(reply));
    QByteArray text = line(request);
    requests_.write(text);
    requests_.flush();
    // своя копия строки с паролем не должна лежать в памяти до следующего выделения
    text.fill('\0');
}

void Daemon::readReplies()
{
    // служба отвечает по порядку, поэтому ответ принадлежит самому старому запросу
    while (requests_.canReadLine() && !waiting_.isEmpty())
        waiting_.dequeue()(QJsonDocument::fromJson(requests_.readLine()).object());
}

void Daemon::readEvents()
{
    while (events_.canReadLine()) {
        const QJsonObject message = QJsonDocument::fromJson(events_.readLine()).object();
        if (message["kind"] == "event")
            emit event(message["event"].toString());
    }
}
