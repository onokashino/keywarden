#include "appearance.h"
#include "brands.h"
#include "iconprovider.h"
#include "vault.h"
#include "wallet.h"

#include <QFont>
#include <QFontDatabase>
#include <QFile>
#include <QGuiApplication>
#include <QJsonDocument>
#include <QJsonObject>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickStyle>
#include <QSurfaceFormat>
#include <QTextStream>
#include <QWindow>
#ifdef KEYWARDEN_LAYER_SHELL
#include <LayerShellQt/Window>
#endif
#include <optional>
#ifdef Q_OS_LINUX
#include <sys/prctl.h>
#include <sys/resource.h>
#endif

namespace {
/// Память окна не должна попасть в дамп или к отладчику: в ней названия, логины
/// и показанные пароли открытой базы. То же делает служба.
void hardenProcess()
{
#ifdef Q_OS_LINUX
    prctl(PR_SET_DUMPABLE, 0, 0, 0, 0);
    const rlimit none{0, 0};
    setrlimit(RLIMIT_CORE, &none);
#endif
}

/// Показать окно, которое открыла служба: поверх всех окон и с клавиатурой у него.
int runOverlay(QGuiApplication &app, QQmlApplicationEngine &engine, const char *type)
{
    engine.loadFromModule("Keywarden", type);
    auto *window = qobject_cast<QWindow *>(engine.rootObjects().value(0));
    if (!window)
        return 1;
#ifdef KEYWARDEN_LAYER_SHELL
    if (app.platformName() == "wayland") {
        auto *layer = LayerShellQt::Window::get(window);
        layer->setLayer(LayerShellQt::Window::LayerOverlay);
        layer->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityExclusive);
        layer->setAnchors({});
        // то же имя слоя, что у лаунчера: правила композитора (тень, размытие) написаны для него
        layer->setScope("keywarden-launcher");
    }
#endif
    window->show();
    return app.exec();
}
} // namespace

int main(int argc, char *argv[])
{
    hardenProcess();
    // без явной глубины окно может получить 16-битный цвет: тёмные тона темы уходят в зелень
    QSurfaceFormat format = QSurfaceFormat::defaultFormat();
    format.setRedBufferSize(8);
    format.setGreenBufferSize(8);
    format.setBlueBufferSize(8);
    format.setAlphaBufferSize(8);
    QSurfaceFormat::setDefaultFormat(format);
    QGuiApplication app(argc, argv);
    app.setApplicationName("Keywarden");
    // настройки окна (например, анимации) лежат в ~/.config/keywarden/Keywarden.conf
    app.setOrganizationName("keywarden");
    // у окна кошелька свой значок и своя запись в меню программ
    const bool walletWindow = QCoreApplication::arguments().contains("--wallet");
    app.setDesktopFileName(walletWindow ? "keywarden-wallet" : "keywarden");
    // свой вид элементов, а не тема рабочего стола: окно должно выглядеть одинаково везде
    QQuickStyle::setStyle("Basic");

    // раньше движка: окна на QML обращаются к базе до самого своего уничтожения
    std::optional<Vault> vault;
    Catalog catalog(interfaceLanguage());
    app.installTranslator(&catalog);
    QQmlApplicationEngine engine;
    engine.addImageProvider("icon", new IconProvider);
    engine.addImageProvider("brand", new IconProvider(true));
    QFile table(":/brands.tsv");
    // без таблицы окна работают, просто у записей буквы вместо логотипов
    static const Brands brands(table.open(QIODevice::ReadOnly) ? table.readAll() : QByteArray());
    Brands::shared = &brands;
    applyTheme(engine.singletonInstance<QObject *>("Keywarden", "Theme"));
    QObject::connect(&engine, &QQmlApplicationEngine::objectCreationFailed, &app,
                     [] { QCoreApplication::exit(1); }, Qt::QueuedConnection);

    const QStringList args = app.arguments();
    // все окна выглядят как остальная система: пилюли, радиус 18, Inter и JetBrains Mono.
    // Вернуть прежний вид: убрать этот блок
    if (QObject *theme = engine.singletonInstance<QObject *>("Keywarden", "Theme")) {
        theme->setProperty("system", true);
        if (QFontDatabase::hasFamily("JetBrains Mono"))
            theme->setProperty("mono", "JetBrains Mono");
    }
    if (QFontDatabase::hasFamily("Inter")) {
        QFont font("Inter");
        // цифры одной ширины: суммы и коды в столбик не прыгают
        font.setFeature(QFont::Tag("tnum"), 1);
        app.setFont(font);
    }
    // --confirm JSON: вопрос от службы; со службой окно не говорит, ответ это код выхода
    if (const qsizetype at = args.indexOf("--confirm"); at >= 0) {
        const QJsonObject prompt = QJsonDocument::fromJson(args.value(at + 1).toUtf8()).object();
        if (!prompt.contains("title") || !prompt.contains("text")) {
            QTextStream(stderr) << "--confirm ждёт JSON {\"title\",\"text\",\"reason\",\"allow_always\"}\n";
            return 2;
        }
        engine.rootContext()->setContextProperty("prompt", prompt.toVariantMap());
        return runOverlay(app, engine, "Confirm");
    }

    vault.emplace();
    engine.rootContext()->setContextProperty("vault", &*vault);
    // --unlock [ПРИЧИНА]: окно пароля по просьбе службы (ssh или программе нужен секрет)
    if (const qsizetype at = args.indexOf("--unlock"); at >= 0) {
        const QString reason = args.value(at + 1);
        engine.rootContext()->setContextProperty("unlockReason",
                                                 reason.startsWith("--") ? QString() : reason);
        return runOverlay(app, engine, "Unlock");
    }
    // --launcher [--autotype]: быстрый поиск поверх всего, по горячей клавише
    if (args.contains("--launcher")) {
        engine.rootContext()->setContextProperty("autotypeMode", args.contains("--autotype"));
        return runOverlay(app, engine, "Launcher");
    }
    // --wallet: окно кошелька; сети опрашивает служба keywarden-walletd, запущенная рядом
    if (args.contains("--wallet")) {
        Wallet wallet;
        engine.rootContext()->setContextProperty("wallet", &wallet);
        engine.loadFromModule("Keywarden", "WalletMain");
        return app.exec();
    }
    engine.loadFromModule("Keywarden", "Main");
    return app.exec();
}
