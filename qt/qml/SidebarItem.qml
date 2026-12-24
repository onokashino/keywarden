import QtQuick

// Пункт колонки папок и тегов: стрелка раскрытия, иконка или цветная точка, название, число записей.
Rectangle {
    id: item

    property string icon
    property string label
    property int entries: -1
    property int depth: 0
    property bool current: false
    // у папки есть вложенные: слева стрелка, которая их прячет и показывает
    property bool expandable: false
    property bool expanded: true
    signal expandToggled()
    // тег: цветная точка вместо иконки и галочка, когда он отмечен в отборе
    property color dot: Theme.clear
    property bool checked: false
    // на пункт можно бросить запись (папка, тег)
    property bool acceptsEntries: false
    signal picked()
    signal entryDropped(string entryId)
    // пункт можно тащить (папка) и бросать на него другие папки
    property string groupId
    signal groupDropped(string groupId, bool inside, bool after)
    signal dragStarted()
    signal dragMoved(point position)
    signal dragEnded()

    height: 32
    radius: Theme.radiusRow
    color: drop.containsDrag ? Qt.alpha(Theme.accent, 0.25)
         : current ? Theme.selected : hover.hovered ? Theme.hover : Theme.clear
    border.width: drop.containsDrag ? 1 : 0
    border.color: Theme.accent

    DropArea {
        id: drop
        anchors.fill: parent
        enabled: item.acceptsEntries
        keys: ["keywarden/entry"]
        onDropped: event => item.entryDropped(event.source.entryId)
    }
    DropArea {
        id: groupDrop
        anchors.fill: parent
        enabled: item.groupId.length > 0
        keys: ["keywarden/group"]
        // середина пункта: внутрь папки; края: перед ней или после
        readonly property real part: containsDrag ? drag.y / height : 0.5
        onDropped: event => item.groupDropped(event.source.groupId, part > 0.3 && part < 0.7, part >= 0.7)
    }
    Rectangle {
        visible: groupDrop.containsDrag
        anchors.fill: parent
        radius: parent.radius
        color: groupDrop.part > 0.3 && groupDrop.part < 0.7 ? Qt.alpha(Theme.accent, 0.25) : "transparent"
        Rectangle {
            visible: groupDrop.part <= 0.3 || groupDrop.part >= 0.7
            y: groupDrop.part >= 0.7 ? parent.height - 1 : -1
            width: parent.width
            height: 2
            color: Theme.accent
        }
    }
    DragHandler {
        enabled: item.groupId.length > 0
        target: null
        onActiveChanged: active ? item.dragStarted() : item.dragEnded()
        onCentroidChanged: if (active) item.dragMoved(centroid.scenePosition)
    }

    Behavior on color { ColorAnimation { duration: Theme.fast } }
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: label
    Keys.onReturnPressed: picked()
    Keys.onSpacePressed: picked()
    FocusRing { anchors.margins: 0 }
    HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
    TapHandler { onTapped: item.picked() }

    // отметка выбранного раздела у края панели
    Rectangle {
        visible: item.current
        x: -8
        width: 3
        height: 18
        radius: 2
        anchors.verticalCenter: parent.verticalCenter
        color: Theme.accent
    }
    Item {
        visible: item.expandable
        x: 4 + item.depth * 14
        width: 18
        height: 18
        anchors.verticalCenter: parent.verticalCenter
        Rectangle { anchors.fill: parent; radius: 4; color: chevronHover.hovered ? Theme.border : Theme.clear }
        Icon {
            anchors.centerIn: parent
            name: "chevron-right"
            size: 12
            rotation: item.expanded ? 90 : 0
            Behavior on rotation { NumberAnimation { duration: Theme.fast } }
        }
        HoverHandler { id: chevronHover }
        TapHandler { gesturePolicy: TapHandler.ReleaseWithinBounds; onTapped: item.expandToggled() }
    }
    Keys.onRightPressed: if (expandable && !expanded) expandToggled()
    Keys.onLeftPressed: if (expandable && expanded) expandToggled()
    Item {
        id: glyph
        x: 24 + item.depth * 14
        width: 16
        height: 16
        anchors.verticalCenter: parent.verticalCenter
        Icon { visible: item.dot.a === 0; name: item.icon; color: item.current ? Theme.accent : Theme.muted }
        Rectangle { visible: item.dot.a > 0; anchors.centerIn: parent; width: 8; height: 8; radius: 4; color: item.dot }
    }
    Text {
        anchors.left: glyph.right
        anchors.leftMargin: 8
        anchors.right: number.left
        anchors.rightMargin: 8
        anchors.verticalCenter: parent.verticalCenter
        text: item.label
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontBody
        font.weight: item.current ? Font.Medium : Font.Normal
        elide: Text.ElideRight
    }
    Text {
        id: number
        anchors.right: parent.right
        anchors.rightMargin: item.checked ? 30 : 10
        anchors.verticalCenter: parent.verticalCenter
        visible: item.entries >= 0
        text: item.entries
        color: Theme.muted
        font.pixelSize: Theme.fontSmall
    }
    Icon {
        visible: item.checked
        anchors.right: parent.right
        anchors.rightMargin: 10
        anchors.verticalCenter: parent.verticalCenter
        name: "check"
        color: Theme.accentInk
        size: 14
    }
}
