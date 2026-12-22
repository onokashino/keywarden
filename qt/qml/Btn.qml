import QtQuick

// Кнопка: обычная, главная (primary) или опасная (danger).
Rectangle {
    id: button

    property string text
    property string icon
    property bool primary: false
    property bool danger: false
    signal clicked()

    implicitWidth: row.implicitWidth + 24
    implicitHeight: Theme.control
    radius: Theme.radius
    opacity: enabled ? 1 : 0.45
    color: primary ? (hover.hovered ? Qt.lighter(Theme.accent, 1.12) : Theme.accent)
                   : hover.hovered ? Theme.buttonHover : Theme.button
    // у системного вида кнопку держит заливка, рамка нужна только опасной
    border.width: primary || (Theme.system && !danger) ? 0 : 1
    border.color: danger ? Qt.alpha(Theme.danger, 0.5) : Theme.border
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: text.length > 0 ? text : icon

    readonly property color ink: primary ? Theme.accentText : danger ? Theme.danger : Theme.text

    Behavior on color { ColorAnimation { duration: Theme.fast } }
    HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
    TapHandler { id: tap; onTapped: button.clicked() }
    // нажатие видно: кнопка чуть утапливается
    scale: tap.pressed ? 0.97 : 1
    Behavior on scale { NumberAnimation { duration: Theme.fast } }
    Keys.onReturnPressed: clicked()
    Keys.onSpacePressed: clicked()

    FocusRing {}
    Row {
        id: row
        anchors.centerIn: parent
        spacing: 7
        Icon {
            visible: button.icon.length > 0
            anchors.verticalCenter: parent.verticalCenter
            name: button.icon
            color: button.ink
            size: 15
        }
        Text {
            visible: text.length > 0
            anchors.verticalCenter: parent.verticalCenter
            text: button.text
            color: button.ink
            font.pixelSize: Theme.fontLabel
            font.weight: Font.Medium
        }
    }
}
