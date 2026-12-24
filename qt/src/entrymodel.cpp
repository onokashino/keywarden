#include "entrymodel.h"

#include "brands.h"

#include <QJsonObject>

int EntryModel::rowCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : entries_.size();
}

QVariant EntryModel::data(const QModelIndex &index, int role) const
{
    if (index.row() < 0 || index.row() >= entries_.size())
        return {};
    const Entry &entry = entries_[index.row()];
    switch (role) {
    case Id: return entry.id;
    case Kind: return entry.kind;
    case Title: return entry.title;
    case Username: return entry.username;
    case Url: return entry.url;
    case Group: return entry.group;
    case Tags: return entry.tags;
    case HasOtp: return entry.hasOtp;
    case Expired: return entry.expired;
    case Letter: return letter(entry.title);
    case Tint: return tint(entry.title);
    case Brand: return entry.brand;
    case BrandInk: return entry.brandInk;
    case Favicon: return favicon(entry.icon);
    }
    return {};
}

QHash<int, QByteArray> EntryModel::roleNames() const
{
    return {{Id, "entryId"},   {Kind, "kind"},     {Title, "title"},     {Username, "username"},
            {Url, "url"},      {Group, "group"},   {Tags, "tags"},       {HasOtp, "hasOtp"},
            {Expired, "expired"}, {Letter, "letter"}, {Tint, "tint"},
            {Brand, "brand"},  {BrandInk, "brandInk"}, {Favicon, "favicon"}};
}

void EntryModel::reset(const QJsonArray &entries)
{
    QList<Entry> next;
    next.reserve(entries.size());
    for (const QJsonValue &value : entries) {
        const QJsonObject entry = value.toObject();
        QStringList tags;
        for (const QJsonValue &tag : entry["tags"].toArray())
            tags.append("#" + tag.toString());
        Entry row{entry["id"].toString(), entry["kind"].toString(), entry["title"].toString(),
                  entry["username"].toString(), entry["url"].toString(),
                  entry["group"].toString(), tags.join("  "), entry["icon"].toString(), {}, {},
                  entry["has_otp"].toBool(), entry["expired"].toBool()};
        if (Brands::shared)
            if (const Brands::Brand *brand = Brands::shared->forEntry(row.kind, row.title, row.url)) {
                row.brand = brand->slug;
                row.brandInk = Brands::inkOnDark(brand->color);
            }
        next.append(row);
    }
    // те же записи в том же порядке (база обновилась в фоне): меняем только изменившиеся строки.
    // Полный сброс пересоздаёт строки на экране и сбивает прокрутку
    bool sameRows = next.size() == entries_.size();
    for (int row = 0; sameRows && row < next.size(); ++row)
        sameRows = next[row].id == entries_[row].id;
    if (sameRows) {
        for (int row = 0; row < next.size(); ++row) {
            const bool changed = !(next[row] == entries_[row]);
            entries_[row] = next[row];
            if (changed)
                emit dataChanged(index(row), index(row));
        }
        return;
    }
    beginResetModel();
    entries_ = next;
    endResetModel();
}

QStringList EntryModel::missingIcons() const
{
    QStringList missing;
    for (const Entry &entry : entries_)
        if (!entry.icon.isEmpty() && !icons_.contains(entry.icon) && !missing.contains(entry.icon))
            missing.append(entry.icon);
    return missing;
}

void EntryModel::setIcon(const QString &uuid, const QString &data)
{
    icons_.insert(uuid, data.isEmpty() ? QString() : "data:image/png;base64," + data);
    for (int row = 0; row < entries_.size(); ++row)
        if (entries_[row].icon == uuid)
            emit dataChanged(index(row), index(row), {Favicon});
}

QString EntryModel::favicon(const QString &uuid) const
{
    return icons_.value(uuid);
}

int EntryModel::rowOf(const QString &id) const
{
    for (int row = 0; row < entries_.size(); ++row)
        if (entries_[row].id == id)
            return row;
    return -1;
}

QStringList EntryModel::ids() const
{
    QStringList out;
    out.reserve(entries_.size());
    for (const auto &entry : entries_)
        out.append(entry.id);
    return out;
}

QString EntryModel::letter(const QString &title)
{
    for (const QChar c : title)
        if (c.isLetterOrNumber())
            return c.toUpper();
    return "?";
}

QColor EntryModel::tint(const QString &title)
{
    // тот же счёт, что в прежнем окне: записи не меняют цвет при переходе на новое
    quint32 hash = 0;
    for (const char32_t c : title.toUcs4())
        hash = hash * 31 + c;
    return QColor::fromHslF((hash % 360) / 360.0, 0.55, 0.48);
}
