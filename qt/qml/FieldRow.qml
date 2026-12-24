import QtQuick

// Поле записи в карточке: подпись, значение, копирование щелчком или Enter.
// В узкой карточке подпись встаёт над значением.
Item {
    id: row

    property string label
    property string value
    property bool hidden: false
    property bool secret: false
    property bool first: false
    property bool last: false
    readonly property bool compact: width < 440
    // значение это адрес сайта: рядом с копированием есть «открыть»
    readonly property bool link: !hidden && /^https?:\/\//.test(value)
    // для рамки фокуса
    readonly property int radius: 0
    signal copied()

    height: compact ? name.implicitHeight + text.implicitHeight + 26 : Math.max(46, text.implicitHeight + 26)
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: qsTr("Скопировать: %1").arg(label)
    Keys.onReturnPressed: copied()
    Keys.onSpacePressed: copied()

    RowFill {
        first: row.first
        last: row.last
        color: hover.hovered ? Theme.hover : Theme.clear
        Behavior on color { ColorAnimation { duration: Theme.fast } }
    }
    FocusRing { anchors.margins: 3; radius: Theme.radius }
    HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
    TapHandler { onTapped: row.copied() }

    Text {
        id: name
        x: Theme.inset
        y: row.compact ? 10 : (row.height - height) / 2
        width: row.compact ? row.width - 2 * Theme.inset : 150
        text: row.label
        textFormat: Text.PlainText
        color: Theme.muted
        font.pixelSize: row.compact ? Theme.fontSmall : Theme.fontBody
        elide: Text.ElideRight
    }
    Text {
        id: text
        x: row.compact ? Theme.inset : 176
        y: row.compact ? name.y + name.implicitHeight + 4 : (row.height - height) / 2
        width: row.width - x - tools.width - Theme.inset - 8
        text: row.hidden ? "••••••••••" : row.value
        textFormat: Text.PlainText
        color: Theme.text
        font.pixelSize: Theme.fontBody
        font.family: row.secret && !row.hidden ? Theme.mono : Qt.application.font.family
        // длинное значение переносится по словам, не по буквам; адрес и скрытое идут одной строкой
        wrapMode: row.link || row.hidden ? Text.NoWrap : Text.WrapAtWordBoundaryOrAnywhere
        maximumLineCount: 3
        elide: row.link ? Text.ElideMiddle : Text.ElideRight
    }
    Row {
        id: tools
        anchors.right: parent.right
        anchors.rightMargin: Theme.inset
        anchors.verticalCenter: parent.verticalCenter
        spacing: 14
        Icon {
            visible: row.link
            opacity: openHover.hovered ? 1 : 0.55
            name: "external-link"
            Accessible.role: Accessible.Button
            Accessible.name: qsTr("Открыть сайт")
            HoverHandler { id: openHover; cursorShape: Qt.PointingHandCursor }
            TapHandler { onTapped: Qt.openUrlExternally(row.value) }
        }
        // копирование видно всегда, чтобы действие не было скрытым
        Icon { opacity: hover.hovered || row.activeFocus ? 1 : 0.55; name: "copy" }
    }
    Rectangle {
        visible: !row.last
        anchors.bottom: parent.bottom
        x: Theme.inset
        width: parent.width - 2 * Theme.inset
        height: 1
        color: Theme.border
    }
}
