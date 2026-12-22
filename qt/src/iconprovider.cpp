#include "iconprovider.h"

#include "brands.h"

#include <QFile>
#include <QPainter>
#include <QSvgRenderer>

QImage IconProvider::requestImage(const QString &id, QSize *size, const QSize &requested)
{
    const QString name = id.section('/', 0, 0);
    const QString color = id.section('/', 1, 1);
    QByteArray svg;
    if (brands_) {
        // логотип сервиса: один контур, заливается цветом из запроса
        const Brands::Brand *brand = Brands::shared ? Brands::shared->bySlug(name) : nullptr;
        if (!brand)
            return {};
        svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path fill=\"#"
            + color.toLatin1() + "\" d=\"" + brand->path + "\"/></svg>";
    } else {
        QFile file(":/icons/" + name + ".svg");
        if (!file.open(QIODevice::ReadOnly))
            return {};
        // иконки рисуются цветом currentColor, которого у QSvgRenderer нет: подставляем сами
        svg = file.readAll();
        svg.replace("currentColor", "#" + color.toLatin1());
    }
    QSvgRenderer renderer(svg);
    const QSize target = requested.isValid() ? requested : QSize(24, 24);
    QImage image(target, QImage::Format_ARGB32_Premultiplied);
    image.fill(Qt::transparent);
    QPainter painter(&image);
    renderer.render(&painter);
    if (size)
        *size = target;
    return image;
}
