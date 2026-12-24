import QtQuick
import QtQuick.Controls

// Пункт всплывающего меню.
MenuItem {
    id: item
    implicitHeight: Theme.control
    HoverHandler { cursorShape: Qt.PointingHandCursor }
    contentItem: Text {
        leftPadding: 6
        text: item.text
        // пункты меню бывают из базы (папки, теги): разметку не разбираем
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontLabel
        verticalAlignment: Text.AlignVCenter
    }
    background: Rectangle { radius: Theme.radiusSmall; color: item.highlighted ? Theme.selected : "transparent" }
}
