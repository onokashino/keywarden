import QtQuick
import QtQuick.Controls

// Журнал кошелька: что он делает прямо сейчас. Секретов в нём нет, адреса и номера
// транзакций сокращены. Живёт только в памяти и пропадает с закрытием кошелька.
Item {
    id: view

    property var lines: []
    property int version: -1
    property bool onlyErrors: false
    readonly property var shown: onlyErrors ? lines.filter(line => line.level !== "info") : lines

    function take(reply) {
        if (reply.version === undefined || reply.version === version)
            return
        // прокрутка держится у последней строки, пока человек сам не ушёл вверх
        const atEnd = list.atYEnd
        version = reply.version
        lines = reply.lines || []
        if (atEnd)
            list.positionViewAtEnd()
    }
    Timer {
        interval: 500
        repeat: true
        triggeredOnStart: true
        running: view.visible
        onTriggered: wallet.ask({ cmd: "journal" }, reply => view.take(reply))
    }

    Row {
        id: tools
        y: 8
        spacing: 8
        Btn {
            implicitHeight: Theme.controlSmall
            primary: view.onlyErrors
            text: qsTr("Только ошибки")
            onClicked: view.onlyErrors = !view.onlyErrors
        }
        Btn {
            implicitHeight: Theme.controlSmall
            icon: "copy"
            text: qsTr("Скопировать")
            onClicked: vault.copyText(view.shown.map(line => line.at + "  " + line.text).join("\n"), false)
        }
        Btn {
            implicitHeight: Theme.controlSmall
            icon: "trash"
            text: qsTr("Очистить")
            onClicked: wallet.ask({ cmd: "journal_clear" }, reply => view.take(reply))
        }
    }
    Text {
        id: about
        anchors.top: tools.bottom
        anchors.topMargin: 8
        width: parent.width
        wrapMode: Text.Wrap
        text: qsTr("Запросы к серверам сетей и обращения к Keywarden. Паролей и ключей здесь нет, адреса и номера транзакций сокращены.")
        color: Theme.muted
        font.pixelSize: Theme.fontSmall
    }
    Rectangle {
        anchors.top: about.bottom
        anchors.topMargin: 10
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 16
        width: parent.width
        radius: Theme.radiusLarge
        color: Theme.surface
        border.color: Theme.border
        Text {
            visible: list.count === 0
            anchors.centerIn: parent
            text: qsTr("Пока тихо")
            color: Theme.muted
            font.pixelSize: Theme.fontLabel
        }
        ListView {
            id: list
            anchors.fill: parent
            anchors.margins: 8
            clip: true
            model: view.shown
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: ScrollBar {}
            delegate: Row {
                id: line
                required property var modelData
                width: list.width - 8
                spacing: 8
                Text { text: line.modelData.at; color: Theme.faint; font.family: Theme.mono; font.pixelSize: Theme.fontSmall }
                Text {
                    width: parent.width - 80
                    wrapMode: Text.Wrap
                    text: line.modelData.text
                    color: line.modelData.level === "error" ? Theme.danger : line.modelData.level === "warn" ? Theme.warn : Theme.text
                    font.family: Theme.mono
                    font.pixelSize: Theme.fontSmall
                }
            }
        }
    }
}
