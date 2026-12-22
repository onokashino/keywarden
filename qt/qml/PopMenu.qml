import QtQuick
import QtQuick.Controls

// Всплывающее меню в цветах окна; пункты это PopItem.
Menu {
    padding: 6
    // меню берёт клавиатуру, первый пункт сразу выбран: стрелки и Enter работают без мыши
    focus: true
    onOpened: currentIndex = 0
    background: Rectangle {
        implicitWidth: 290
        radius: Theme.radiusLarge
        color: Theme.sidebar
        border.color: Theme.border
    }
}
