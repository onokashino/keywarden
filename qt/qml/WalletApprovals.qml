import QtQuick

// Разрешения тратить токены: каким контрактам адрес позволил забирать свои токены.
// Отзыв подписывает Keywarden, как любой перевод.
Column {
    id: page
    required property var window
    required property var network
    readonly property var data: wallet.approvals.coin === network.id ? wallet.approvals : ({})
    readonly property var items: data.items || []
    readonly property bool loading: data.loading === true
    // список спрашивается, когда вкладка открыта: это десятки запросов к сети
    readonly property bool wanted: visible && network.state === "ready"
    onWantedChanged: if (wanted && data.items === undefined && !loading) wallet.loadApprovals(network.id, 0)
    spacing: 0

    Text {
        width: parent.width
        bottomPadding: 12
        wrapMode: Text.Wrap
        text: qsTr("Разрешение остаётся и после обмена. Если контракт взломают, он заберёт токены без вашей подписи. Отзовите то, чем больше не пользуетесь.")
        color: Theme.muted
        font.pixelSize: Theme.fontSmall
    }
    Row {
        width: parent.width
        spacing: 8
        Input {
            id: spender
            width: parent.width - check.width - refresh.width - 16
            font.pixelSize: Theme.fontLabel
            font.family: Theme.mono
            placeholderText: qsTr("Адрес контракта, которому вы давали разрешение")
            onAccepted: check.clicked()
        }
        Btn {
            id: check
            icon: "plus"
            text: qsTr("Проверять")
            enabled: spender.text.trim().length > 0
            onClicked: { wallet.watchSpender(page.network.id, spender.text.trim(), true); spender.clear() }
        }
        Btn {
            id: refresh
            icon: "refresh-cw"
            text: qsTr("Обновить")
            enabled: !page.loading
            onClicked: wallet.loadApprovals(page.network.id, 0)
        }
    }
    Text {
        visible: page.items.length === 0
        width: parent.width
        topPadding: 16
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
        text: page.loading ? qsTr("Спрашиваем сеть…")
            : page.data.error ? page.data.error
            : page.data.items !== undefined ? qsTr("Разрешений нет: ни известные роутеры обмена, ни вписанные контракты не могут тратить ваши токены")
            : ""
        color: page.data.error ? Theme.danger : Theme.muted
        font.pixelSize: Theme.fontLabel
    }
    Text {
        visible: (page.data.failed || 0) > 0 && !page.loading
        width: parent.width
        topPadding: 8
        wrapMode: Text.Wrap
        text: qsTr("Часть разрешений сеть не отдала: %1. Нажмите «Обновить»").arg(page.data.failed || 0)
        color: Theme.warn
        font.pixelSize: Theme.fontSmall
    }
    Item { width: 1; height: 8 }
    Repeater {
        model: page.items
        Item {
            id: row
            required property var modelData
            width: page.width
            height: page.window.rowHeight
            EntryTile {
                id: tile
                x: 10
                anchors.verticalCenter: parent.verticalCenter
                round: true
                size: page.window.coinSize
                kind: "login"
                letter: row.modelData.symbol[0] || "?"
                tint: vault.entries.tintOf(row.modelData.symbol)
            }
            Column {
                anchors.left: tile.right
                anchors.leftMargin: 12
                anchors.right: side.left
                anchors.rightMargin: 8
                anchors.verticalCenter: parent.verticalCenter
                spacing: 2
                Text {
                    width: parent.width
                    textFormat: Text.PlainText
                    text: row.modelData.symbol + "  →  " + (row.modelData.name || qsTr("ваш контракт"))
                    color: Theme.text
                    font.pixelSize: Theme.fontBody
                    font.weight: Font.Medium
                    elide: Text.ElideRight
                }
                Text {
                    width: parent.width
                    textFormat: Text.PlainText
                    text: row.modelData.spender
                    color: Theme.muted
                    font.family: Theme.mono
                    font.pixelSize: Theme.fontSmall
                    elide: Text.ElideMiddle
                }
            }
            Row {
                id: side
                anchors.right: parent.right
                anchors.rightMargin: 4
                anchors.verticalCenter: parent.verticalCenter
                spacing: 8
                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    textFormat: Text.PlainText
                    text: row.modelData.amount
                    color: row.modelData.unlimited ? Theme.danger : Theme.text
                    font.pixelSize: Theme.fontLabel
                    font.weight: row.modelData.unlimited ? Font.DemiBold : Font.Normal
                }
                Btn {
                    anchors.verticalCenter: parent.verticalCenter
                    implicitHeight: Theme.controlSmall
                    danger: true
                    visible: page.network.watch !== true
                    text: qsTr("Отозвать")
                    onClicked: {
                        page.window.screen = "send"
                        wallet.revokeApproval(page.network.id, 0, row.modelData.token, row.modelData.spender)
                    }
                }
                IconBtn {
                    anchors.verticalCenter: parent.verticalCenter
                    visible: !row.modelData.name
                    icon: "trash"
                    tip: qsTr("Больше не проверять этот контракт")
                    onClicked: wallet.watchSpender(page.network.id, row.modelData.spender, false)
                }
            }
        }
    }
}
