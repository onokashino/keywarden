import QtQuick

// Широкая главная кнопка внизу экрана кошелька: следующий шаг.
Rectangle {
    id: wide
    property string text
    signal clicked()
    height: 48
    radius: Theme.radiusLarge
    color: wideHover.hovered ? Qt.lighter(Theme.accent, 1.12) : Theme.accent
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: text
    Keys.onReturnPressed: clicked()
    Keys.onSpacePressed: clicked()
    Behavior on color { ColorAnimation { duration: Theme.fast } }
    HoverHandler { id: wideHover; cursorShape: Qt.PointingHandCursor }
    TapHandler { onTapped: wide.clicked() }
    FocusRing {}
    Text { anchors.centerIn: parent; text: wide.text; color: Theme.accentText; font.pixelSize: Theme.fontBody; font.weight: Font.DemiBold }
}
