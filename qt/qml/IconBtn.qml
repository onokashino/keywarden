import QtQuick

// Кнопка из одной иконки с подсказкой: действия в строке списка, шапках колонок, рейке.
Rectangle {
    id: button

    property string icon
    property string tip
    property int size: 28
    property color ink: Theme.muted
    signal clicked()

    implicitWidth: size
    implicitHeight: size
    radius: Theme.radiusSmall
    color: hover.hovered ? Theme.selected : Theme.clear
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: tip

    Behavior on color { ColorAnimation { duration: Theme.fast } }
    HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
    // свой захват нажатия: щелчок по кнопке не считается щелчком по строке под ней
    TapHandler { gesturePolicy: TapHandler.ReleaseWithinBounds; onTapped: button.clicked() }
    Keys.onReturnPressed: clicked()
    Keys.onSpacePressed: clicked()
    FocusRing {}
    Tip { visible: hover.hovered && button.tip.length > 0; text: button.tip }

    Icon { anchors.centerIn: parent; name: button.icon; color: hover.hovered ? Theme.text : button.ink; size: Math.round(button.size * 0.57) }
}
