import QtQuick
import QtQuick.Controls

// Поле ввода в цветах окна.
TextField {
    id: input
    color: Theme.text
    placeholderTextColor: Theme.faint
    selectionColor: Theme.accent
    selectedTextColor: Theme.accentText
    font.pixelSize: Theme.fontBody
    leftPadding: 11
    rightPadding: 11
    topPadding: 8
    bottomPadding: 8
    background: Rectangle {
        radius: Theme.radius
        color: Theme.field
        border.color: input.activeFocus ? Theme.accent : Theme.fieldBorder
    }
}
