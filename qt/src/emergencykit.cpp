#include "emergencykit.h"

#include <QCoreApplication>
#include <QDate>
#include <QFile>
#include <QPageLayout>
#include <QPageSize>
#include <QPdfWriter>
#include <QTextDocument>

namespace {
QString tr(const char *text)
{
    return QCoreApplication::translate("EmergencyKit", text);
}

QString row(const QString &name, const QString &value)
{
    return QStringLiteral("<tr><td width=\"34%\"><b>%1</b></td><td>%2</td></tr>")
        .arg(name.toHtmlEscaped(), value.isEmpty() ? QStringLiteral("&nbsp;") : value.toHtmlEscaped());
}

// пустая строка для записи от руки: таблица с рамкой, чтобы линия была видна при печати
QString blank(const QString &name, int lines = 1)
{
    QString cells;
    for (int i = 0; i < lines; ++i)
        cells += QStringLiteral("<tr><td height=\"26\">&nbsp;</td></tr>");
    return QStringLiteral("<p><b>%1</b></p><table width=\"100%\" border=\"1\" cellspacing=\"0\" cellpadding=\"5\">%2</table>")
        .arg(name.toHtmlEscaped(), cells);
}

// клетки для слов сид-фразы: четыре столбца по шесть
QString seedCard()
{
    QString rows;
    for (int r = 0; r < 6; ++r) {
        rows += QStringLiteral("<tr>");
        for (int c = 0; c < 4; ++c)
            rows += QStringLiteral("<td width=\"25%\" height=\"22\">%1.</td>").arg(c * 6 + r + 1);
        rows += QStringLiteral("</tr>");
    }
    return QStringLiteral("<table width=\"100%\" border=\"1\" cellspacing=\"0\" cellpadding=\"4\">%1</table>").arg(rows);
}
} // namespace

QString writeEmergencyKit(const QString &file, const EmergencyKit &kit)
{
    // QPdfWriter сам о неудаче записи не сообщает: проверяем место заранее
    QFile probe(file);
    if (!probe.open(QIODevice::WriteOnly))
        return tr("Файл не записан");
    probe.close();
    QPdfWriter pdf(file);
    pdf.setPageSize(QPageSize(QPageSize::A4));
    pdf.setPageMargins(QMarginsF(18, 12, 18, 12), QPageLayout::Millimeter);
    pdf.setTitle(tr("Аварийный лист Keywarden"));
    pdf.setCreator(QStringLiteral("Keywarden"));
    pdf.setResolution(300);

    QString html = QStringLiteral("<html><body style=\"font-family: sans-serif; font-size: 9.5pt;\">");
    html += QStringLiteral("<h1>%1</h1>").arg(tr("Аварийный лист Keywarden").toHtmlEscaped());
    html += QStringLiteral("<p>%1</p>")
                .arg(tr("Распечатайте лист, впишите мастер-пароль от руки и храните там же, где документы. С ним база открывается на любом компьютере, даже если этого уже нет.")
                         .toHtmlEscaped());
    html += QStringLiteral("<p><i>%1</i></p>")
                .arg(tr("Кто держит этот лист с паролем, тот открывает базу. Не фотографируйте его и не храните в облаке.")
                         .toHtmlEscaped());
    html += QStringLiteral("<table width=\"100%\" cellspacing=\"0\" cellpadding=\"3\">");
    html += row(tr("Создан"), QDate::currentDate().toString(Qt::ISODate));
    if (kit.profile != QStringLiteral("default"))
        html += row(tr("Профиль"), kit.profile);
    html += row(tr("Файл базы"), kit.database);
    html += row(tr("Файл-ключ"), kit.keyfile.isEmpty() ? tr("не нужен") : kit.keyfile);
    html += row(QStringLiteral("YubiKey"), kit.yubikey.isEmpty() ? tr("не нужен") : tr("слот %1").arg(kit.yubikey));
    if (!kit.webdav.isEmpty())
        html += row(tr("Копия на сервере"), kit.webdav);
    html += QStringLiteral("</table>");

    html += blank(tr("Мастер-пароль"));
    if (!kit.keyfile.isEmpty())
        html += QStringLiteral("<p>%1</p>")
                    .arg(tr("Без файла-ключа база не откроется даже с паролем: держите его копию на флешке отдельно от компьютера.")
                             .toHtmlEscaped());

    html += QStringLiteral("<h2>%1</h2><ol>").arg(tr("Как открыть базу").toHtmlEscaped());
    for (const QString &step : {
             tr("Установите Keywarden (onokashino.github.io/keywarden) или KeePassXC: формат базы у них общий."),
             tr("Скопируйте файл базы из резервной копии или с сервера."),
             tr("Откройте его, введите мастер-пароль и, если нужно, укажите файл-ключ или вставьте YubiKey."),
         })
        html += QStringLiteral("<li>%1</li>").arg(step.toHtmlEscaped());
    html += QStringLiteral("</ol>");

    html += QStringLiteral("<h2>%1</h2><p>%2</p>")
                .arg(tr("Сид-фраза кошелька").toHtmlEscaped(),
                     tr("По словам кошелёк восстанавливается в любом кошельке с BIP39. Название кошелька тоже впишите: так понятно, чья это фраза.")
                         .toHtmlEscaped());
    html += blank(tr("Название кошелька"));
    html += seedCard();
    html += QStringLiteral("</body></html>");

    QTextDocument document;
    document.setHtml(html);
    document.print(&pdf);
    return {};
}
