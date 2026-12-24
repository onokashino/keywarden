#pragma once
#include <QAbstractListModel>
#include <QColor>
#include <QJsonArray>

/// Список записей для ListView: строки создаются только для видимой части.
class EntryModel : public QAbstractListModel {
    Q_OBJECT
public:
    enum Role { Id = Qt::UserRole + 1, Kind, Title, Username, Url, Group, Tags, HasOtp, Expired,
                Letter, Tint, Brand, BrandInk, Favicon };

    using QAbstractListModel::QAbstractListModel;
    int rowCount(const QModelIndex &parent = {}) const override;
    QVariant data(const QModelIndex &index, int role) const override;
    QHash<int, QByteArray> roleNames() const override;
    /// Заменить список ответом службы (`entries` из ответа на search).
    void reset(const QJsonArray &entries);
    /// Собственные иконки записей, которых ещё нет: их надо запросить у службы.
    QStringList missingIcons() const;
    /// Иконка пришла от службы: `data` это картинка в base64.
    void setIcon(const QString &uuid, const QString &data);
    /// Картинка иконки для QML или пусто, если её ещё нет.
    QString favicon(const QString &uuid) const;
    /// Строка записи с таким id или -1.
    Q_INVOKABLE int rowOf(const QString &id) const;
    /// id всех записей списка по порядку: для «выбрать все».
    Q_INVOKABLE QStringList ids() const;

    // то же для QML, где записи приходят не из этой модели (отчёт о паролях)
    Q_INVOKABLE QString letterOf(const QString &title) const { return letter(title); }
    Q_INVOKABLE QColor tintOf(const QString &title) const { return tint(title); }

    /// Буква для плитки записи: первая буква или цифра названия.
    static QString letter(const QString &title);
    /// Цвет плитки из названия: один и тот же для одной записи, приглушённый.
    static QColor tint(const QString &title);

private:
    struct Entry {
        QString id, kind, title, username, url, group, tags, icon, brand;
        QColor brandInk;
        bool hasOtp = false;
        bool expired = false;
        bool operator==(const Entry &) const = default;
    };
    QList<Entry> entries_;
    // uuid иконки -> картинка для QML; пустая строка: запрошена, ответа ещё нет
    QHash<QString, QString> icons_;
};
