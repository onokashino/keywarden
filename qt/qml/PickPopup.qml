import QtQuick
import QtQuick.Controls

// Выбрать запись: поиск и список находок. Выбор уходит сигналом picked.
Sheet {
    id: popup

    property string title
    property var found: []
    signal picked(string id)

    width: 460
    onOpened: { query.clear(); found = []; vault.lookup(""); query.forceActiveFocus() }

    Connections {
        target: vault
        enabled: popup.opened
        function onLookedUp(entries) { popup.found = entries }
    }

    contentItem: Column {
        spacing: 12
        Text { text: popup.title; color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
        Input { id: query; width: parent.width; placeholderText: qsTr("Найти запись…"); onTextEdited: vault.lookup(text) }
        ListView {
            width: parent.width
            height: 280
            clip: true
            model: popup.found
            boundsBehavior: Flickable.StopAtBounds
            delegate: Rectangle {
                id: row
                required property var modelData
                width: ListView.view.width
                height: 44
                radius: Theme.radiusRow
                color: hover.hovered ? Theme.hover : Theme.clear
                Behavior on color { ColorAnimation { duration: Theme.fast } }
                HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: { popup.picked(row.modelData.id); popup.close() } }
                Column {
                    x: 10
                    width: parent.width - 20
                    anchors.verticalCenter: parent.verticalCenter
                    Text { width: parent.width; text: row.modelData.title; color: Theme.text; font.pixelSize: Theme.fontBody; elide: Text.ElideRight }
                    Text { width: parent.width; visible: text.length > 0; text: row.modelData.username; color: Theme.muted; font.pixelSize: Theme.fontSmall; elide: Text.ElideRight }
                }
            }
        }
        Btn { anchors.right: parent.right; text: qsTr("Отмена"); onClicked: popup.close() }
    }
}
