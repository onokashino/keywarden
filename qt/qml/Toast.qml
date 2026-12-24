import QtQuick

// сообщение внизу окна: что сделано или что не получилось. Ошибка остаётся, пока её не закроют
Rectangle {
    id: toast
    // на экране блокировки сообщения не показываются
    property bool locked: false
    property bool error: false
    property bool undo: false
    visible: opacity > 0
    opacity: 0
    anchors.horizontalCenter: parent.horizontalCenter
    anchors.bottom: parent.bottom
    anchors.bottomMargin: opacity > 0.5 ? 24 : 12
    Behavior on anchors.bottomMargin { NumberAnimation { duration: Theme.smooth; easing.type: Easing.OutCubic } }
    width: Math.min(toastRow.implicitWidth + 32, toast.parent.width - 80)
    height: 42
    radius: Theme.radiusLarge
    color: Theme.selected
    border.color: error ? Theme.danger : Theme.border
    Row {
        id: toastRow
        anchors.centerIn: parent
        spacing: 12
        Text {
            id: toastText
            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(implicitWidth, toast.parent.width - 260)
            color: toast.error ? Theme.danger : Theme.text
            font.pixelSize: Theme.fontLabel
            elide: Text.ElideRight
        }
        Btn { visible: toast.undo; implicitHeight: Theme.controlSmall; text: qsTr("Отменить"); onClicked: { vault.undoRemove(); toast.opacity = 0 } }
        Btn { visible: toast.error; implicitHeight: Theme.controlSmall; text: qsTr("Закрыть"); onClicked: toast.opacity = 0 }
    }
    Behavior on opacity { NumberAnimation { duration: Theme.smooth } }
    Timer { id: toastTimer; onTriggered: toast.opacity = 0 }
    // показать сообщение: им пользуется и окно, у которого свой источник ошибок (кошелёк)
    function show(text, error, undo) {
        if (toast.locked)
            return
        toastText.text = text
        toast.error = error
        toast.undo = undo
        toast.opacity = 1
        // экранный диктор читает сообщение сам: ошибку сразу, остальное в паузе
        Accessible.announce(text, error ? Accessible.Assertive : Accessible.Polite)
        // обычное сообщение уходит само, отмена ждёт дольше, ошибка не уходит
        toastTimer.stop()
        if (!error) {
            toastTimer.interval = undo ? 7000 : 2500
            toastTimer.start()
        }
    }
    Connections {
        target: vault
        function onNotice(text, error, undo) { toast.show(text, error, undo) }
    }
}
