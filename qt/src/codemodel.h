#pragma once
#include <QAbstractListModel>
#include <QColor>
#include <QJsonArray>
#include <QJsonObject>

/// Коды 2FA всех записей для страницы кодов: карточки видны сразу, отсчёт идёт сам.
class CodeModel : public QAbstractListModel {
    Q_OBJECT
public:
    enum Role { Id = Qt::UserRole + 1, Kind, Title, Username, Code, Next, Remaining, Period,
                Letter, Tint, Brand, BrandInk };

    using QAbstractListModel::QAbstractListModel;
    int rowCount(const QModelIndex &parent = {}) const override;
    QVariant data(const QModelIndex &index, int role) const override;
    QHash<int, QByteArray> roleNames() const override;

    /// Записи с 2FA из ответа службы на поиск; коды у прежних записей сохраняются.
    void reset(const QJsonArray &entries);
    /// Код пришёл от службы.
    void setCode(const QString &id, const QJsonObject &code);
    /// Прошла секунда. Возвращает записи, у которых код истёк: их надо запросить заново.
    QStringList tick();
    /// Записи без кода (только что появились).
    QStringList pending() const;

private:
    struct Row {
        QString id, kind, title, username, url, code, next, brand;
        QColor brandInk;
        int remaining = 0;
        int period = 30;
    };
    QList<Row> rows_;
};
