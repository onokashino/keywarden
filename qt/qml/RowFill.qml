import QtQuick

// Подсветка строки внутри карточки: не выходит за рамку, скругляется только там, где строка
// касается угла карточки (первая сверху, последняя снизу).
Item {
    id: fill

    property color color: Theme.clear
    property bool first: false
    property bool last: false
    readonly property int corner: Theme.radiusLarge - 1

    // на пиксель внутрь: рамку карточки подсветка не закрывает
    anchors.fill: parent
    anchors.leftMargin: 1
    anchors.rightMargin: 1
    anchors.topMargin: first ? 1 : 0
    anchors.bottomMargin: last ? 1 : 0

    Rectangle { anchors.fill: parent; radius: fill.corner; color: fill.color; visible: fill.first || fill.last }
    // прямые углы там, где строка не у края карточки
    Rectangle {
        width: parent.width
        y: fill.first ? fill.corner : 0
        height: parent.height - y - (fill.last ? fill.corner : 0)
        color: fill.color
    }
}
