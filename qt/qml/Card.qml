import QtQuick

// Карточка раздела настроек: шапка с названием и пояснением, строки через линии,
// подвал с кнопками справа (footer).
Column {
    id: card

    property string title
    property string note
    default property alias rows: content.data
    property alias footer: buttons.data

    width: parent ? parent.width : 0
    spacing: 8

    Column {
        x: 2
        spacing: 3
        Text { text: card.title; color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
        Text {
            width: card.width - 4
            visible: card.note.length > 0
            text: card.note
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
            wrapMode: Text.Wrap
        }
    }
    Rectangle {
        width: parent.width
        height: content.height + foot.height
        radius: Theme.radiusLarge
        color: Theme.surface
        border.color: Theme.border

        Column { id: content; width: parent.width }
        Item {
            id: foot
            // подвал занимает место, только когда в нём видна хоть одна кнопка. Прятать его через
            // visible нельзя: кнопки в невидимом подвале сами считаются невидимыми, и он не вернётся
            readonly property bool used: buttons.visibleChildren.length > 0
            anchors.top: content.bottom
            width: parent.width
            height: used ? 54 : 0
            clip: true
            Rectangle { visible: content.height > 0; x: Theme.inset; width: parent.width - 2 * Theme.inset; height: 1; color: Theme.border }
            Row {
                id: buttons
                anchors.right: parent.right
                anchors.rightMargin: Theme.inset
                anchors.verticalCenter: parent.verticalCenter
                spacing: 8
            }
        }
    }
}
