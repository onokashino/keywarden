import QtQuick
import QtQuick.Controls

// Подсказка к кнопке без подписи, в цветах окна.
ToolTip {
    id: tip
    delay: 500
    padding: 6
    leftPadding: 9
    rightPadding: 9
    contentItem: Text { text: tip.text; color: Theme.text; font.pixelSize: Theme.fontSmall }
    background: Rectangle { radius: Theme.radiusSmall; color: Theme.selected; border.color: Theme.border }
}
