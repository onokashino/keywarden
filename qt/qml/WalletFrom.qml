import QtQuick

// С какого адреса идёт операция (перевод, обмен, стейкинг) у сетей со счетами: адрес, его
// метка, путь ключа и остаток. Адресов может быть несколько: список раскрывается на месте.
Column {
    id: view

    property var network: ({})
    // номер адреса, с которого идёт операция
    property int index: 0
    signal picked(int index)

    readonly property var list: (network.addresses || []).filter(a => a.chain === 0)
    readonly property var current: list.find(a => a.index === index) || list[0] || ({})
    readonly property bool several: list.length > 1
    property bool open: false
    onNetworkChanged: open = false

    // первая строка это выбранный адрес, под ней при раскрытии все адреса на выбор
    readonly property var rows: [{ head: true, item: current }].concat(open ? list.map(a => ({ head: false, item: a })) : [])
    function tap(row) {
        if (row.head) {
            if (several)
                open = !open
            return
        }
        open = false
        if (row.item.index !== current.index)
            picked(row.item.index)
    }

    Text {
        topPadding: 16
        bottomPadding: 8
        text: qsTr("С адреса")
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }
    Rectangle {
        width: parent.width
        height: body.height
        clip: true
        // список адресов раскрывается, а не выскакивает
        Behavior on height { enabled: Theme.motion; NumberAnimation { duration: Theme.reveal; easing.type: Easing.OutCubic } }
        radius: Theme.radiusLarge
        color: Theme.surface
        border.color: Theme.border
        Column {
            id: body
            width: parent.width
            Repeater {
                model: view.rows
                Rectangle {
                    id: row
                    required property var modelData
                    required property int index
                    readonly property var item: modelData.item
                    readonly property bool head: modelData.head
                    readonly property bool active: !head || view.several
                    width: body.width
                    height: 52
                    radius: Theme.radiusLarge
                    color: rowHover.hovered && active ? Theme.hover : Theme.clear
                    Behavior on color { ColorAnimation { duration: Theme.fast } }
                    Accessible.role: head ? Accessible.Button : Accessible.RadioButton
                    Accessible.name: (item.label || "") + " " + (item.address || "")
                    HoverHandler { id: rowHover; cursorShape: row.active ? Qt.PointingHandCursor : Qt.ArrowCursor }
                    TapHandler { onTapped: view.tap(row.modelData) }
                    Rectangle { visible: row.index > 0; x: 14; width: parent.width - 28; height: 1; color: Theme.border }
                    Column {
                        x: 14
                        anchors.verticalCenter: parent.verticalCenter
                        width: parent.width - 28 - side.width - 10
                        spacing: 2
                        Text {
                            width: parent.width
                            elide: Text.ElideMiddle
                            text: row.item.address || qsTr("Адрес появится, когда ответит сеть")
                            color: row.item.address ? Theme.text : Theme.muted
                            font.family: Theme.mono
                            font.pixelSize: Theme.fontSmall
                        }
                        Text {
                            width: parent.width
                            elide: Text.ElideRight
                            text: [row.item.label || "", row.item.path || ""].filter(part => part.length > 0).join("  ·  ")
                            color: Theme.muted
                            font.pixelSize: Theme.fontSmall
                        }
                    }
                    Row {
                        id: side
                        anchors.right: parent.right
                        anchors.rightMargin: 12
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 8
                        Text { anchors.verticalCenter: parent.verticalCenter; text: row.item.text || ""; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium }
                        Icon {
                            anchors.verticalCenter: parent.verticalCenter
                            visible: row.head ? view.several : row.item.index === view.current.index
                            name: row.head ? "chevron-right" : "check"
                            size: 14
                            rotation: row.head && view.open ? 90 : 0
                            color: row.head ? Theme.muted : Theme.accent
                        }
                    }
                }
            }
        }
    }
}
