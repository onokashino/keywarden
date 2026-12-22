import QtQuick

// Советы открытому кошельку: что стоит сделать. Предупреждения о Tor и тестовой сети убрать
// нельзя, они уходят вместе с причиной.
Column {
    id: view

    property var advice: []
    // что просит сделать совет: "settings", "seed", "mainnet" или "spend_auth"
    signal acted(string action)

    function reload() { wallet.ask({ cmd: "advice" }, reply => { view.advice = reply.advice || [] }) }

    spacing: 8
    Repeater {
        // сверху один совет: остальные появятся, когда с ним разберутся
        model: view.advice.slice(0, 1)
        Rectangle {
            id: card
            required property var modelData
            readonly property color ink: modelData.warn ? Theme.warn : Theme.accent
            width: view.width
            height: body.height + 20
            radius: Theme.radiusLarge
            color: Qt.alpha(ink, 0.1)
            border.color: Qt.alpha(ink, 0.3)
            Column {
                id: body
                x: 12
                y: 10
                width: parent.width - 24
                spacing: 4
                Item {
                    width: parent.width
                    height: title.height
                    Text {
                        id: title
                        width: parent.width - (dismiss.visible ? 28 : 0)
                        elide: Text.ElideRight
                        text: card.modelData.title
                        color: Theme.text
                        font.pixelSize: Theme.fontLabel
                        font.weight: Font.DemiBold
                    }
                    IconBtn {
                        id: dismiss
                        visible: card.modelData.sticky !== true
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        size: 22
                        icon: "x"
                        tip: qsTr("Больше не показывать")
                        onClicked: wallet.ask({ cmd: "dismiss_advice", id: card.modelData.id }, reply => { view.advice = reply.advice || [] })
                    }
                }
                Text {
                    width: parent.width
                    wrapMode: Text.Wrap
                    text: card.modelData.text
                    color: Theme.muted
                    font.pixelSize: Theme.fontSmall
                }
                Btn {
                    implicitHeight: Theme.controlSmall
                    text: card.modelData.action_text
                    onClicked: view.acted(card.modelData.action)
                }
            }
        }
    }
}
