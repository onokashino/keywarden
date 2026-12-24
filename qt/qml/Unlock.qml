import QtQuick
import QtQuick.Controls

// Окно разблокировки по просьбе службы: `keywarden-qt --unlock [ПРИЧИНА]`.
// Закрывается само, как только база открыта.
Window {
    id: window

    width: 460
    height: card.height + 24
    // показывает main.cpp, когда настроит слой окна
    visible: false
    title: qsTr("Разблокировать Keywarden")
    color: "transparent"
    flags: Qt.Dialog | Qt.FramelessWindowHint

    // сигнал об изменении приходит и до первого ответа службы, поэтому ждём именно открытой базы
    readonly property bool done: vault.connected && !vault.locked
    onDoneChanged: if (done) Qt.quit()
    Shortcut { sequence: "Escape"; onActivated: Qt.quit() }
    // колонка раскладывается перед первым кадром, а высота окна нужна до показа
    Component.onCompleted: { content.forceLayout(); password.forceActiveFocus() }

    onVisibleChanged: if (visible) entrance.play()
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
            spacing: 12

            Row {
                spacing: 12
                Rectangle {
                    width: 36
                    height: 36
                    radius: Theme.radiusRow
                    color: Theme.surface
                    border.color: Theme.border
                    Icon { anchors.centerIn: parent; name: "lock"; color: Theme.accent; size: 18 }
                }
                Column {
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 2
                    Text { text: "Keywarden"; color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
                    Text { text: vault.fileName; color: Theme.muted; font.pixelSize: Theme.fontSmall }
                }
            }
            // кто ждёт пароль: список растёт, пока окно открыто, новых окон служба не открывает
            Timer { interval: 2000; running: true; repeat: true; triggeredOnStart: true; onTriggered: vault.loadWaiters() }
            Column {
                width: parent.width
                visible: vault.waiters.length > 0
                spacing: 6
                Text { text: qsTr("Пароль ждут:"); color: Theme.muted; font.pixelSize: Theme.fontSmall }
                Repeater {
                    model: vault.waiters.slice(0, 5)
                    // «кто просит: подробности»: кто просит строкой, команда целиком моноширинным ниже
                    Rectangle {
                        id: waiter
                        required property string modelData
                        readonly property int cut: modelData.indexOf(": ")
                        readonly property string who: cut > 0 ? modelData.slice(0, cut) : modelData
                        readonly property string detail: cut > 0 ? modelData.slice(cut + 2) : ""
                        width: parent.width
                        height: waiterText.height + 16
                        radius: Theme.radiusRow
                        color: Theme.surface
                        border.color: Theme.border
                        Column {
                            id: waiterText
                            x: 12
                            y: 8
                            width: parent.width - 24
                            spacing: 4
                            Text {
                                width: parent.width
                                textFormat: Text.PlainText
                                text: waiter.who
                                color: Theme.text
                                font.pixelSize: Theme.fontLabel
                                font.weight: Font.Medium
                                wrapMode: Text.Wrap
                            }
                            Text {
                                visible: waiter.detail.length > 0
                                width: parent.width
                                textFormat: Text.PlainText
                                text: waiter.detail
                                color: Theme.muted
                                font.family: Theme.mono
                                font.pixelSize: Theme.fontSmall
                                lineHeight: 1.2
                                // команда без пробелов (длинный путь) тоже переносится, а не уходит за край
                                wrapMode: Text.WrapAnywhere
                            }
                        }
                    }
                }
                Text {
                    visible: vault.waiters.length > 5
                    text: qsTr("и ещё %1").arg(vault.waiters.length - 5)
                    color: Theme.muted
                    font.pixelSize: Theme.fontSmall
                }
            }
            Text {
                width: parent.width
                // причина из запуска нужна, пока служба не ответила, кто ждёт
                visible: text.length > 0 && vault.waiters.length === 0
                textFormat: Text.PlainText
                text: unlockReason
                color: Theme.text
                font.pixelSize: Theme.fontBody
                wrapMode: Text.Wrap
            }
            Input {
                id: password
                width: parent.width
                enabled: vault.connected
                echoMode: TextInput.Password
                placeholderText: !vault.connected ? qsTr("Служба Keywarden не запущена")
                    : vault.quickUnlock ? qsTr("PIN") : qsTr("Мастер-пароль")
                onAccepted: {
                    vault.quickUnlock ? vault.unlockPin(text) : vault.unlock(text)
                    clear()
                }
            }
            Text {
                width: parent.width
                visible: text.length > 0
                text: vault.message
                color: Theme.danger
                font.pixelSize: Theme.fontLabel
                wrapMode: Text.Wrap
            }
            Text { text: qsTr("Enter открыть  ·  Esc отмена"); color: Theme.faint; font.pixelSize: Theme.fontSmall }
        }
    }
}
