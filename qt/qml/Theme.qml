pragma Singleton
import QtCore
import QtQuick

// Цвета и общие размеры окна. Цвета подменяет тема из каталога тем (см. appearance.cpp).
QtObject {
    id: theme

    // --- размеры: одни на всё окно, свои числа в файлах не заводим
    // скругления: мелочь (плашки), элементы управления и строки, карточки и окна
    readonly property int radiusSmall: 6
    readonly property int radius: 8
    readonly property int radiusLarge: 12
    // высота кнопок и полей: обычная и в строке списка или заголовке раздела
    readonly property int control: 32
    readonly property int controlSmall: 26
    // отступ содержимого от края карточки и строки
    readonly property int inset: 16
    // шрифты: подпись, второстепенный текст, основной, заголовок карточки, заголовок записи, заголовок страницы
    readonly property int fontSmall: 12
    readonly property int fontLabel: 13
    readonly property int fontBody: 14
    readonly property int fontTitle: 16
    readonly property int fontHeading: 18
    readonly property int fontDisplay: 22
    // главная сумма на экране кошелька
    readonly property int fontHero: 36

    // анимации можно выключить в настройках; длительности в мс, 0: без анимации
    property bool motion: true
    readonly property int fast: motion ? 110 : 0
    readonly property int smooth: motion ? 170 : 0
    // плотный список: строки ниже, значки мельче
    property bool compact: false
    // цвета тегов, выбранные вручную: имя тега -> оттенок 0..359; хранятся на этом компьютере
    property string tagHues: "{}"
    readonly property var tagHueMap: JSON.parse(tagHues)
    function setTagHue(name, hue) {
        const next = Object.assign({}, tagHueMap)
        if (hue < 0)
            delete next[name]
        else
            next[name] = hue
        tagHues = JSON.stringify(next)
    }
    property Settings store: Settings {
        category: "interface"
        property alias motion: theme.motion
        property alias compact: theme.compact
        property alias tagHues: theme.tagHues
    }
    property color window: "#121214"
    property color sidebar: "#151517"
    property color surface: "#1a1a1d"
    property color hover: "#1c1c20"
    property color selected: "#222227"
    property color border: "#26262b"
    property color text: "#ededef"
    property color muted: "#9b9ba3"
    // «ничего» для фона, который плавно меняет цвет: тот же оттенок, что у подсветки, но невидимый.
    // Обычный "transparent" это прозрачный чёрный, на полпути к подсветке он даёт тёмную вспышку
    readonly property color clear: Qt.alpha(hover, 0)
    // подсказки и даты: бледнее приглушённого, но не ниже контраста 4,5 к фону
    readonly property color faint: Qt.alpha(muted, 0.8)
    // акцент как цвет текста: сам акцент на тёмном фоне читается плохо
    readonly property color accentInk: Qt.lighter(accent, 1.45)
    // поле ввода должно отличаться от фона и карточки не только тонкой линией
    readonly property color field: Qt.lighter(surface, 1.35)
    readonly property color fieldBorder: Qt.alpha(muted, 0.45)
    property color accentText: "white"
    property color accent: "#8b6cff"
    property color good: "#46c08f"
    readonly property color goodSurface: Qt.alpha(good, 0.15)
    property color danger: "#e5645a"
    property color warn: "#e0a84a"
    readonly property string mono: "monospace"

    readonly property var kinds: [
        { kind: "login", label: qsTr("Логин"), icon: "key-round" },
        { kind: "card", label: qsTr("Карта"), icon: "credit-card" },
        { kind: "identity", label: qsTr("Личная информация"), icon: "id-card" },
        { kind: "note", label: qsTr("Заметка"), icon: "sticky-note" },
        { kind: "ssh_key", label: qsTr("Ключ SSH"), icon: "square-terminal" },
        { kind: "ssh_host", label: qsTr("Сервер SSH"), icon: "server" },
        { kind: "passkey", label: qsTr("Ключ доступа"), icon: "fingerprint-pattern" },
        { kind: "crypto_wallet", label: qsTr("Криптокошелёк"), icon: "wallet" }
    ]

    // цвет тега выбран вручную или выводится из имени: один и тот же тег везде одного цвета
    function tagColor(name) {
        if (tagHueMap[name] !== undefined)
            return Qt.hsla(tagHueMap[name] / 360, 0.6, 0.68, 1)
        let hash = 0
        for (let i = 0; i < name.length; i++)
            hash = (hash * 31 + name.charCodeAt(i)) % 360
        return Qt.hsla(hash / 360, 0.6, 0.68, 1)
    }

    function kindOf(kind) {
        return kinds.find(k => k.kind === kind) || kinds[0]
    }

    // существительное после числа: plural(5, "запись", "записи", "записей")
    function plural(n, one, few, many) {
        const tens = n % 100, units = n % 10
        if (tens >= 11 && tens <= 14) return many
        if (units === 1) return one
        if (units >= 2 && units <= 4) return few
        return many
    }
}
