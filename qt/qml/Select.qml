import QtQuick
import QtQuick.Controls

// Выпадающий список в том же виде, что поля ввода. Модель: список строк или объектов (textRole).
ComboBox {
    id: select

    implicitHeight: 36
    font.pixelSize: Theme.fontBody
    leftPadding: 11
    rightPadding: 32
    Accessible.name: displayText

    HoverHandler { cursorShape: Qt.PointingHandCursor }

    contentItem: Text {
        text: select.displayText
        color: Theme.text
        font: select.font
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }
    indicator: Icon {
        x: select.width - width - 10
        y: (select.height - height) / 2
        name: "chevrons-up-down"
        size: 14
    }
    background: Rectangle {
        radius: Theme.radius
        color: Theme.field
        border.color: select.activeFocus || select.popup.visible ? Theme.accent : Theme.fieldBorder
    }
    delegate: ItemDelegate {
        id: option
        required property var modelData
        required property int index
        width: ListView.view.width
        height: Theme.control
        highlighted: select.highlightedIndex === index
        HoverHandler { cursorShape: Qt.PointingHandCursor }
        contentItem: Text {
            // у папок есть имя и глубина: в списке они идут деревом, а в поле виден полный путь
            leftPadding: (option.modelData.depth || 0) * 14
            text: option.modelData.name !== undefined ? option.modelData.name
                : select.textRole ? option.modelData[select.textRole] : option.modelData
            color: Theme.text
            font.pixelSize: Theme.fontLabel
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }
        background: Rectangle { radius: Theme.radiusSmall; color: option.highlighted ? Theme.selected : Theme.clear }
    }
    popup: Popup {
        y: select.height + 4
        width: Math.max(select.width, 200)
        padding: 6
        implicitHeight: Math.min(options.contentHeight + 12, 320)
        contentItem: ListView {
            id: options
            clip: true
            model: select.delegateModel
            currentIndex: select.highlightedIndex
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: ScrollBar {}
        }
        background: Rectangle { radius: Theme.radiusLarge; color: Theme.sidebar; border.color: Theme.border }
    }
}
