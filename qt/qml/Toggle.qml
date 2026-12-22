import QtQuick

// Флажок с подписью.
Row {
    id: toggle

    property bool checked: false
    property string text
    signal toggled()

    spacing: 8
    activeFocusOnTab: true
    Accessible.role: Accessible.CheckBox
    Accessible.name: text
    Accessible.checked: checked
    Keys.onSpacePressed: flip()
    function flip() { checked = !checked; toggled() }
    HoverHandler { cursorShape: Qt.PointingHandCursor }

    Rectangle {
        width: 18
        height: 18
        radius: Theme.radiusSmall
        anchors.verticalCenter: parent.verticalCenter
        color: toggle.checked ? Theme.accent : Theme.surface
        border.color: toggle.checked ? Theme.accent : Theme.fieldBorder
        FocusRing { target: toggle }
        Icon { anchors.centerIn: parent; visible: toggle.checked; name: "check"; color: Theme.accentText; size: 13 }
        TapHandler { onTapped: toggle.flip() }
    }
    Text {
        anchors.verticalCenter: parent.verticalCenter
        text: toggle.text
        color: Theme.text
        font.pixelSize: Theme.fontLabel
        TapHandler { onTapped: toggle.flip() }
    }
}
