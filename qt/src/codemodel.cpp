#include "codemodel.h"

#include "brands.h"
#include "entrymodel.h"

int CodeModel::rowCount(const QModelIndex &parent) const
{
    return parent.isValid() ? 0 : rows_.size();
}

QVariant CodeModel::data(const QModelIndex &index, int role) const
{
    if (index.row() < 0 || index.row() >= rows_.size())
        return {};
    const Row &row = rows_[index.row()];
    switch (role) {
    case Id: return row.id;
    case Kind: return row.kind;
    case Title: return row.title;
    case Username: return row.username;
    case Code: return row.code;
    case Next: return row.next;
    case Remaining: return row.remaining;
    case Period: return row.period;
    case Letter: return EntryModel::letter(row.title);
    case Tint: return EntryModel::tint(row.title);
    case Brand: return row.brand;
    case BrandInk: return row.brandInk;
    }
    return {};
}

QHash<int, QByteArray> CodeModel::roleNames() const
{
    return {{Id, "entryId"},   {Kind, "kind"},     {Title, "title"},   {Username, "username"},
            {Code, "code"},    {Next, "next"},     {Remaining, "remaining"}, {Period, "period"},
            {Letter, "letter"}, {Tint, "tint"},    {Brand, "brand"},   {BrandInk, "brandInk"}};
}

void CodeModel::reset(const QJsonArray &entries)
{
    QHash<QString, Row> known;
    for (const Row &row : rows_)
        known.insert(row.id, row);
    beginResetModel();
    rows_.clear();
    for (const QJsonValue &value : entries) {
        const QJsonObject entry = value.toObject();
        // уже показанный код не пропадает на время обновления списка
        Row row = known.value(entry["id"].toString());
        row.id = entry["id"].toString();
        row.kind = entry["kind"].toString();
        row.title = entry["title"].toString();
        row.username = entry["username"].toString();
        row.url = entry["url"].toString();
        row.brand.clear();
        if (Brands::shared)
            if (const Brands::Brand *brand = Brands::shared->forEntry(row.kind, row.title, row.url)) {
                row.brand = brand->slug;
                row.brandInk = Brands::inkOnDark(brand->color);
            }
        rows_.append(row);
    }
    endResetModel();
}

void CodeModel::setCode(const QString &id, const QJsonObject &code)
{
    for (int row = 0; row < rows_.size(); ++row) {
        if (rows_[row].id != id)
            continue;
        rows_[row].code = code["code"].toString();
        rows_[row].next = code["next"].toString();
        rows_[row].remaining = code["remaining"].toInt();
        rows_[row].period = code["period"].toInt(30);
        emit dataChanged(index(row), index(row), {Code, Next, Remaining, Period});
        return;
    }
}

QStringList CodeModel::tick()
{
    QStringList expired;
    for (Row &row : rows_) {
        if (row.code.isEmpty())
            continue;
        if (--row.remaining <= 0)
            expired.append(row.id);
    }
    if (!rows_.isEmpty())
        emit dataChanged(index(0), index(rows_.size() - 1), {Remaining});
    return expired;
}

QStringList CodeModel::pending() const
{
    QStringList ids;
    for (const Row &row : rows_)
        if (row.code.isEmpty())
            ids.append(row.id);
    return ids;
}
