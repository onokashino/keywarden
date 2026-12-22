import QtQuick

// Строка настройки в карточке: название, пояснение и элемент управления справа.
// Вид задаёт `kind`: "toggle" (bool), "number" (целое), "text", "secret" (пароль) или
// "custom" (свои элементы, вложенные в строку). Строки отделяются линиями сами.
Item {
    id: row

    property string title
    property string hint
    property string kind: "toggle"
    property var value
    property string unit
    property string placeholder
    // текст поля для kind "text" и "secret", когда значение не сохраняется сразу
    property alias text: field.text
    default property alias extra: control.data
    signal changed(var value)

    function clear() { field.clear() }

    Accessible.role: kind === "toggle" ? Accessible.CheckBox : Accessible.StaticText
    Accessible.name: title
    Accessible.description: hint
    width: parent ? parent.width : 0
    height: visible ? Math.max(54, labels.height + 22) : 0

    // линия над строкой, кроме первой в карточке
    Rectangle { visible: row.y > 0; x: Theme.inset; width: parent.width - 2 * Theme.inset; height: 1; color: Theme.border }

    Column {
        id: labels
        anchors.left: parent.left
        anchors.leftMargin: Theme.inset
        anchors.right: control.left
        anchors.rightMargin: 16
        anchors.verticalCenter: parent.verticalCenter
        spacing: 3
        Text { width: parent.width; text: row.title; color: Theme.text; font.pixelSize: Theme.fontBody; elide: Text.ElideRight }
        Text {
            width: parent.width
            visible: row.hint.length > 0
            text: row.hint
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
            wrapMode: Text.Wrap
        }
    }

    Row {
        id: control
        anchors.right: parent.right
        anchors.rightMargin: Theme.inset
        anchors.verticalCenter: parent.verticalCenter
        spacing: 8

        // выключатель
        Rectangle {
            visible: row.kind === "toggle"
            width: 38
            height: 22
            radius: 11
            color: row.value ? Theme.accent : Theme.selected
            border.color: row.value ? Theme.accent : Theme.fieldBorder
            FocusRing {}
            activeFocusOnTab: true
            Behavior on color { ColorAnimation { duration: Theme.fast } }
            Keys.onSpacePressed: row.changed(!row.value)
            Rectangle {
                width: 16
                height: 16
                radius: Theme.radius
                y: 3
                x: row.value ? 19 : 3
                color: row.value ? Theme.accentText : Theme.muted
                Behavior on x { NumberAnimation { duration: Theme.fast; easing.type: Easing.OutCubic } }
            }
            HoverHandler { cursorShape: Qt.PointingHandCursor }
            TapHandler { onTapped: row.changed(!row.value) }
        }

        Input {
            id: field
            visible: row.kind === "number" || row.kind === "text" || row.kind === "secret"
            width: row.kind === "number" ? 84 : 280
            horizontalAlignment: row.kind === "number" ? TextInput.AlignRight : TextInput.AlignLeft
            echoMode: row.kind === "secret" ? TextInput.Password : TextInput.Normal
            placeholderText: row.placeholder
            text: row.value === undefined || row.value === null ? "" : String(row.value)
            validator: row.kind === "number" ? whole : null
            // сохраняем по Enter или уходу из поля, а не на каждую букву
            onEditingFinished: {
                if (row.value === undefined)
                    return
                const next = row.kind === "number" ? parseInt(text) : text
                if (row.kind === "number" && isNaN(next)) {
                    text = String(row.value)
                    return
                }
                if (next !== row.value)
                    row.changed(next)
            }
        }
        Text {
            // место под единицу есть у каждого числа: поля стоят в один столбец
            visible: row.kind === "number"
            width: 26
            anchors.verticalCenter: parent.verticalCenter
            text: row.unit
            color: Theme.muted
            font.pixelSize: Theme.fontLabel
        }
    }
    IntValidator { id: whole; bottom: -1; top: 100000 }
}
