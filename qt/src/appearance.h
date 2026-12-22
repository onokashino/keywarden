#pragma once
#include <QHash>
#include <QJsonObject>
#include <QTranslator>

class QObject;

/// Тема из каталога тем приложения: свойство Theme.qml -> цвет. Пусто: встроенные цвета.
/// `name`: имя темы внутри файлов (KEYWARDEN_THEME, по умолчанию Noctalia).
QHash<QString, QString> themeColors(const QString &dir, const QString &name);
/// Каталог тем: `<config>/keywarden/themes`.
QString themesDir();
/// Применить тему к синглтону Theme.
void applyTheme(QObject *theme);

/// Цвет темы `#rrggbbaa` в запись Qt `#aarrggbb`; остальное без изменений.
QString qtColor(const QString &themeColor);

/// Язык интерфейса: KEYWARDEN_LANG, иначе файл `<config>/keywarden/language`, иначе язык системы.
QString interfaceLanguage();

/// Запомнить выбор языка для всех программ Keywarden; пусто: как в системе. Действует после перезапуска.
bool saveInterfaceLanguage(const QString &language);
/// Языки, на которые окна переведены: код -> название на самом языке.
QList<std::pair<QString, QString>> interfaceLanguages();

/// Перевод по каталогу: ключ это русская строка из кода, как у службы и остальных программ.
class Catalog : public QTranslator {
public:
    /// Загрузить `:/locales/<язык>.json` (qt/locales); для неизвестного языка берётся английский.
    explicit Catalog(const QString &language, QObject *parent = nullptr);
    bool isEmpty() const override { return texts_.isEmpty(); }
    QString translate(const char *context, const char *source, const char *disambiguation,
                      int n) const override;

private:
    QHash<QString, QString> texts_;
};
