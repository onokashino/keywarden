#include "brands.h"

#include <QUrl>

const Brands *Brands::shared = nullptr;

namespace {
QString norm(const QString &text)
{
    QString out;
    for (const QChar c : text)
        if (c.isLetterOrNumber())
            out.append(c.toLower());
    return out;
}

// домены, которые не совпадают с названием бренда
const QHash<QString, QString> kDomainAliases{
    {"steampowered", "steam"}, {"steamcommunity", "steam"}, {"live", "microsoft"},
    {"microsoftonline", "microsoft"}, {"ya", "yandexcloud"}, {"vk", "vk"}, {"t", "telegram"},
};

// поддомены, по которым логотип не подбираем: они есть у тысяч сайтов
const QStringList kGeneric{"mail", "login", "auth", "account", "accounts", "id", "my", "app",
                           "apps", "web", "portal", "secure", "online", "store", "shop", "admin",
                           "api", "cloud", "dashboard", "console", "panel"};

/// Части домена от главной к поддоменам: store.steampowered.com -> [steampowered, store].
QStringList hostLabels(const QString &url)
{
    QString host = QUrl(url).host();
    if (host.isEmpty() && !url.contains(' ') && url.contains('.'))
        host = QUrl("https://" + url).host();
    QStringList parts = host.split('.', Qt::SkipEmptyParts);
    parts.removeAll("www");
    if (parts.size() < 2)
        return {};
    // без доменной зоны (последняя часть; для co.uk и подобных хватает и этого)
    parts.removeLast();
    std::reverse(parts.begin(), parts.end());
    return parts;
}
} // namespace

Brands::Brands(const QByteArray &tsv)
{
    for (const QByteArray &line : tsv.split('\n')) {
        const QList<QByteArray> fields = line.split('\t');
        if (fields.size() < 5)
            continue;
        const int index = brands_.size();
        const QString slug = QString::fromUtf8(fields[0]);
        QStringList names{slug, QString::fromUtf8(fields[2])};
        names += QString::fromUtf8(fields[3]).split(',');
        for (const QString &name : names) {
            const QString key = norm(name);
            if (!key.isEmpty() && !byName_.contains(key))
                byName_.insert(key, index);
        }
        bySlug_.insert(slug, index);
        brands_.append({slug, QColor("#" + QString::fromLatin1(fields[1])), fields[4]});
    }
}

const Brands::Brand *Brands::bySlug(const QString &slug) const
{
    const auto it = bySlug_.find(slug);
    return it == bySlug_.end() ? nullptr : &brands_[*it];
}

const Brands::Brand *Brands::find(const QString &title, const QString &url) const
{
    const auto byName = [this](const QString &name) -> const Brand * {
        const auto it = byName_.find(name);
        return it == byName_.end() ? nullptr : &brands_[*it];
    };
    const QString byTitle = norm(title);
    if (byTitle.size() >= 2)
        if (const Brand *brand = byName(byTitle))
            return brand;
    const QStringList labels = hostLabels(url);
    for (int i = 0; i < labels.size(); ++i) {
        const QString label = norm(labels[i]);
        if (const auto alias = kDomainAliases.find(label); alias != kDomainAliases.end())
            return bySlug(*alias);
        // главный домен берём всегда, поддомены только неслужебные
        if (label.size() < 3 || (i > 0 && kGeneric.contains(label)))
            continue;
        if (const Brand *brand = byName(label))
            return brand;
    }
    return nullptr;
}

const Brands::Brand *Brands::forEntry(const QString &kind, const QString &title,
                                      const QString &url) const
{
    return kind == "login" || kind == "passkey" ? find(title, url) : nullptr;
}

QColor Brands::inkOnDark(const QColor &brand)
{
    const double luminance =
        (0.2126 * brand.red() + 0.7152 * brand.green() + 0.0722 * brand.blue()) / 255.0;
    if (luminance < 0.12)
        return Qt::white;
    // тёмный фирменный цвет (тёмно-синие, фиолетовые) на тёмном фоне не виден:
    // оттенок сохраняем, яркость поднимаем
    float hue, saturation, lightness;
    brand.getHslF(&hue, &saturation, &lightness);
    return lightness < 0.58 ? QColor::fromHslF(hue, saturation, 0.66) : brand;
}
