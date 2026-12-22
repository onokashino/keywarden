import QtQuick
import QtQuick.Controls

// Стейкинг. TRON: ресурсы адреса, заморозка TRX, голоса и награда. Solana: свои счета
// стейка и валидаторы. Каждую операцию Keywarden покажет в своём окне перед подписью.
Item {
    id: view

    property var network: ({})
    property int fromIndex: 0
    // человек выбрал другой адрес
    signal fromPicked(int index)
    // операция только что ушла в сеть: в блок она попадёт через несколько секунд
    property bool settle: false

    readonly property var staking: wallet.staking
    readonly property bool tron: staking.kind === "tron"
    readonly property bool sol: staking.kind === "sol"
    readonly property var voting: staking.voting || ({})
    // наблюдению подписывать нечем
    readonly property bool canSign: network.watch !== true
    // ради чего заморозка: энергия или пропускная способность
    property bool energy: true

    function open() {
        wallet.loadStake(network.id, fromIndex, false)
        if (settle)
            later.restart()
        settle = false
    }
    Timer { id: later; interval: 5000; onTriggered: if (view.visible) wallet.loadStake(view.network.id, view.fromIndex, true) }

    component Caption: Text {
        topPadding: 16
        bottomPadding: 8
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }
    // строка карточки: название слева, значение и пояснение справа
    component Line: Item {
        property string name
        property string value
        property string note
        // пояснение это адрес: одной строкой, середина сокращается
        property bool address: false
        default property alias extra: side.data
        width: parent.width
        height: Math.max(44, texts.height + 20)
        Rectangle { visible: parent.y > 0; width: parent.width; height: 1; color: Theme.border }
        Text { x: 14; anchors.verticalCenter: parent.verticalCenter; text: name; color: Theme.muted; font.pixelSize: Theme.fontLabel }
        Column {
            id: texts
            anchors.right: side.left
            anchors.rightMargin: side.children.length > 0 ? 10 : 0
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width * 0.62
            spacing: 2
            Text { width: parent.width; horizontalAlignment: Text.AlignRight; text: value; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium; elide: Text.ElideRight }
            Text {
                visible: note.length > 0
                width: parent.width
                horizontalAlignment: Text.AlignRight
                wrapMode: address ? Text.NoWrap : Text.Wrap
                elide: address ? Text.ElideMiddle : Text.ElideNone
                text: note
                color: Theme.muted
                font.family: address ? Theme.mono : Qt.application.font.family
                font.pixelSize: Theme.fontSmall
            }
        }
        Row { id: side; anchors.right: parent.right; anchors.rightMargin: 14; anchors.verticalCenter: parent.verticalCenter }
    }
    component Box: Rectangle {
        default property alias rows: inner.data
        width: parent.width
        height: inner.height
        radius: Theme.radiusLarge
        color: Theme.surface
        border.color: Theme.border
        Column { id: inner; width: parent.width }
    }

    Column {
        // форма видна сразу; посередине только ошибка, когда показать больше нечего
        visible: view.staking.kind === undefined && !!view.staking.error
        anchors.centerIn: parent
        width: parent.width
        spacing: 12
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: view.staking.error || qsTr("Спрашиваем сеть…")
            color: view.staking.error ? Theme.danger : Theme.muted
            font.pixelSize: Theme.fontLabel
        }
        Btn {
            visible: !!view.staking.error
            anchors.horizontalCenter: parent.horizontalCenter
            icon: "refresh-cw"
            text: qsTr("Повторить")
            onClicked: wallet.loadStake(view.network.id, view.fromIndex, false)
        }
    }

    Flickable {
        visible: view.staking.kind !== undefined || !view.staking.error
        anchors.fill: parent
        anchors.bottomMargin: 12
        contentHeight: body.height + 16
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}

        Column {
            id: body
            width: parent.width

            Item {
                width: parent.width
                height: from.height
                WalletFrom {
                    id: from
                    width: parent.width
                    network: view.network
                    index: view.fromIndex
                    onPicked: index => view.fromPicked(index)
                }
                IconBtn {
                    anchors.right: parent.right
                    y: 10
                    size: 24
                    icon: "refresh-cw"
                    tip: qsTr("Обновить")
                    enabled: view.staking.loading !== true
                    onClicked: wallet.loadStake(view.network.id, view.fromIndex, true)
                }
            }

            // сеть ещё отвечает: адрес уже виден, остальное появится на этом же месте
            Text {
                visible: view.staking.kind === undefined
                width: parent.width
                topPadding: 16
                text: qsTr("Спрашиваем сеть…")
                color: Theme.muted
                font.pixelSize: Theme.fontLabel
            }

            // TRON: ресурсы и заморозка
            Caption { visible: view.tron; text: qsTr("Ресурсы") }
            Text {
                visible: view.tron
                width: parent.width
                bottomPadding: 8
                wrapMode: Text.Wrap
                text: qsTr("Переводы тратят пропускную способность, переводы токенов ещё и энергию. Чего не хватает, сеть берёт в TRX.")
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }
            Box {
                visible: view.tron
                Line { name: qsTr("Пропускная способность"); value: view.staking.bandwidth || ""; note: view.staking.bandwidth_note || "" }
                Line { name: qsTr("Энергия"); value: view.staking.energy || ""; note: view.staking.energy_note || "" }
                Line { name: qsTr("Заморожено"); value: view.staking.frozen || ""; note: view.staking.frozen_note || "" }
                Repeater {
                    model: view.staking.unfreezing || []
                    Line {
                        required property var modelData
                        name: qsTr("Размораживается")
                        value: modelData.amount
                        note: qsTr("можно забрать %1").arg(modelData.when)
                    }
                }
                Line {
                    visible: (view.staking.withdrawable || "").length > 0
                    name: qsTr("Можно забрать")
                    value: view.staking.withdrawable || ""
                    Btn { implicitHeight: Theme.controlSmall; enabled: view.canSign; text: qsTr("Забрать"); onClicked: wallet.stakeAct({ op: "withdraw" }) }
                }
            }
            Caption { visible: view.tron; text: qsTr("Заморозить или разморозить") }
            Row {
                visible: view.tron
                width: parent.width
                spacing: 8
                Repeater {
                    model: [{ on: true, label: qsTr("Энергия") }, { on: false, label: qsTr("Пропускная способность") }]
                    Rectangle {
                        id: resource
                        required property var modelData
                        readonly property bool picked: view.energy === modelData.on
                        width: (parent.width - 8) / 2
                        height: Theme.control
                        radius: Theme.radius
                        color: picked ? Qt.alpha(Theme.accent, 0.16) : resourceHover.hovered ? Theme.hover : Theme.surface
                        Behavior on color { ColorAnimation { duration: Theme.fast } }
                        border.color: picked ? Theme.accent : Theme.border
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: modelData.label
                        HoverHandler { id: resourceHover; cursorShape: Qt.PointingHandCursor }
                        TapHandler { onTapped: view.energy = resource.modelData.on }
                        Text { anchors.centerIn: parent; text: resource.modelData.label; color: Theme.text; font.pixelSize: Theme.fontLabel }
                    }
                }
            }
            Item { visible: view.tron; width: 1; height: 8 }
            Input {
                id: trxAmount
                visible: view.tron
                width: parent.width
                placeholderText: qsTr("Сколько TRX")
            }
            Item { visible: view.tron; width: 1; height: 8 }
            Row {
                visible: view.tron
                spacing: 8
                Btn {
                    enabled: view.canSign && trxAmount.text.trim().length > 0
                    text: qsTr("Заморозить")
                    onClicked: wallet.stakeAct({ op: "freeze", amount: trxAmount.text.trim(), energy: view.energy })
                }
                Btn {
                    enabled: view.canSign && trxAmount.text.trim().length > 0
                    text: qsTr("Разморозить")
                    onClicked: wallet.stakeAct({ op: "unfreeze", amount: trxAmount.text.trim(), energy: view.energy })
                }
            }

            // TRON: голоса и награда
            Caption { visible: view.tron; text: qsTr("Голоса и награда") }
            Text {
                visible: view.tron
                width: parent.width
                bottomPadding: 8
                wrapMode: Text.Wrap
                text: view.staking.voting_error
                    || qsTr("Замороженный TRX даёт голоса: один за один TRX. За голоса представители сети платят награду, её можно забирать раз в сутки.")
                color: view.staking.voting_error ? Theme.danger : Theme.muted
                font.pixelSize: Theme.fontSmall
            }
            Box {
                visible: view.tron && view.staking.voting !== undefined
                Line { name: qsTr("Голоса"); value: qsTr("отдано %1 из %2").arg(view.voting.used || 0).arg(view.voting.power || 0) }
                Line {
                    name: qsTr("Награда")
                    value: view.voting.reward || ""
                    note: wallet.testnet ? qsTr("В Testnet награда не настоящая, как и монеты") : ""
                    Btn { visible: view.voting.can_claim === true; enabled: view.canSign; implicitHeight: Theme.controlSmall; text: qsTr("Забрать"); onClicked: wallet.stakeAct({ op: "claim" }) }
                }
                Repeater {
                    model: view.voting.witnesses || []
                    Line {
                        id: witness
                        required property var modelData
                        name: modelData.name
                        value: qsTr("голосов: %1").arg(Number(modelData.votes).toLocaleString(Qt.locale(), "f", 0))
                        note: modelData.mine ? qsTr("ваших голосов: %1").arg(modelData.mine) : ""
                        Btn {
                            implicitHeight: Theme.controlSmall
                            enabled: view.canSign && (view.voting.power || 0) > 0
                            text: qsTr("Отдать все голоса")
                            onClicked: wallet.stakeAct({ op: "vote", to: witness.modelData.address })
                        }
                    }
                }
            }

            // Solana: свои счета стейка
            Caption { visible: view.sol; text: qsTr("Ваши стейки") }
            Text {
                visible: view.sol
                width: parent.width
                bottomPadding: 8
                wrapMode: Text.Wrap
                text: qsTr("Монеты в стейке остаются вашими и приносят награду от валидатора. Остановленный стейк освобождается с концом эпохи, это до двух-трёх дней.")
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }
            Box {
                visible: view.sol
                Line { visible: (view.staking.accounts || []).length === 0; name: qsTr("Стейков пока нет") }
                Repeater {
                    model: view.staking.accounts || []
                    Line {
                        id: account
                        required property var modelData
                        name: modelData.short
                        value: modelData.amount
                        note: modelData.voter ? modelData.state + "  ·  " + qsTr("валидатор %1").arg(modelData.voter) : modelData.state
                        Btn {
                            visible: account.modelData.action.length > 0
                            enabled: view.canSign
                            implicitHeight: Theme.controlSmall
                            text: account.modelData.action === "stop" ? qsTr("Остановить") : qsTr("Вывести")
                            onClicked: wallet.stakeAct({ op: account.modelData.action, stake: account.modelData.address })
                        }
                    }
                }
            }
            Caption { visible: view.sol; text: qsTr("Новый стейк") }
            Input {
                id: voteField
                visible: view.sol
                width: parent.width
                font.family: Theme.mono
                font.pixelSize: Theme.fontLabel
                placeholderText: qsTr("Адрес валидатора")
            }
            Item { visible: view.sol; width: 1; height: 8 }
            Input {
                id: solAmount
                visible: view.sol
                width: parent.width
                placeholderText: qsTr("Сумма, не меньше %1").arg(view.staking.min || "")
            }
            Item { visible: view.sol; width: 1; height: 8 }
            Btn {
                visible: view.sol
                enabled: view.canSign && view.staking.free === true && voteField.text.trim().length > 0 && solAmount.text.trim().length > 0
                text: qsTr("Отдать в стейк")
                onClicked: wallet.stakeAct({ op: "delegate", vote: voteField.text.trim(), amount: solAmount.text.trim() })
            }
            Text {
                visible: view.sol && view.staking.free === false
                width: parent.width
                topPadding: 8
                wrapMode: Text.Wrap
                text: qsTr("Свободных счетов стейка не осталось: выведите один из остановленных.")
                color: Theme.warn
                font.pixelSize: Theme.fontSmall
            }
            Caption { visible: view.sol && (view.staking.validators || []).length > 0; text: qsTr("Валидаторы") }
            Box {
                visible: view.sol && (view.staking.validators || []).length > 0
                Repeater {
                    model: view.staking.validators || []
                    Line {
                        id: validator
                        required property var modelData
                        name: modelData.short
                        value: qsTr("комиссия %1%").arg(modelData.commission)
                        note: qsTr("в стейке %1").arg(modelData.stake)
                        Btn { implicitHeight: Theme.controlSmall; text: qsTr("Выбрать"); onClicked: voteField.text = validator.modelData.vote }
                    }
                }
            }
        }
    }
}
