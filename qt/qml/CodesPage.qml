import QtQuick
import QtQuick.Controls

// Коды 2FA: все коды сразу, карточками. Щелчок или Enter копирует код.
Item {
    id: page

    // страница на экране: только тогда коды обновляются
    property bool shown: false
    onShownChanged: {
        vault.watchCodes(shown, filter.text)
        if (shown) { entrance.play(); filter.forceActiveFocus() }
    }
    Entrance { id: entrance; target: grid }
    // открыть запись целиком (кнопка на карточке)
    signal picked(string id)

    Item {
        id: head
        x: 32
        y: 28
        width: parent.width - 64
        height: 62
        Column {
            spacing: 4
            Text { text: qsTr("Коды 2FA"); color: Theme.text; font.pixelSize: Theme.fontDisplay; font.weight: Font.DemiBold }
            Text {
                text: vault.codeCount + " " + Theme.plural(vault.codeCount, qsTr("запись"), qsTr("записи"), qsTr("записей"))
                      + "  ·  " + qsTr("щелчок копирует код")
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }
        }
        Input {
            id: filter
            anchors.right: parent.right
            width: Math.min(320, parent.width * 0.45)
            leftPadding: 34
            placeholderText: qsTr("Найти код…")
            onTextEdited: vault.watchCodes(true, text)
            Keys.onDownPressed: grid.forceActiveFocus()
            Keys.onEscapePressed: { clear(); vault.watchCodes(true, "") }
            onAccepted: if (grid.count > 0) vault.copy(vault.codes.data(vault.codes.index(0, 0), 257), "totp")
            Icon { x: 11; anchors.verticalCenter: parent.verticalCenter; name: "search" }
        }
    }

    GridView {
        id: grid
        anchors.top: head.bottom
        anchors.topMargin: 10
        anchors.bottom: parent.bottom
        x: 24
        width: parent.width - 40
        clip: true
        // карточки делят ширину поровну: от двух в узком окне до четырёх в широком
        readonly property int columns: Math.max(1, Math.min(4, Math.floor(width / 250)))
        cellWidth: Math.floor(width / columns)
        cellHeight: 124
        model: vault.codes
        boundsBehavior: Flickable.StopAtBounds
        activeFocusOnTab: true
        keyNavigationEnabled: true
        ScrollBar.vertical: ScrollBar {}
        Keys.onReturnPressed: if (currentItem) vault.copy(currentItem.entryId, "totp")
        Accessible.role: Accessible.List
        Accessible.name: qsTr("Коды 2FA")

        delegate: Item {
            id: cell
            required property int index
            required property string entryId
            required property string kind
            required property string title
            required property string username
            required property string code
            required property string next
            required property int remaining
            required property int period
            required property string letter
            required property color tint
            required property string brand
            required property color brandInk
            readonly property bool urgent: remaining <= 5 && code.length > 0
            width: grid.cellWidth
            height: grid.cellHeight
            Accessible.role: Accessible.Button
            Accessible.name: title

            Rectangle {
                id: card
                anchors.fill: parent
                anchors.margins: 6
                radius: Theme.radiusLarge
                color: hover.hovered ? Theme.hover : Theme.surface
                border.color: Theme.border
                Behavior on color { ColorAnimation { duration: Theme.fast } }
                FocusRing { shown: grid.activeFocus && cell.GridView.isCurrentItem; anchors.margins: 0 }
                HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: { grid.currentIndex = cell.index; vault.copy(cell.entryId, "totp") } }

                EntryTile {
                    id: tile
                    x: Theme.inset
                    y: 14
                    size: 28
                    kind: cell.kind
                    letter: cell.letter
                    tint: cell.tint
                    brand: cell.brand
                    brandInk: cell.brandInk
                }
                Column {
                    anchors.left: tile.right
                    anchors.leftMargin: 10
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.inset + 22
                    y: 12
                    spacing: 1
                    Text { width: parent.width; text: cell.title; textFormat: Text.PlainText; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium; elide: Text.ElideRight }
                    Text { width: parent.width; text: cell.username; textFormat: Text.PlainText; color: Theme.muted; font.pixelSize: Theme.fontSmall; elide: Text.ElideRight }
                }
                // перейти к самой записи: появляется при наведении, код при этом не копируется
                Icon {
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.inset
                    y: 16
                    visible: hover.hovered
                    opacity: openHover.hovered ? 1 : 0.55
                    name: "external-link"
                    Accessible.role: Accessible.Button
                    Accessible.name: qsTr("Открыть запись")
                    HoverHandler { id: openHover; cursorShape: Qt.PointingHandCursor }
                    TapHandler { gesturePolicy: TapHandler.ReleaseWithinBounds; onTapped: page.picked(cell.entryId) }
                }
                Text {
                    x: Theme.inset
                    y: 54
                    // код ещё не пришёл: место занято, карточка не прыгает
                    text: cell.code.length > 0 ? cell.code.slice(0, Math.ceil(cell.code.length / 2)) + " " + cell.code.slice(Math.ceil(cell.code.length / 2)) : "··· ···"
                    color: cell.code.length === 0 ? Theme.faint : cell.urgent ? Theme.danger : Theme.text
                    font.pixelSize: Theme.fontDisplay
                    font.weight: Font.DemiBold
                    font.letterSpacing: 1
                }
                Text {
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.inset
                    y: 62
                    // перед сменой показываем следующий код: его уже можно вводить
                    text: cell.urgent && cell.next.length > 0 ? qsTr("далее %1").arg(cell.next) : qsTr("%1 с").arg(Math.max(cell.remaining, 0))
                    color: cell.urgent ? Theme.danger : Theme.muted
                    font.pixelSize: Theme.fontSmall
                }
                Pills {
                    x: Theme.inset
                    y: parent.height - 15
                    width: parent.width - 2 * Theme.inset
                    value: cell.remaining
                    total: cell.period
                    tone: cell.urgent ? Theme.danger : Theme.accent
                }
            }
        }

        Column {
            anchors.centerIn: parent
            visible: grid.count === 0
            spacing: 6
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                text: filter.text.length > 0 ? qsTr("Ничего не найдено") : qsTr("Кодов пока нет")
                color: Theme.text
                font.pixelSize: Theme.fontBody
                font.weight: Font.Medium
            }
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                visible: filter.text.length === 0
                text: qsTr("Добавьте 2FA в запись: меню «⋯» в её карточке")
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }
        }
    }
}
