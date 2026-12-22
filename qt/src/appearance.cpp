#include "appearance.h"

#include <QColor>
#include <QDir>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QLocale>
#include <QStandardPaths>
#include <QVariant>

namespace {
QString configDir()
{
    return QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation) + "/keywarden";
}

// свойство Theme.qml <- ключ темы
const QList<std::pair<const char *, const char *>> kThemeKeys{
    {"window", "background"},       {"sidebar", "sidebar.background"},
    {"surface", "list.even.background"}, {"hover", "secondary.hover.background"},
    {"selected", "secondary.background"}, {"border", "border"},
    {"text", "foreground"},         {"muted", "muted.foreground"},
    {"accent", "primary.background"}, {"accentText", "primary.foreground"},
    {"good", "base.green"},         {"danger", "danger.foreground"},
    {"warn", "base.yellow"},
};
} // namespace

QString themesDir()
{
    return configDir() + "/themes";
}

QString qtColor(const QString &themeColor)
{
    // в файле темы прозрачность в конце, как в CSS; Qt ждёт её в начале
    if (themeColor.size() == 9 && themeColor.startsWith('#'))
        return "#" + themeColor.mid(7, 2) + themeColor.mid(1, 6);
    return themeColor;
}

QHash<QString, QString> themeColors(const QString &dir, const QString &name)
{
    QHash<QString, QString> result;
    const QStringList files = QDir(dir).entryList({"*.json"}, QDir::Files, QDir::Name);
    for (const QString &fileName : files) {
        QFile file(dir + "/" + fileName);
        // файл темы пишет сторонняя программа: больше мегабайта там быть нечему
        if (file.size() > (1 << 20) || !file.open(QIODevice::ReadOnly))
            continue;
        const QJsonArray themes = QJsonDocument::fromJson(file.readAll()).object()["themes"].toArray();
        for (const QJsonValue &value : themes) {
            const QJsonObject theme = value.toObject();
            if (theme["name"].toString() != name)
                continue;
            // окна только тёмные: светлую тему не берём, остаются встроенные цвета
            if (theme["mode"].toString() == "light")
                return result;
            const QJsonObject colors = theme["colors"].toObject();
            for (const auto &[property, key] : kThemeKeys) {
                const QString color = qtColor(colors[QLatin1String(key)].toString());
                if (QColor::isValidColorName(color))
                    result.insert(QLatin1String(property), color);
            }
            return result;
        }
    }
    return result;
}

void applyTheme(QObject *theme)
{
    if (!theme)
        return;
    const QString name = qEnvironmentVariable("KEYWARDEN_THEME", "Noctalia");
    const QHash<QString, QString> colors = themeColors(themesDir(), name);
    for (auto it = colors.begin(); it != colors.end(); ++it)
        theme->setProperty(it.key().toLatin1(), QColor(it.value()));
}

QString interfaceLanguage()
{
    QString language = qEnvironmentVariable("KEYWARDEN_LANG");
    if (language.isEmpty()) {
        QFile saved(configDir() + "/language");
        if (saved.open(QIODevice::ReadOnly))
            language = QString::fromUtf8(saved.readAll()).trimmed();
    }
    if (language.isEmpty())
        language = QLocale::system().name();
    // ru_RU.UTF-8 -> ru
    return language.section('_', 0, 0).section('-', 0, 0).section('.', 0, 0).toLower();
}

bool saveInterfaceLanguage(const QString &language)
{
    const QString path = configDir() + "/language";
    if (language.isEmpty())
        return !QFile::exists(path) || QFile::remove(path);
    QDir().mkpath(configDir());
    QFile file(path);
    return file.open(QIODevice::WriteOnly) && file.write(language.toUtf8() + "\n") > 0;
}

QList<std::pair<QString, QString>> interfaceLanguages()
{
    QList<std::pair<QString, QString>> languages{{"ru", "Русский"}};
    for (const QString &file : QDir(":/locales").entryList({"*.json"}, QDir::Files, QDir::Name)) {
        const QString code = file.chopped(5);
        const QString name = QLocale(code).nativeLanguageName();
        languages.append({code, name.isEmpty() ? code : name.left(1).toUpper() + name.mid(1)});
    }
    return languages;
}

Catalog::Catalog(const QString &language, QObject *parent) : QTranslator(parent)
{
    // ключи и есть русский текст: русскому каталог не нужен
    if (language == "ru")
        return;
    QFile file(":/locales/" + language + ".json");
    if (!file.exists())
        file.setFileName(":/locales/en.json");
    if (!file.open(QIODevice::ReadOnly))
        return;
    const QJsonObject texts = QJsonDocument::fromJson(file.readAll()).object();
    for (auto it = texts.begin(); it != texts.end(); ++it)
        texts_.insert(it.key(), it.value().toString());
}

QString Catalog::translate(const char *, const char *source, const char *, int) const
{
    // пустая строка значит «перевода нет»: Qt покажет исходный текст
    return texts_.value(QString::fromUtf8(source));
}
