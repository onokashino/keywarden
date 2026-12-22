#pragma once
#include <QByteArray>
#include <QColor>
#include <QHash>
#include <QList>
#include <QString>

/// Логотипы сервисов (Simple Icons, CC0; товарные знаки принадлежат владельцам).
/// Всё офлайн: таблица вшита в программу (crates/keywarden-kit/assets/brands.tsv.gz).
class Brands {
public:
    struct Brand {
        QString slug;
        QColor color;
        QByteArray path;
    };

    /// `tsv`: строки «slug, цвет, название, синонимы через запятую, контур SVG».
    explicit Brands(const QByteArray &tsv);
    /// Логотип по названию, затем по адресу (главный домен, потом поддомены).
    const Brand *find(const QString &title, const QString &url) const;
    /// Логотип для записи: только у логинов и ключей доступа. Заметка «Note» или карта «Visa»
    /// это не вход на сайт, логотип сервиса с похожим именем там вводит в заблуждение.
    const Brand *forEntry(const QString &kind, const QString &title, const QString &url) const;
    const Brand *bySlug(const QString &slug) const;
    /// Цвет логотипа на тёмной плитке: тёмные фирменные цвета осветляются, почти чёрные белеют.
    static QColor inkOnDark(const QColor &brand);

    /// Таблица программы; задаётся один раз в main.
    static const Brands *shared;

private:
    QList<Brand> brands_;
    QHash<QString, int> byName_;
    QHash<QString, int> bySlug_;
};
