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
    leftPadding: Theme.system ? 15 : 11
    rightPadding: Theme.system ? 15 : 11
    topPadding: Theme.fieldPad
    bottomPadding: Theme.fieldPad
    background: Rectangle {
        radius: Theme.radius
        color: Theme.field
        border.color: input.activeFocus ? Qt.alpha(Theme.accent, 0.9) : Theme.fieldBorder
    }
}
