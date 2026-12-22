import QtQuick
import QtQuick.Controls

// Поиск по всему кошельку: кошельки, сети, свои адреса с метками и адресаты. Ищет по тому,
// что окно уже знает: сеть ради поиска не спрашивается.
Popup {
    id: search

    property var contacts: []
    property int at: 0
    // что выбрано: kind "wallet", "network", "address" или "contact" и его данные
    signal picked(var hit)

    readonly property var hits: {
        const query = field.text.trim().toLowerCase()
        const fits = text => query.length === 0 || String(text).toLowerCase().includes(query)
        const found = []
        for (const item of wallet.wallets)
            if (fits(item.title))
                found.push({ kind: "wallet", group: qsTr("Кошельки"), title: item.title, note: "", id: item.id })
        for (const net of wallet.networks)
            if (fits(net.name + " " + net.symbol))
                found.push({ kind: "network", group: qsTr("Сети"), title: net.name, note: net.text || "", coin: net.id })
        // адреса и адресаты ищутся только по непустому запросу: иначе их слишком много
        if (query.length > 0) {
            for (const net of wallet.networks)
                for (const a of net.addresses || [])
                    if (fits(a.address + " " + (a.label || "")))
                        found.push({ kind: "address", group: qsTr("Адреса"), title: a.label || net.name, note: a.address, coin: net.id, address: a.address })
            for (const c of contacts)
                if (fits(c.name + " " + c.address))
                    found.push({ kind: "contact", group: qsTr("Адресаты"), title: c.name, note: c.address, address: c.address })
        }
        return found.slice(0, 40)
    }
    onHitsChanged: at = Math.min(at, Math.max(0, hits.length - 1))

    function go(index) {
        const hit = hits[index]
        if (!hit)
            return
        close()
        picked(hit)
    }

    modal: true
    focus: true
    width: Math.min(560, parent.width - 48)
    x: (parent.width - width) / 2
    y: 72
    padding: 0
    // последняя строка не упирается в скруглённый низ
    bottomPadding: 6
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
    onOpened: {
        field.clear()
        at = 0
        field.forceActiveFocus()
        wallet.ask({ cmd: "all_contacts" }, reply => { search.contacts = reply.contacts || [] })
    }
    enter: Transition {
        enabled: Theme.motion
        ParallelAnimation {
            NumberAnimation { property: "opacity"; from: 0; to: 1; duration: Theme.fast }
            NumberAnimation { property: "y"; from: 56; to: 72; duration: Theme.reveal + 60; easing.type: Easing.OutBack; easing.overshoot: 1.3 }
            NumberAnimation { property: "scale"; from: 0.97; to: 1; duration: Theme.reveal; easing.type: Easing.OutCubic }
        }
    }
    background: Rectangle { radius: Theme.radiusLarge; color: Theme.sidebar; border.color: Theme.border }

    contentItem: Column {
        spacing: 0
        Item {
            width: parent.width
            height: 52
            Icon { x: 16; anchors.verticalCenter: parent.verticalCenter; name: "search"; color: Theme.muted }
            TextField {
                id: field
                anchors.left: parent.left
                anchors.leftMargin: 42
                anchors.right: parent.right
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                placeholderText: qsTr("Кошелёк, сеть, адрес, метка или адресат")
                placeholderTextColor: Theme.faint
                color: Theme.text
                font.pixelSize: Theme.fontBody
                background: Item {}
                Keys.onDownPressed: if (search.hits.length > 0) search.at = (search.at + 1) % search.hits.length
                Keys.onUpPressed: if (search.hits.length > 0) search.at = (search.at + search.hits.length - 1) % search.hits.length
                onAccepted: search.go(search.at)
            }
        }
        Rectangle { width: parent.width; height: 1; color: Theme.border }
        Text {
            visible: search.hits.length === 0
            width: parent.width
            topPadding: 18
            bottomPadding: 18
            horizontalAlignment: Text.AlignHCenter
            text: qsTr("Ничего не нашлось")
            color: Theme.muted
            font.pixelSize: Theme.fontLabel
        }
        ListView {
            id: list
            visible: search.hits.length > 0
            width: parent.width
            height: Math.min(contentHeight, 380)
            clip: true
            model: search.hits
            currentIndex: search.at
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: ScrollBar {}
            // строки идут группами: заголовок ставится там, где меняется вид находки
            section.property: "group"
            section.delegate: Text {
                required property string section
                leftPadding: 16
                topPadding: 10
                bottomPadding: 4
                text: section
                color: Theme.faint
                font.pixelSize: Theme.fontSmall
            }
            delegate: Rectangle {
                id: row
                required property var modelData
                required property int index
                width: list.width
                height: 40
                color: index === search.at ? Theme.selected : rowHover.hovered ? Theme.hover : Theme.clear
                Behavior on color { ColorAnimation { duration: Theme.fast } }
                Accessible.role: Accessible.ListItem
                Accessible.name: modelData.title
                HoverHandler { id: rowHover; cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: search.go(row.index) }
                Text {
                    id: rowTitle
                    x: 16
                    anchors.verticalCenter: parent.verticalCenter
                    width: Math.min(implicitWidth, parent.width * 0.45)
                    elide: Text.ElideRight
                    text: row.modelData.title
                    color: Theme.text
                    font.pixelSize: Theme.fontLabel
                }
                Text {
                    anchors.left: rowTitle.right
                    anchors.leftMargin: 12
                    anchors.right: parent.right
                    anchors.rightMargin: 16
                    anchors.verticalCenter: parent.verticalCenter
                    horizontalAlignment: Text.AlignRight
                    elide: Text.ElideMiddle
                    text: row.modelData.note
                    color: Theme.muted
                    font.family: row.modelData.kind === "network" ? Qt.application.font.family : Theme.mono
                    font.pixelSize: Theme.fontSmall
                }
            }
        }
    }
}
