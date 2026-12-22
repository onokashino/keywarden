import QtQuick
import QtQuick.Controls

// Что о кошельке видно со стороны: какие адреса блокчейн связал между собой и граф потока
// монет. Так кошелёк видит посторонний, у которого есть только блокчейн.
Column {
    id: view

    property var network: ({})
    // "", "loading", "ready" или "failed"
    property string step
    property string error
    property var links: ({})

    readonly property var nodes: links.nodes || []
    readonly property var edges: links.edges || []
    readonly property var groupTones: [Theme.accent, Theme.good, "#5aa7e0", "#d07ad0", "#e08a5a"]

    // клетка графа и плашка узла в ней
    readonly property int cellWidth: 232
    readonly property int cellHeight: 48
    readonly property int nodeWidth: 196
    readonly property int nodeHeight: 34

    function load() {
        step = "loading"
        error = ""
        const asked = network.id
        wallet.ask({ cmd: "links", coin: asked }, reply => {
            if (asked !== view.network.id)
                return
            if (reply.error !== undefined) {
                view.error = reply.error
                view.step = "failed"
            } else {
                view.links = reply
                view.step = "ready"
                wires.requestPaint()
            }
        })
    }
    // связи считаются по операциям: ждём, пока они загрузятся
    readonly property bool wanted: visible && network.activity_state === "ready"
    onWantedChanged: if (wanted) load()
    onNetworkChanged: { step = ""; links = ({}) }

    function tone(node) {
        if (node.kind === "spend")
            return node.warn ? Theme.warn : Theme.muted
        if (node.kind === "out")
            return node.own ? Theme.accent : Theme.border
        return node.group !== null && node.group !== undefined ? groupTones[node.group % groupTones.length] : Theme.muted
    }

    component Caption: Text {
        topPadding: 16
        bottomPadding: 8
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }
    component Fact: Item {
        property string name
        property string value
        property string note
        width: parent.width
        height: factText.height + 20
        Rectangle { visible: parent.y > 0; width: parent.width; height: 1; color: Theme.border }
        Text { x: 14; y: 10; text: name; color: Theme.muted; font.pixelSize: Theme.fontLabel }
        Column {
            id: factText
            anchors.right: parent.right
            anchors.rightMargin: 14
            y: 10
            width: parent.width * 0.64
            spacing: 2
            Text { width: parent.width; horizontalAlignment: Text.AlignRight; text: value; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium }
            Text { width: parent.width; horizontalAlignment: Text.AlignRight; wrapMode: Text.Wrap; text: note; color: Theme.muted; font.pixelSize: Theme.fontSmall }
        }
    }

    Text {
        visible: view.step !== "ready"
        width: parent.width
        topPadding: 8
        wrapMode: Text.Wrap
        text: view.step === "failed" ? view.error
            : view.network.activity_state === "off" || view.network.activity_state === "failed" ? (view.network.activity_error || "")
            : qsTr("Спрашиваем сеть о транзакциях…")
        color: view.step === "failed" ? Theme.danger : Theme.muted
        font.pixelSize: Theme.fontLabel
    }

    Column {
        visible: view.step === "ready"
        width: parent.width

        Text {
            width: parent.width
            wrapMode: Text.Wrap
            text: qsTr("Блокчейн открыт: по нему видно, какие адреса тратились вместе, а значит, принадлежат одному человеку.")
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
        }
        Item { width: 1; height: 10 }
        Rectangle {
            width: parent.width
            height: facts.height
            radius: Theme.radiusLarge
            color: Theme.surface
            border.color: Theme.border
            Column {
                id: facts
                width: parent.width
                Fact {
                    name: qsTr("Сами по себе")
                    value: qsTr("адресов: %1").arg((view.links.alone || []).length)
                    note: qsTr("Поступления, которые ещё не тратились вместе с другими: связать их с остальными нельзя")
                }
                Fact {
                    name: qsTr("Связаны")
                    value: (view.links.groups || 0) === 0 ? qsTr("групп нет")
                        : qsTr("групп: %1, в самой большой адресов: %2").arg(view.links.groups).arg(view.links.largest)
                    note: qsTr("Внутри группы наблюдатель считает все адреса вашими")
                }
                Repeater {
                    model: view.links.reused || []
                    Fact {
                        required property var modelData
                        name: qsTr("Повтор")
                        value: modelData.place
                        note: qsTr("Адрес принимал раз: %1. Все эти поступления связаны между собой").arg(modelData.times)
                    }
                }
            }
        }

        Caption { text: qsTr("Граф связей") }
        Text {
            width: parent.width
            bottomPadding: 8
            wrapMode: Text.Wrap
            text: view.nodes.length === 0 ? qsTr("Трат ещё не было: адреса кошелька ни с чем не связаны.")
                : qsTr("Деньги текут слева направо: адрес, трата, получатель или остаток. Холст двигается перетаскиванием.")
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
        }
        Rectangle {
            visible: view.nodes.length > 0
            width: parent.width
            height: Math.min(420, canvas.contentHeight + 2)
            radius: Theme.radiusLarge
            color: Theme.surface
            border.color: Theme.border
            clip: true
            Flickable {
                id: canvas
                anchors.fill: parent
                anchors.margins: 1
                contentWidth: (view.links.cols || 0) * view.cellWidth + 24
                contentHeight: (view.links.rows || 0) * view.cellHeight + 24
                boundsBehavior: Flickable.StopAtBounds
                ScrollBar.horizontal: ScrollBar {}
                ScrollBar.vertical: ScrollBar {}
                // связи: от правого края узла к левому краю следующего, плавной кривой
                Canvas {
                    id: wires
                    width: canvas.contentWidth
                    height: canvas.contentHeight
                    onPaint: {
                        const ctx = getContext("2d")
                        ctx.reset()
                        ctx.lineWidth = 1.5
                        for (const edge of view.edges) {
                            const from = view.nodes[edge.from], to = view.nodes[edge.to]
                            if (!from || !to)
                                continue
                            const ax = 12 + from.col * view.cellWidth + view.nodeWidth
                            const ay = 12 + from.row * view.cellHeight + view.nodeHeight / 2
                            const bx = 12 + to.col * view.cellWidth
                            const by = 12 + to.row * view.cellHeight + view.nodeHeight / 2
                            ctx.strokeStyle = Qt.alpha(edge.warn ? Theme.warn : Theme.muted, 0.7)
                            ctx.beginPath()
                            ctx.moveTo(ax, ay)
                            ctx.bezierCurveTo(ax + 18, ay, bx - 18, by, bx, by)
                            ctx.stroke()
                        }
                    }
                }
                Repeater {
                    model: view.nodes
                    Rectangle {
                        id: node
                        required property var modelData
                        readonly property color ink: view.tone(modelData)
                        x: 12 + modelData.col * view.cellWidth
                        y: 12 + modelData.row * view.cellHeight
                        width: view.nodeWidth
                        height: view.nodeHeight
                        radius: Theme.radiusRow
                        color: modelData.kind === "spend" ? Qt.alpha(ink, modelData.warn ? 0.14 : 0.06)
                             : modelData.own === true ? Qt.alpha(ink, 0.14) : Theme.field
                        border.color: Qt.alpha(ink, 0.6)
                        Rectangle {
                            id: dot
                            visible: node.modelData.kind === "address"
                            x: 9
                            anchors.verticalCenter: parent.verticalCenter
                            width: 8
                            height: 8
                            radius: 4
                            color: node.ink
                        }
                        Text {
                            anchors.left: parent.left
                            anchors.leftMargin: dot.visible ? 24 : 10
                            anchors.right: nodeSide.left
                            anchors.rightMargin: 6
                            anchors.verticalCenter: parent.verticalCenter
                            elide: Text.ElideRight
                            text: node.modelData.title
                            color: Theme.text
                            font.pixelSize: Theme.fontSmall
                        }
                        Text {
                            id: nodeSide
                            anchors.right: parent.right
                            anchors.rightMargin: 9
                            anchors.verticalCenter: parent.verticalCenter
                            text: node.modelData.side || ""
                            color: node.modelData.warn === true ? Theme.warn : Theme.muted
                            font.pixelSize: Theme.fontSmall
                            font.weight: node.modelData.warn === true ? Font.DemiBold : Font.Normal
                        }
                    }
                }
            }
        }
        Text {
            visible: view.edges.some(edge => edge.warn)
            width: parent.width
            topPadding: 8
            wrapMode: Text.Wrap
            text: qsTr("Жёлтая трата взяла монеты с нескольких адресов: для наблюдателя они теперь один владелец.")
            color: Theme.warn
            font.pixelSize: Theme.fontSmall
        }
        Text {
            visible: (view.links.alone || []).length > 0
            width: parent.width
            topPadding: 8
            wrapMode: Text.Wrap
            text: qsTr("Ни с чем не связаны: %1").arg((view.links.alone || []).join(", "))
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
        }

        Caption { text: qsTr("Как это читать") }
        Rectangle {
            width: parent.width
            height: guide.height
            radius: Theme.radiusLarge
            color: Theme.surface
            border.color: Theme.border
            Column {
                id: guide
                width: parent.width
                Fact { name: qsTr("Связь появляется"); note: qsTr("когда одна трата берёт монеты сразу с нескольких адресов: подписать её мог только их общий владелец") }
                Fact { name: qsTr("Связь продолжается"); note: qsTr("через сдачу: остаток возвращается на ваш новый адрес, и он наследует всё, что известно о прежних") }
                Fact { name: qsTr("Связь обрывается"); note: qsTr("когда монеты ушли получателю целиком, без сдачи: дальше это уже его история, не ваша") }
                Fact { name: qsTr("Свой кошелёк"); note: qsTr("перевод в другой свой кошелёк для наблюдателя обычный платёж: он связывает оба кошелька одной транзакцией") }
                Fact { name: qsTr("Как не связывать"); note: qsTr("тратить с одного адреса за раз и не принимать на один адрес дважды") }
            }
        }
        Item { width: 1; height: 16 }
    }
}
