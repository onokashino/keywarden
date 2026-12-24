#pragma once
#include <QJsonObject>
#include <QLocalSocket>
#include <QQueue>
#include <QTimer>
#include <functional>

/// Соединение со службой keywardend: строка JSON на запрос, строка JSON на ответ.
class Daemon : public QObject {
    Q_OBJECT
public:
    using Reply = std::function<void(const QJsonObject &)>;

    explicit Daemon(QObject *parent = nullptr);
    ~Daemon() override;
    /// Сокет службы базы `profile`; пусто или "default": основная база.
    static QString socketPath(const QString &profile);
    /// Подключиться к службе базы; прежнее соединение закрывается.
    void open(const QString &profile);
    bool isOpen() const;
    void call(const QJsonObject &request, Reply reply);
    /// То же для запроса с паролем: строка запроса затирается сразу после отправки.
    void callSecret(const QJsonObject &request, Reply reply);

signals:
    void opened();
    void closed(const QString &reason);
    /// событие службы: locked, unlocked, changed и другие
    void event(const QString &name);

private:
    void readReplies();
    void readEvents();
    // соединения нет: сказать об этом один раз и пробовать снова, пока служба не появится
    void lost(const QString &reason);

    QLocalSocket requests_;
    // подписка занимает соединение целиком, поэтому события идут по отдельному
    QLocalSocket events_;
    QQueue<Reply> waiting_;
    QString profile_;
    // служба перезапускается при обновлении: окно подключается снова само
    QTimer retry_;
    bool down_ = false;
};
