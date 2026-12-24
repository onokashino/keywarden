import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// Экран монеты: остаток, действия, вкладки операций, адресов и токенов.
Flickable {
    id: coinScreen
    // окно кошелька (WalletMain): выбранная сеть, вкладки и действия
    required property var window

    contentHeight: coinBody.height + 32
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: ScrollBar {}
    Column {
        id: coinBody
        width: parent.width
        EntryTile {
            anchors.horizontalCenter: parent.horizontalCenter
            round: true
            size: 48
            kind: "login"
            letter: (window.network.name || " ")[0]
            tint: vault.entries.tintOf(window.network.name || "")
            brand: window.network.brand || ""
            brandInk: window.network.brandInk || "white"
        }
        Item { width: 1; height: 12 }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: window.network.text !== undefined ? window.network.text
                : window.network.state === "failed" ? qsTr("Баланс не получен") : qsTr("Спрашиваем сеть…")
            color: window.network.text !== undefined ? Theme.text : Theme.muted
            font.pixelSize: window.network.text !== undefined ? Theme.fontHero : Theme.fontTitle
            font.weight: Font.DemiBold
        }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            width: Math.min(implicitWidth, parent.width)
            elide: Text.ElideRight
            text: window.network.state === "failed" ? (window.network.error || "")
                : window.network.state === "loading" && window.network.text !== undefined ? qsTr("обновляется…")
                : window.network.watch && window.network.many === true ? qsTr("Только наблюдение: переводы подписывает другой кошелёк")
                : window.network.watch ? qsTr("Только наблюдение: подписать нечем")
                : (window.network.fiat || "")
            color: window.network.state === "failed" ? Theme.danger : Theme.muted
            font.pixelSize: Theme.fontLabel
        }

        Text { topPadding: 28; bottomPadding: 8; text: qsTr("Адрес для получения"); color: Theme.faint; font.pixelSize: Theme.fontSmall }
        Rectangle {
            visible: window.receiveAddress.length > 0
            width: parent.width
            height: addressText.implicitHeight + addressMeta.height + 32
            radius: Theme.radiusLarge
            color: addressHover.hovered ? Theme.hover : Theme.surface
            Behavior on color { ColorAnimation { duration: Theme.fast } }
            border.color: Theme.border
            Accessible.role: Accessible.Button
            Accessible.name: qsTr("Копировать адрес")
            HoverHandler { id: addressHover; cursorShape: Qt.PointingHandCursor }
            TapHandler { onTapped: vault.copyText(window.receiveAddress, false) }
            Text {
                id: addressText
                x: 14
                y: 14
                width: parent.width - 28 - 28
                wrapMode: Text.WrapAnywhere
                text: window.receiveAddress
                color: Theme.text
                font.family: Theme.mono
                font.pixelSize: Theme.fontLabel
            }
            // чей это адрес: метка и путь ключа, по которому он выведен
            Text {
                id: addressMeta
                readonly property var current: (window.network.addresses || []).find(a => a.address === window.receiveAddress) || ({})
                x: 14
                anchors.top: addressText.bottom
                anchors.topMargin: 4
                width: addressText.width
                elide: Text.ElideRight
                text: [current.label || "", current.path || "",
                       window.network.many === true && current.used === true ? qsTr("использован") : ""]
                    .filter(part => part.length > 0).join("  ·  ")
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }
            Icon { anchors.right: parent.right; anchors.rightMargin: 14; anchors.verticalCenter: parent.verticalCenter; name: "copy" }
        }

        Item { width: 1; height: 10 }
        Row {
            spacing: 8
            Btn {
                implicitHeight: Theme.controlSmall
                icon: "plus"
                text: qsTr("Новый адрес")
                // у наблюдения адреса заданы записью; больше двадцати счетов не держим
                enabled: window.network.state === "ready" && window.network.watch !== true
                         && (window.network.many === true || (window.network.count || 1) < 20)
                onClicked: window.nextAddress()
            }
            Btn {
                visible: !!window.network.faucet
                implicitHeight: Theme.controlSmall
                icon: "external-link"
                text: qsTr("Тестовые монеты")
                // кран просит капчу, поэтому открывается в браузере; адрес уже в буфере
                onClicked: { vault.copyText(window.receiveAddress, false); Qt.openUrlExternally(window.network.faucet) }
            }
        }

        Item { width: 1; height: 24 }
        Row {
            width: parent.width
            Rectangle {
                width: parent.width
                height: 36
                radius: Theme.radius + 2
                color: Theme.surface
                border.color: Theme.border
                Rectangle {
                    readonly property int at: Math.max(0, window.coinTabs.findIndex(tab => tab.key === window.coinTab))
                    x: 3 + at * width
                    y: 3
                    width: (coinBody.width - 6) / Math.max(1, tabList.count)
                    height: 30
                    radius: Theme.radius
                    color: Theme.selected
                    Behavior on x { enabled: Theme.motion; NumberAnimation { duration: Theme.reveal; easing.type: Easing.OutCubic } }
                }
                Row {
                    x: 3
                    y: 3
                    Repeater {
                        id: tabList
                        model: window.coinTabs
                        Rectangle {
                            id: tab
                            required property var modelData
                            readonly property bool on: window.coinTab === modelData.key
                            width: (coinBody.width - 6) / tabList.count
                            height: 30
                            radius: Theme.radius
                            color: Theme.clear
                            Accessible.role: Accessible.PageTab
                            Accessible.name: modelData.label
                            HoverHandler { id: tabHover; cursorShape: Qt.PointingHandCursor }
                            TapHandler { onTapped: window.coinTab = tab.modelData.key }
                            Text { anchors.centerIn: parent; text: tab.modelData.label; color: tab.on || tabHover.hovered ? Theme.text : Theme.muted; font.pixelSize: Theme.fontLabel; Behavior on color { ColorAnimation { duration: Theme.fast } } }
                        }
                    }
                }
            }
        }
        Item { width: 1; height: 12 }

        // операции сети: нажатие копирует номер транзакции
        Column {
            visible: window.coinTab === "activity"
            width: parent.width
            Text {
                visible: activityList.count === 0
                width: parent.width
                topPadding: 8
                wrapMode: Text.Wrap
                text: window.network.activity_state === "failed" || window.network.activity_state === "off" ? (window.network.activity_error || "")
                    : window.network.activity_state === "ready" ? qsTr("Операций пока не было")
                    : window.network.state === "failed" ? qsTr("Сеть не ответила")
                    : qsTr("Спрашиваем сеть…")
                color: window.network.activity_state === "failed" ? Theme.danger : Theme.muted
                font.pixelSize: Theme.fontLabel
            }
            Row {
                visible: window.network.activity_state === "failed"
                spacing: 8
                Btn {
                    implicitHeight: Theme.controlSmall
                    icon: "refresh-cw"
                    text: qsTr("Повторить")
                    onClicked: wallet.requestActivity(window.network.id, true)
                }
                // публичный сервер мог устать от запросов: другой выбирают в настройках сети
                Btn {
                    implicitHeight: Theme.controlSmall
                    icon: "server"
                    text: qsTr("Другой сервер")
                    onClicked: window.openNetworkSettings()
                }
            }
            Btn {
                visible: activityList.count > 0
                anchors.right: parent.right
                implicitHeight: Theme.controlSmall
                icon: "download"
                text: qsTr("Сохранить в CSV")
                onClicked: wallet.ask({ cmd: "export_csv", coin: window.network.id }, reply => {
                    if (reply.error !== undefined)
                        toast.show(reply.error, true, false)
                    else
                        toast.show(qsTr("Сохранено: %1").arg(reply.path), false, false)
                })
            }
            Repeater {
                id: activityList
                model: (window.network.activity || []).slice(0, 200)
                Column {
                    id: moveBox
                    required property var modelData
                    readonly property bool open: window.openMove === modelData.txid
                    width: coinBody.width
                Rectangle {
                    id: move
                    property var modelData: moveBox.modelData
                    width: coinBody.width
                    height: window.rowHeight
                    radius: Theme.radiusRow
                    color: moveHover.hovered ? Theme.hover : Theme.clear
                    Behavior on color { ColorAnimation { duration: Theme.fast } }
                    Accessible.role: Accessible.ListItem
                    Accessible.name: moveTitle.text + " " + modelData.text
                    HoverHandler { id: moveHover; cursorShape: Qt.PointingHandCursor }
                    // нажатие раскрывает подробности операции
                    TapHandler { onTapped: window.openMove = moveBox.open ? "" : move.modelData.txid }
                    Rectangle {
                        id: moveIcon
                        x: 10
                        anchors.verticalCenter: parent.verticalCenter
                        width: window.coinSize
                        height: window.coinSize
                        radius: width / 2
                        color: Theme.surface
                        border.color: move.modelData.failed || move.modelData.lookalike === true ? Theme.danger : move.modelData.pending ? Theme.warn : Theme.border
                        Icon {
                            anchors.centerIn: parent
                            name: move.modelData.pending ? "timer" : move.modelData.incoming ? "download" : "external-link"
                            color: move.modelData.failed ? Theme.danger : Theme.text
                        }
                    }
                    Column {
                        anchors.left: moveIcon.right
                        anchors.leftMargin: 12
                        anchors.right: moveAmount.left
                        anchors.rightMargin: 8
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 2
                        Text {
                            id: moveTitle
                            width: parent.width
                            // подброшенный перевод с похожего адреса: копировать адрес отсюда нельзя
                            text: move.modelData.lookalike === true ? qsTr("Похоже на подмену адреса")
                                : move.modelData.failed ? qsTr("Не прошла")
                                : move.modelData.pending ? (move.modelData.incoming ? qsTr("Поступает") : qsTr("Отправляется"))
                                : move.modelData.incoming ? qsTr("Получено") : qsTr("Отправлено")
                            color: move.modelData.lookalike === true ? Theme.danger : Theme.text
                            font.pixelSize: Theme.fontBody
                            font.weight: Font.Medium
                            elide: Text.ElideRight
                        }
                        Text {
                            width: parent.width
                            readonly property string peer: move.modelData.peer.length > 16
                                ? move.modelData.peer.slice(0, 8) + "…" + move.modelData.peer.slice(-6) : move.modelData.peer
                            text: [peer, move.modelData.pending ? qsTr("ждёт подтверждения") : move.modelData.when].filter(part => part.length > 0).join("  ·  ")
                            color: Theme.muted
                            font.pixelSize: Theme.fontLabel
                            elide: Text.ElideRight
                        }
                    }
                    Row {
                        id: moveActions
                        visible: (move.modelData.replaceable === true || move.modelData.speedable === true) && (window.network.watch !== true || window.network.many === true)
                        anchors.right: parent.right
                        anchors.rightMargin: 10
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 6
                        function replace(cancel) {
                            window.screen = "send"
                            wallet.replaceStuck(window.network.id, move.modelData.txid, cancel)
                        }
                        // ускорение повторяет получателей; у перевода не отсюда их назвал сервер
                        Btn { visible: move.modelData.replaceable === true && move.modelData.own !== false; implicitHeight: Theme.controlSmall; text: qsTr("Ускорить"); onClicked: moveActions.replace(false) }
                        Btn { visible: move.modelData.replaceable === true; implicitHeight: Theme.controlSmall; text: qsTr("Отменить перевод"); onClicked: moveActions.replace(true) }
                        // поступающий: своя транзакция забирает пришедшее и доплачивает комиссию
                        Btn {
                            visible: move.modelData.speedable === true
                            implicitHeight: Theme.controlSmall
                            text: qsTr("Ускорить")
                            onClicked: {
                                window.screen = "send"
                                wallet.speedUpIncoming(window.network.id, move.modelData.txid)
                            }
                        }
                    }
                    Text {
                        id: moveAmount
                        anchors.right: moveActions.visible ? moveActions.left : parent.right
                        anchors.rightMargin: 10
                        anchors.verticalCenter: parent.verticalCenter
                        text: move.modelData.text
                        color: move.modelData.failed ? Theme.muted : move.modelData.incoming ? Theme.good : Theme.text
                        font.pixelSize: Theme.fontBody
                        font.weight: Font.Medium
                    }
                }
                // подробности: номер транзакции и вторая сторона целиком, чтобы их можно было сверить
                Rectangle {
                    visible: moveBox.open
                    width: parent.width
                    height: moveFacts.height + 20
                    radius: Theme.radiusRow
                    color: Theme.surface
                    border.color: Theme.border
                    Column {
                        id: moveFacts
                        x: 12
                        y: 10
                        width: parent.width - 24
                        spacing: 8
                        Repeater {
                            model: [
                                { name: qsTr("Транзакция"), value: moveBox.modelData.txid },
                                { name: moveBox.modelData.incoming ? qsTr("От кого") : qsTr("Кому"), value: moveBox.modelData.peer || "" },
                                { name: qsTr("Когда"), value: moveBox.modelData.pending ? qsTr("ждёт подтверждения") : (moveBox.modelData.when || "") }
                            ].filter(fact => fact.value.length > 0)
                            Item {
                                id: fact
                                required property var modelData
                                width: moveFacts.width
                                height: factValue.implicitHeight
                                Text { text: fact.modelData.name; color: Theme.muted; font.pixelSize: Theme.fontSmall }
                                Text {
                                    id: factValue
                                    anchors.right: factCopy.left
                                    anchors.rightMargin: 6
                                    width: parent.width - 120
                                    horizontalAlignment: Text.AlignRight
                                    wrapMode: Text.WrapAnywhere
                                    text: fact.modelData.value
                                    color: Theme.text
                                    font.family: Theme.mono
                                    font.pixelSize: Theme.fontSmall
                                }
                                IconBtn {
                                    id: factCopy
                                    anchors.right: parent.right
                                    y: -4
                                    size: 22
                                    icon: "copy"
                                    tip: qsTr("Копировать")
                                    onClicked: vault.copyText(fact.modelData.value, false)
                                }
                            }
                        }
                    }
                }
                }
            }
        }

        // что о кошельке видно со стороны: связи адресов и граф потока монет
        WalletLinks {
            visible: window.coinTab === "links"
            width: parent.width
            network: window.network
        }
        WalletApprovals {
            visible: window.coinTab === "approvals"
            width: parent.width
            window: coinScreen.window
            network: window.network
        }
        // подпись сообщения своим адресом и проверка чужой подписи
        WalletSign {
            visible: window.coinTab === "sign"
            width: parent.width
            network: window.network
            address: window.receiveAddress
        }

        // токены сети: встроенные, найденные на адресах и добавленные человеком
        Column {
            visible: window.coinTab === "tokens"
            width: parent.width
            Row {
                width: parent.width
                spacing: 8
                Input {
                    id: contract
                    width: parent.width - addToken.width - 8
                    font.pixelSize: Theme.fontLabel
                    placeholderText: qsTr("Адрес контракта токена")
                    onAccepted: addToken.clicked()
                }
                Btn {
                    id: addToken
                    icon: "plus"
                    text: qsTr("Добавить")
                    enabled: contract.text.trim().length > 0
                    onClicked: { wallet.addToken(window.network.id, contract.text.trim()); contract.clear() }
                }
            }
            Text {
                visible: tokenList.count === 0
                width: parent.width
                topPadding: 16
                wrapMode: Text.Wrap
                text: window.network.tokens_state === "failed" ? (window.network.tokens_error || "")
                    : window.network.tokens_state === "ready" ? qsTr("Токенов на адресах нет")
                    : qsTr("Спрашиваем сеть…")
                color: window.network.tokens_state === "failed" ? Theme.danger : Theme.muted
                font.pixelSize: Theme.fontLabel
            }
            Item { width: 1; height: 8 }
            Repeater {
                id: tokenList
                model: window.network.tokens || []
                Item {
                    id: tokenRow
                    required property var modelData
                    readonly property bool unknown: modelData.origin === "unknown"
                    width: coinBody.width
                    height: window.rowHeight
                    opacity: unknown ? 0.6 : 1
                    EntryTile {
                        id: tokenTile
                        x: 10
                        anchors.verticalCenter: parent.verticalCenter
                        round: true
                        size: window.coinSize
                        kind: "login"
                        letter: tokenRow.modelData.symbol[0] || "?"
                        tint: vault.entries.tintOf(tokenRow.modelData.symbol)
                    }
                    Column {
                        anchors.left: tokenTile.right
                        anchors.leftMargin: 12
                        anchors.right: tokenSide.left
                        anchors.rightMargin: 8
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 2
                        Text { width: parent.width; text: tokenRow.modelData.symbol; color: Theme.text; font.pixelSize: Theme.fontBody; font.weight: Font.Medium; elide: Text.ElideRight }
                        Text {
                            width: parent.width
                            text: (tokenRow.unknown ? qsTr("неизвестный, возможно мусор") + "  ·  " : tokenRow.modelData.origin === "added" ? qsTr("добавлен вами") + "  ·  " : "")
                                  + tokenRow.modelData.contract
                            color: Theme.muted
                            font.pixelSize: Theme.fontSmall
                            elide: Text.ElideMiddle
                        }
                    }
                    Row {
                        id: tokenSide
                        anchors.right: parent.right
                        anchors.rightMargin: 4
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 4
                        Text { anchors.verticalCenter: parent.verticalCenter; text: tokenRow.modelData.text; color: tokenRow.modelData.funded ? Theme.text : Theme.muted; font.pixelSize: Theme.fontBody; font.weight: Font.Medium }
                        IconBtn { visible: tokenRow.modelData.origin === "added"; icon: "trash"; tip: qsTr("Убрать токен из списка"); onClicked: wallet.removeToken(window.network.id, tokenRow.modelData.contract) }
                        IconBtn { icon: "copy"; tip: qsTr("Копировать адрес контракта"); onClicked: vault.copyText(tokenRow.modelData.contract, false) }
                    }
                }
            }
        }

        Column {
            visible: window.coinTab === "addresses"
            width: parent.width
            Input {
                width: parent.width
                visible: (window.network.addresses || []).length > 6
                font.pixelSize: Theme.fontLabel
                placeholderText: qsTr("Адрес или метка")
                text: window.addressQuery
                onTextEdited: window.addressQuery = text
            }
            Item { width: 1; height: 8 }
            Row {
                spacing: 6
                Repeater {
                    // у сетей с одним адресом на счёт сдачи не бывает
                    model: [qsTr("Все"), qsTr("С монетами"), qsTr("Свободные")].concat(window.network.many === true ? [qsTr("Сдача")] : [])
                    Rectangle {
                        id: chip
                        required property string modelData
                        required property int index
                        readonly property bool on: window.addressFilter === index
                        width: chipText.implicitWidth + 22
                        height: Theme.controlSmall
                        radius: height / 2
                        color: on ? Qt.alpha(Theme.accent, 0.16) : Theme.clear
                        border.color: on ? Qt.alpha(Theme.accent, 0.5) : Theme.border
                        Accessible.role: Accessible.Button
                        Accessible.name: modelData
                        HoverHandler { id: chipHover; cursorShape: Qt.PointingHandCursor }
                        TapHandler { onTapped: window.addressFilter = chip.index }
                        Text { id: chipText; anchors.centerIn: parent; text: chip.modelData; color: chip.on || chipHover.hovered ? Theme.text : Theme.muted; font.pixelSize: Theme.fontSmall }
                    }
                }
            }
            Item { width: 1; height: 8 }
            Text {
                visible: addressList.count === 0
                topPadding: 8
                text: window.network.state === "failed" ? qsTr("Адреса не получены")
                    : (window.network.addresses || []).length > 0 ? qsTr("Под отбор ничего не подходит")
                    : qsTr("Адреса появятся, когда ответит сеть")
                color: Theme.muted
                font.pixelSize: Theme.fontLabel
            }
            Repeater {
                id: addressList
                model: window.addressRows
                Rectangle {
                    id: line
                    required property var modelData
                    readonly property bool receiving: modelData.address === window.receiveAddress
                    // токены адреса одной строкой; под указателем снова виден сам адрес
                    readonly property string tokens: lineHover.hovered ? "" : ((window.network.tokens_by_address || {})[modelData.address] || "")
                    width: coinBody.width
                    height: 56
                    radius: Theme.radiusRow
                    color: lineHover.hovered ? Theme.hover : Theme.clear
                    Behavior on color { ColorAnimation { duration: Theme.fast } }
                    Accessible.role: Accessible.ListItem
                    Accessible.name: (modelData.label || "") + " " + modelData.address
                    HoverHandler { id: lineHover; cursorShape: Qt.PointingHandCursor }
                    // нажатие копирует адрес, а адрес приёма ещё и становится адресом для получения
                    TapHandler {
                        onTapped: {
                            if (line.modelData.chain === 0)
                                window.receiveIndex = line.modelData.index
                            vault.copyText(line.modelData.address, false)
                        }
                    }
                    Column {
                        x: 10
                        anchors.verticalCenter: parent.verticalCenter
                        width: parent.width - 20 - side.width - 10
                        spacing: 3
                        Text {
                            width: parent.width
                            text: line.modelData.label || qsTr("без метки")
                            color: line.modelData.label ? Theme.text : Theme.faint
                            font.pixelSize: Theme.fontLabel
                            font.weight: line.modelData.label ? Font.Medium : Font.Normal
                            elide: Text.ElideRight
                        }
                        Text {
                            width: parent.width
                            text: line.tokens.length > 0 ? line.tokens : (line.modelData.address.slice(0, 12) + "…" + line.modelData.address.slice(-8)
                                  + (line.modelData.path ? "   " + line.modelData.path : ""))
                            color: line.tokens.length > 0 ? Theme.text : Theme.muted
                            font.family: Theme.mono
                            font.pixelSize: Theme.fontSmall
                            elide: Text.ElideRight
                        }
                    }
                    Row {
                        id: side
                        anchors.right: parent.right
                        anchors.rightMargin: 8
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 8
                        IconBtn {
                            anchors.verticalCenter: parent.verticalCenter
                            visible: lineHover.hovered
                            icon: "pencil"
                            tip: qsTr("Метка")
                            onClicked: window.labelAddress(line.modelData.address, line.modelData.label || "")
                        }
                        Column {
                            anchors.verticalCenter: parent.verticalCenter
                            spacing: 3
                            Text {
                                anchors.right: parent.right
                                text: line.modelData.text
                                color: line.modelData.funded ? Theme.text : Theme.muted
                                font.pixelSize: Theme.fontLabel
                            }
                            Badge {
                                anchors.right: parent.right
                                text: line.receiving ? qsTr("для получения") : line.modelData.chain === 1 ? qsTr("сдача")
                                    : line.modelData.used ? qsTr("использован") : qsTr("свободен")
                                tone: line.receiving ? Theme.accentInk : line.modelData.used || line.modelData.chain === 1 ? Theme.muted : Theme.good
                                fill: Qt.alpha(tone, 0.14)
                            }
                        }
                    }
                }
            }
        }
    }
}
