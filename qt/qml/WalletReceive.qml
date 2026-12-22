import QtQuick
import QtQuick.Controls

// Получение: QR и адрес, а рядом всё, что определяет этот адрес: вид адреса, счёт, путь
// ключа, выбор другого адреса и метка. Повторный приём на тот же адрес связывает
// поступления, поэтому использованный адрес помечен и рядом предложен новый.
Item {
    id: view

    property var network: ({})
    property string address
    property int qrSize: 0
    property string qrCells
    // ссылка на оплату с суммой: с ней QR содержит не только адрес
    readonly property alias link: requestView.link

    // выбрать адрес приёма по номеру (-1: первый свободный)
    signal picked(int index)
    signal nextWanted()
    signal labelWanted(string address, string label)
    signal allWanted()
    signal requestKept()

    readonly property bool many: network.many === true
    readonly property bool watch: network.watch === true
    readonly property var current: (network.addresses || []).find(a => a.address === address) || ({})
    // из чего выбирать: у сетей с обходом свежие адреса приёма, у остальных все заведённые
    readonly property var choices: (network.addresses || [])
        .filter(a => a.chain === 0 && (!many || !a.used || a.address === address)).slice(0, 6)

    component Caption: Text {
        topPadding: 18
        bottomPadding: 8
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }
    // строка карточки: название слева, содержимое справа
    component Line: Item {
        property string name
        default property alias content: side.data
        width: parent.width
        height: Math.max(48, side.height + 16)
        Rectangle { visible: parent.y > 0; width: parent.width; height: 1; color: Theme.border }
        Text { x: 14; anchors.verticalCenter: parent.verticalCenter; text: name; color: Theme.muted; font.pixelSize: Theme.fontLabel }
        Row { id: side; anchors.right: parent.right; anchors.rightMargin: 14; anchors.verticalCenter: parent.verticalCenter; spacing: 6 }
    }
    component Chip: Rectangle {
        id: chip
        property string label
        property bool on: false
        signal tapped()
        width: chipText.implicitWidth + 20
        height: Theme.controlSmall
        radius: Theme.radius
        color: on ? Qt.alpha(Theme.accent, 0.16) : chipHover.hovered ? Theme.hover : Theme.clear
        Behavior on color { ColorAnimation { duration: Theme.fast } }
        border.color: on ? Theme.accent : Theme.border
        Accessible.role: Accessible.RadioButton
        Accessible.name: label
        HoverHandler { id: chipHover; cursorShape: Qt.PointingHandCursor }
        TapHandler { onTapped: chip.tapped() }
        Text { id: chipText; anchors.centerIn: parent; text: chip.label; color: Theme.text; font.pixelSize: Theme.fontSmall }
    }

    Flickable {
        anchors.top: parent.top
        anchors.bottom: foot.top
        anchors.bottomMargin: 8
        width: parent.width
        contentHeight: body.height + 12
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}

        Column {
            id: body
            width: parent.width

            Item { width: 1; height: 12 }
            QrView {
                anchors.horizontalCenter: parent.horizontalCenter
                width: 200
                radius: 16
                size: view.qrSize
                cells: view.qrCells
            }
            Item { width: 1; height: 12 }
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                text: qsTr("Только %1 в сети %2").arg(view.network.symbol || "").arg(view.network.name || "")
                color: Theme.muted
                font.pixelSize: Theme.fontLabel
            }
            Item { width: 1; height: 14 }

            // сам адрес: нажатие копирует; ниже его путь, метка и был ли он уже в деле
            Rectangle {
                width: parent.width
                height: addressBody.height
                radius: Theme.radiusLarge
                color: Theme.surface
                border.color: Theme.border
                Column {
                    id: addressBody
                    width: parent.width
                    Rectangle {
                        width: parent.width
                        height: addressText.implicitHeight + 28
                        radius: Theme.radiusLarge
                        color: addressHover.hovered ? Theme.hover : Theme.clear
                        Behavior on color { ColorAnimation { duration: Theme.fast } }
                        Accessible.role: Accessible.Button
                        Accessible.name: qsTr("Копировать адрес")
                        HoverHandler { id: addressHover; cursorShape: Qt.PointingHandCursor }
                        TapHandler { onTapped: vault.copyText(view.address, false) }
                        Text {
                            id: addressText
                            x: 14
                            y: 14
                            width: parent.width - 28
                            horizontalAlignment: Text.AlignHCenter
                            wrapMode: Text.WrapAnywhere
                            text: view.address.length > 0 ? view.address : qsTr("Адрес появится, когда ответит сеть")
                            color: view.address.length > 0 ? Theme.text : Theme.muted
                            font.family: Theme.mono
                            font.pixelSize: Theme.fontLabel
                        }
                    }
                    Line {
                        visible: view.address.length > 0
                        name: view.current.label || qsTr("без метки")
                        Badge {
                            anchors.verticalCenter: parent.verticalCenter
                            visible: view.many
                            text: view.current.used === true ? qsTr("использован") : qsTr("свободен")
                            tone: view.current.used === true ? Theme.warn : Theme.good
                            fill: Qt.alpha(tone, 0.14)
                        }
                        IconBtn { icon: "pencil"; tip: qsTr("Метка"); onClicked: view.labelWanted(view.address, view.current.label || "") }
                        IconBtn { icon: "copy"; tip: qsTr("Копировать адрес"); onClicked: vault.copyText(view.address, false) }
                    }
                }
            }
            // повторный приём на тот же адрес связывает поступления между собой
            Rectangle {
                visible: view.many && view.current.used === true
                width: parent.width
                height: reuseText.implicitHeight + reuseButton.height + 34
                radius: Theme.radiusLarge
                color: Qt.alpha(Theme.warn, 0.1)
                border.color: Qt.alpha(Theme.warn, 0.3)
                Text {
                    id: reuseText
                    x: 14
                    y: 12
                    width: parent.width - 28
                    wrapMode: Text.Wrap
                    text: qsTr("На этот адрес уже приходили монеты. Ещё один приём свяжет поступления между собой: для нового перевода возьмите новый адрес.")
                    color: Theme.text
                    font.pixelSize: Theme.fontSmall
                }
                Btn {
                    id: reuseButton
                    x: 14
                    anchors.top: reuseText.bottom
                    anchors.topMargin: 10
                    implicitHeight: Theme.controlSmall
                    icon: "plus"
                    text: qsTr("Новый адрес")
                    onClicked: view.nextWanted()
                }
            }

            // какой адрес показать: свежие адреса приёма или заведённые
            Item {
                width: parent.width
                height: choiceCaption.height
                Caption { id: choiceCaption; text: view.many ? qsTr("Свежие адреса") : qsTr("Адреса") }
                Row {
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: 4
                    spacing: 6
                    Btn {
                        implicitHeight: Theme.controlSmall
                        icon: "plus"
                        text: qsTr("Новый адрес")
                        // у наблюдения адреса заданы записью; больше двадцати счетов не держим
                        enabled: view.network.state === "ready" && !view.watch && (view.many || (view.network.count || 1) < 20)
                        onClicked: view.nextWanted()
                    }
                    Btn { implicitHeight: Theme.controlSmall; text: qsTr("Все адреса"); onClicked: view.allWanted() }
                }
            }
            Rectangle {
                visible: view.choices.length > 0
                width: parent.width
                height: choiceRows.height
                radius: Theme.radiusLarge
                color: Theme.surface
                border.color: Theme.border
                Column {
                    id: choiceRows
                    width: parent.width
                    Repeater {
                        model: view.choices
                        Rectangle {
                            id: choice
                            required property var modelData
                            required property int index
                            readonly property bool on: modelData.address === view.address
                            width: choiceRows.width
                            height: 46
                            radius: Theme.radiusLarge
                            color: choiceHover.hovered ? Theme.hover : Theme.clear
                            Behavior on color { ColorAnimation { duration: Theme.fast } }
                            Accessible.role: Accessible.RadioButton
                            Accessible.name: (modelData.label || "") + " " + modelData.address
                            HoverHandler { id: choiceHover; cursorShape: Qt.PointingHandCursor }
                            TapHandler { onTapped: view.picked(choice.modelData.index) }
                            Rectangle { visible: choice.index > 0; x: 14; width: parent.width - 28; height: 1; color: Theme.border }
                            Rectangle {
                                id: mark
                                x: 14
                                anchors.verticalCenter: parent.verticalCenter
                                width: 16
                                height: 16
                                radius: 8
                                color: Theme.clear
                                border.color: choice.on ? Theme.accent : Theme.fieldBorder
                                Rectangle { visible: choice.on; anchors.centerIn: parent; width: 8; height: 8; radius: 4; color: Theme.accent }
                            }
                            Column {
                                anchors.left: mark.right
                                anchors.leftMargin: 12
                                anchors.right: choicePath.left
                                anchors.rightMargin: 10
                                anchors.verticalCenter: parent.verticalCenter
                                spacing: 2
                                Text {
                                    width: parent.width
                                    elide: Text.ElideMiddle
                                    text: choice.modelData.address
                                    color: Theme.text
                                    font.family: Theme.mono
                                    font.pixelSize: Theme.fontSmall
                                }
                                Text {
                                    visible: !!choice.modelData.label
                                    width: parent.width
                                    elide: Text.ElideRight
                                    text: choice.modelData.label || ""
                                    color: Theme.muted
                                    font.pixelSize: Theme.fontSmall
                                }
                            }
                            Text {
                                id: choicePath
                                anchors.right: parent.right
                                anchors.rightMargin: 14
                                anchors.verticalCenter: parent.verticalCenter
                                // у пути адреса свой хвост: приём или сдача и номер
                                text: choice.modelData.path ? "…/" + choice.modelData.path.split("/").slice(-2).join("/") : choice.modelData.text
                                color: Theme.muted
                                font.family: Theme.mono
                                font.pixelSize: Theme.fontSmall
                            }
                        }
                    }
                }
            }

            // откуда берётся адрес: из этих трёх вещей и сид-фразы он выводится однозначно
            Caption { visible: !view.watch; text: qsTr("Путь ключа") }
            Rectangle {
                visible: !view.watch
                width: parent.width
                height: routeRows.height
                radius: Theme.radiusLarge
                color: Theme.surface
                border.color: Theme.border
                Column {
                    id: routeRows
                    width: parent.width
                    Line {
                        visible: view.network.scripts === true
                        name: qsTr("Вид адреса")
                        Repeater {
                            model: [{ id: "segwit", name: "SegWit" }, { id: "nested", name: "Nested SegWit" }, { id: "legacy", name: "Legacy" }]
                            Chip {
                                required property var modelData
                                label: modelData.name
                                on: view.network.script === modelData.id
                                onTapped: { view.picked(-1); wallet.setScript(view.network.id, modelData.id) }
                            }
                        }
                    }
                    Line {
                        name: qsTr("Счёт")
                        Chip { label: "−"; enabled: (view.network.account || 0) > 0; opacity: enabled ? 1 : 0.4; onTapped: { view.picked(-1); wallet.shiftAccount(view.network.id, -1) } }
                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            width: 28
                            horizontalAlignment: Text.AlignHCenter
                            text: view.network.account || 0
                            color: Theme.text
                            font.family: Theme.mono
                            font.pixelSize: Theme.fontLabel
                        }
                        Chip { label: "+"; enabled: (view.network.account || 0) < 99; opacity: enabled ? 1 : 0.4; onTapped: { view.picked(-1); wallet.shiftAccount(view.network.id, 1) } }
                    }
                    Line {
                        name: qsTr("Путь адреса")
                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            text: view.current.path || ("m/" + (view.network.path || ""))
                            color: Theme.text
                            font.family: Theme.mono
                            font.pixelSize: Theme.fontLabel
                        }
                        IconBtn { icon: "copy"; tip: qsTr("Копировать путь"); onClicked: vault.copyText(view.current.path || ("m/" + (view.network.path || "")), false) }
                    }
                }
            }
            Text {
                visible: !view.watch
                width: parent.width
                topPadding: 8
                wrapMode: Text.Wrap
                text: qsTr("Вид адреса и счёт меняют, когда кошелёк перенесён из другой программы и монеты лежат на других адресах. Сами монеты при этом никуда не деваются: меняется то, какие адреса кошелёк показывает.")
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }
            Text {
                visible: view.watch
                width: parent.width
                topPadding: 12
                wrapMode: Text.Wrap
                text: qsTr("Кошелёк для наблюдения: адреса заданы записью, ключей у него нет.")
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }

            Item { width: 1; height: 16 }
            WalletRequest {
                id: requestView
                width: parent.width
                network: view.network
                address: view.address
                onKept: view.requestKept()
            }
        }
    }

    Column {
        id: foot
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 20
        width: parent.width
        spacing: 10
        WideButton { width: parent.width; enabled: view.address.length > 0; opacity: enabled ? 1 : 0.5; text: qsTr("Копировать адрес"); onClicked: vault.copyText(view.address, false) }
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: qsTr("Монеты из другой сети, отправленные на этот адрес, пропадут.")
            color: Theme.faint
            font.pixelSize: Theme.fontSmall
        }
    }
}
