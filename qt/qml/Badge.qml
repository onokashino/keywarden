import QtQuick

// Плашка: текст своим цветом на тёмной подложке.
Rectangle {
    property alias text: label.text
    property color tone: Theme.muted
    property color fill: Theme.surface

    implicitWidth: label.implicitWidth + 12
    implicitHeight: label.implicitHeight + 4
    radius: Theme.radiusSmall
    color: fill
    border.color: Qt.alpha(tone, 0.35)

    Text {
        id: label
        anchors.centerIn: parent
        // в плашках бывают теги и имена из базы: разметку не разбираем
        textFormat: Text.PlainText
        color: parent.tone
        font.pixelSize: Theme.fontSmall
        font.weight: Font.Medium
    }
}
