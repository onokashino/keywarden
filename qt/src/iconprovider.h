#pragma once
#include <QQuickImageProvider>

/// Иконки из qt/icons, перекрашенные в нужный цвет: `image://icon/<имя>/<цвет без #>`.
/// С `brands`: логотипы сервисов из таблицы, `image://brand/<slug>/<цвет без #>`.
class IconProvider : public QQuickImageProvider {
public:
    explicit IconProvider(bool brands = false)
        : QQuickImageProvider(QQuickImageProvider::Image), brands_(brands) {}
    QImage requestImage(const QString &id, QSize *size, const QSize &requested) override;

private:
    bool brands_;
};
