import QtQuick
import QtQuick.Controls

// Запрос на оплату: сумма попадает в QR вместе с адресом. Сохранённые запросы помнят свой
// адрес, и по нему видно, оплатили ли их.
Column {
    id: view

    property var network: ({})
    property string address
    // ссылка на оплату с суммой; пусто: в QR просто адрес
    property string link
    property var requests: []
    property bool asking: false
    signal kept()

    readonly property bool many: network.many === true

    function reload() {
        if (!network.id)
            return
        wallet.ask({ cmd: "requests", coin: network.id }, reply => { view.requests = reply.requests || [] })
    }
    function relink() {
        if (!asking || amount.text.trim().length === 0) {
            link = ""
            return
        }
        const asked = address
        wallet.ask({ cmd: "payment_link", coin: network.id, address: address, amount: amount.text.trim() }, reply => {
            // пока шёл ответ, адрес могли сменить
            if (asked === view.address)
                view.link = reply.link || ""
        })
    }
    function close() {
        asking = false
        amount.clear()
        link = ""
    }
    onAddressChanged: relink()
    onNetworkChanged: { close(); reload() }
    onVisibleChanged: if (visible) reload()

    Btn {
        // у TRON ссылок на оплату с суммой нет
        visible: !view.asking && view.network.id !== "tron" && view.address.length > 0
        anchors.horizontalCenter: parent.horizontalCenter
        implicitHeight: Theme.controlSmall
        icon: "qr-code"
        text: qsTr("Запросить сумму")
        onClicked: { view.asking = true; amount.forceActiveFocus() }
    }
    Column {
        visible: view.asking
        width: parent.width
        spacing: 8
        Row {
            width: parent.width
            spacing: 8
            Input {
                id: amount
                width: parent.width - closeButton.width - 8
                rightPadding: amountSuffix.implicitWidth + 22
                placeholderText: qsTr("Сумма в запросе")
                onTextEdited: view.relink()
                Text {
                    id: amountSuffix
                    anchors.right: parent.right
                    anchors.rightMargin: 11
                    anchors.verticalCenter: parent.verticalCenter
                    text: view.network.symbol || ""
                    color: Theme.muted
                    font.pixelSize: Theme.fontLabel
                }
            }
            IconBtn { id: closeButton; anchors.verticalCenter: parent.verticalCenter; icon: "x"; tip: qsTr("Убрать сумму"); onClicked: view.close() }
        }
        Row {
            visible: view.link.length > 0
            spacing: 8
            Btn { implicitHeight: Theme.controlSmall; icon: "copy"; text: qsTr("Скопировать ссылку"); onClicked: vault.copyText(view.link, false) }
            Btn {
                // у сетей с постоянным адресом запросы не различить: сохранять нечего
                visible: view.many
                implicitHeight: Theme.controlSmall
                text: qsTr("Сохранить запрос")
                onClicked: wallet.ask({ cmd: "keep_request", coin: view.network.id, address: view.address, amount: amount.text.trim() }, reply => {
                    if (reply.error !== undefined)
                        return
                    view.requests = reply.requests || []
                    view.close()
                    view.kept()
                })
            }
        }
        Text {
            width: parent.width
            wrapMode: Text.Wrap
            text: view.link.length > 0 ? qsTr("QR теперь содержит адрес и сумму: отправителю останется подтвердить.")
                                       : qsTr("Введите сумму: она попадёт в QR вместе с адресом.")
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
        }
    }

    Text {
        visible: view.requests.length > 0
        topPadding: 20
        bottomPadding: 4
        text: qsTr("Запросы на оплату")
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }
    Text {
        visible: view.requests.length > 0
        width: parent.width
        bottomPadding: 8
        wrapMode: Text.Wrap
        text: qsTr("У каждого запроса свой адрес. Статус считается по тому, что лежит на адресе сейчас.")
        color: Theme.muted
        font.pixelSize: Theme.fontSmall
    }
    Repeater {
        model: view.requests
        Rectangle {
            id: row
            required property var modelData
            width: view.width
            height: 48
            radius: Theme.radiusRow
            color: rowHover.hovered ? Theme.hover : Theme.clear
            Behavior on color { ColorAnimation { duration: Theme.fast } }
            Accessible.role: Accessible.ListItem
            Accessible.name: modelData.amount + " " + modelData.status_text
            HoverHandler { id: rowHover; cursorShape: Qt.PointingHandCursor }
            // нажатие копирует адрес запроса
            TapHandler { onTapped: vault.copyText(row.modelData.address, false) }
            Column {
                x: 10
                anchors.verticalCenter: parent.verticalCenter
                width: parent.width - side.width - 30
                spacing: 2
                Text { text: row.modelData.amount; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium }
                Text {
                    width: parent.width
                    elide: Text.ElideMiddle
                    text: row.modelData.when + "  ·  " + row.modelData.address
                    color: Theme.muted
                    font.pixelSize: Theme.fontSmall
                }
            }
            Row {
                id: side
                anchors.right: parent.right
                anchors.rightMargin: 6
                anchors.verticalCenter: parent.verticalCenter
                spacing: 6
                Badge {
                    anchors.verticalCenter: parent.verticalCenter
                    text: row.modelData.status_text
                    tone: row.modelData.status === "paid" ? Theme.good : row.modelData.status === "less" ? Theme.warn : Theme.muted
                }
                IconBtn {
                    icon: "x"
                    tip: qsTr("Убрать запрос")
                    onClicked: wallet.ask({ cmd: "drop_request", coin: view.network.id, address: row.modelData.address },
                                          reply => { view.requests = reply.requests || [] })
                }
            }
        }
    }
}
