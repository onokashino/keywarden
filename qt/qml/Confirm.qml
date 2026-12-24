import QtQuick

// Окно подтверждения, которое открывает служба: `keywarden-qt --confirm '{"title","text",...}'`.
// Код выхода: 11 разрешить всегда, 10 только сейчас, 1 отказ (и Esc, и закрытие окна).
Window {
    id: window

    width: 680
    height: card.height + 24
    // показывает main.cpp, когда настроит слой окна
    visible: false
    title: prompt.title
    color: "transparent"
    flags: Qt.Dialog | Qt.FramelessWindowHint

    readonly property bool always: prompt.allow_always === true
    // за этим вопросом ждут другие: служба показывает их по одному
    readonly property int queued: prompt.queued || 0
    readonly property string alwaysLabel: prompt.always_minutes
        ? qsTr("Разрешить на %1 мин").arg(prompt.always_minutes) : qsTr("Разрешить всегда")
    onClosing: Qt.exit(1)
    // колонки раскладываются перед первым кадром, а высота окна нужна до показа
    Component.onCompleted: { reason.forceLayout(); content.forceLayout() }

    // окно забирает клавиатуру: Enter, нажатый для терминала в момент появления, не должен
    // ничего разрешить. Отказ доступен сразу
    property bool armed: false
    Timer { id: arming; interval: 800; onTriggered: window.armed = true }

    Shortcut { sequence: "Escape"; onActivated: Qt.exit(1) }
    Shortcut { sequences: ["Return", "Enter"]; enabled: window.armed; onActivated: Qt.exit(10) }
    Shortcut { sequences: ["Ctrl+Return", "Ctrl+Enter"]; enabled: window.armed && window.always; onActivated: Qt.exit(11) }

    onVisibleChanged: if (visible) { entrance.play(); arming.restart() }
    Entrance { id: entrance; target: card }
    Rectangle {
        id: card
        x: 12
        y: 12
        width: parent.width - 24
        height: content.height + 40
        radius: Theme.radiusLarge
        color: Theme.window
        border.color: Theme.border

        Column {
            id: content
            x: 20
            y: 20
            width: parent.width - 40
            spacing: 14

            Row {
                spacing: 12
                Rectangle {
                    width: 36
                    height: 36
                    radius: Theme.radiusRow
                    color: Theme.surface
                    border.color: Theme.border
                    Icon { anchors.centerIn: parent; name: "shield-check"; color: Theme.accent; size: 18 }
                }
                Column {
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 2
                    Text {
                        width: content.width - 48
                        text: prompt.title
                        textFormat: Text.PlainText
                        color: Theme.text
                        font.pixelSize: Theme.fontTitle
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                    }
                    Text { text: qsTr("Keywarden спрашивает разрешение"); color: Theme.muted; font.pixelSize: Theme.fontSmall }
                }
            }

            Rectangle {
                width: parent.width
                height: Math.max(72, body.implicitHeight + 20)
                radius: Theme.radiusRow
                color: Theme.surface
                border.color: Theme.border
                Text {
                    id: body
                    x: 12
                    y: 10
                    width: parent.width - 24
                    // текст приходит от других программ: только как обычный текст, без разметки
                    textFormat: Text.PlainText
                    text: prompt.text
                    color: Theme.text
                    font.pixelSize: Theme.fontBody
                    wrapMode: Text.Wrap
                }
            }

            Rectangle {
                visible: !!prompt.reason
                width: parent.width
                height: reason.implicitHeight + 20
                radius: Theme.radiusRow
                color: "transparent"
                border.color: Theme.border
                Column {
                    id: reason
                    x: 12
                    y: 10
                    width: parent.width - 24
                    spacing: 4
                    Text {
                        text: qsTr("Причина со слов программы, Keywarden её не проверял")
                        color: Theme.muted
                        font.pixelSize: Theme.fontSmall
                    }
                    Text {
                        width: parent.width
                        textFormat: Text.PlainText
                        text: prompt.reason || ""
                        color: Theme.text
                        font.pixelSize: Theme.fontBody
                        wrapMode: Text.Wrap
                    }
                }
            }

            Item {
                width: parent.width
                height: 32
                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    text: window.queued > 0 ? qsTr("В очереди ещё %1").arg(window.queued)
                        : window.always ? qsTr("Esc нет  ·  Enter да  ·  Ctrl+Enter всегда") : qsTr("Esc нет  ·  Enter да")
                    color: Theme.faint
                    font.pixelSize: Theme.fontSmall
                }
                Row {
                    anchors.right: parent.right
                    spacing: 8
                    // «разрешить всем» нет нарочно: в очереди запросы, которых человек не видел
                    Btn { visible: window.queued > 0; danger: true; text: qsTr("Отказать всем (%1)").arg(window.queued + 1); onClicked: Qt.exit(12) }
                    Btn { text: qsTr("Отказать"); onClicked: Qt.exit(1) }
                    Btn { text: qsTr("Разрешить"); primary: !window.always; enabled: window.armed; onClicked: Qt.exit(10) }
                    Btn { visible: window.always; text: window.alwaysLabel; primary: true; enabled: window.armed; onClicked: Qt.exit(11) }
                }
            }
        }
    }
}
