import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// Левая колонка окна кошелька: выбор кошелька, сумма, действия и список монет.
Rectangle {
    id: overview
    // окно кошелька (WalletMain): его состояние и действия
    required property var window

    // меню кошельков открывается и сочетанием клавиш из главного окна
    function openWalletMenu() { walletMenu.open() }

    Layout.preferredWidth: window.width < 1040 ? 360 : 400
    Layout.fillHeight: true
    color: Theme.sidebar

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        Item {
            Layout.fillWidth: true
            Layout.preferredHeight: 56
            Rectangle {
                id: walletPick
                x: 12
                anchors.verticalCenter: parent.verticalCenter
                width: Math.min(pickRow.implicitWidth + 22, parent.width - 120)
                height: Theme.control
                radius: height / 2
                color: pickHover.hovered ? Theme.hover : Theme.surface
                Behavior on color { ColorAnimation { duration: Theme.fast } }
                border.color: Theme.border
                Accessible.role: Accessible.Button
                Accessible.name: qsTr("Выбрать кошелёк")
                HoverHandler { id: pickHover; cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: walletMenu.opened ? walletMenu.close() : walletMenu.open() }
                Row {
                    id: pickRow
                    x: 11
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 8
                    Icon {
                        anchors.verticalCenter: parent.verticalCenter
                        name: "glyph-" + (window.currentWallet.icon || "wallet")
                        color: window.currentWallet.color || Theme.text
                    }
                    Text {
                        anchors.verticalCenter: parent.verticalCenter
                        width: Math.min(implicitWidth, walletPick.width - 60)
                        text: window.currentWallet.title || qsTr("Кошелёк")
                        color: Theme.text
                        font.pixelSize: Theme.fontLabel
                        elide: Text.ElideRight
                    }
                    Icon { anchors.verticalCenter: parent.verticalCenter; name: "chevrons-up-down"; size: 12 }
                }
                Popup {
                    id: walletMenu
                    y: walletPick.height + 6
                    width: 320
                    padding: 6
                    focus: true
                    background: Rectangle { radius: Theme.radiusLarge; color: Theme.sidebar; border.color: Theme.border }
                    enter: Transition {
                        NumberAnimation { property: "opacity"; from: 0; to: 1; duration: Theme.fast }
                        NumberAnimation { property: "scale"; from: 0.94; to: 1; duration: Theme.reveal + 60; easing.type: Easing.OutBack; easing.overshoot: 1.3 }
                    }
                    exit: Transition { NumberAnimation { property: "opacity"; from: 1; to: 0; duration: Theme.fast } }
                    contentItem: Column {
                        spacing: 1
                        Repeater {
                            model: window.walletGroups
                            Column {
                                id: group
                                required property var modelData
                                width: parent.width
                                spacing: 1
                                // название папки показываем, когда папок больше одной
                                Text {
                                    visible: window.walletGroups.length > 1
                                    leftPadding: 10
                                    topPadding: 8
                                    bottomPadding: 4
                                    text: group.modelData.name.length > 0 ? group.modelData.name : qsTr("Без папки")
                                    color: Theme.faint
                                    font.pixelSize: Theme.fontSmall
                                }
                                Repeater {
                                    model: group.modelData.wallets
                                    Rectangle {
                                        id: entry
                                        required property var modelData
                                        readonly property bool current: modelData.id === wallet.walletId
                                        width: group.width
                                        height: 48
                                        radius: Theme.radiusRow
                                        color: entryHover.hovered ? Theme.hover : current ? Theme.selected : Theme.clear
                                        Accessible.role: Accessible.MenuItem
                                        Accessible.name: modelData.title
                                        HoverHandler { id: entryHover; cursorShape: Qt.PointingHandCursor }
                                        TapHandler { onTapped: { walletMenu.close(); if (!entry.current) wallet.open(entry.modelData.id) } }
                                        Rectangle {
                                            id: entryTile
                                            readonly property color ink: entry.modelData.color || Theme.accent
                                            x: 8
                                            anchors.verticalCenter: parent.verticalCenter
                                            width: 32
                                            height: 32
                                            radius: 16
                                            color: Qt.alpha(ink, 0.16)
                                            border.color: Qt.alpha(ink, 0.4)
                                            Icon { anchors.centerIn: parent; name: "glyph-" + (entry.modelData.icon || "wallet"); color: entryTile.ink }
                                        }
                                        Column {
                                            anchors.left: entryTile.right
                                            anchors.leftMargin: 10
                                            anchors.right: entryCheck.left
                                            anchors.rightMargin: 8
                                            anchors.verticalCenter: parent.verticalCenter
                                            spacing: 2
                                            Text { width: parent.width; text: entry.modelData.title; color: Theme.text; font.pixelSize: Theme.fontBody; font.weight: Font.Medium; elide: Text.ElideRight }
                                            // сумма известна у кошельков, которые уже открывали в этом сеансе
                                            Text {
                                                visible: text.length > 0
                                                text: window.seen[entry.modelData.id] || ""
                                                color: Theme.muted
                                                font.pixelSize: Theme.fontSmall
                                            }
                                        }
                                        Icon { id: entryCheck; visible: entry.current; anchors.right: parent.right; anchors.rightMargin: 10; anchors.verticalCenter: parent.verticalCenter; name: "check"; color: Theme.accentInk }
                                    }
                                }
                            }
                        }
                        Rectangle { width: parent.width; height: 1; color: Theme.border }
                        Repeater {
                            model: [
                                { mode: "new", icon: "plus", label: qsTr("Новый кошелёк") },
                                { mode: "import", icon: "download", label: qsTr("Импортировать фразу или ключ") },
                                { mode: "watch", icon: "eye", label: qsTr("Наблюдать за адресами") }
                            ]
                            Rectangle {
                                id: action
                                required property var modelData
                                width: parent.width
                                height: 36
                                radius: Theme.radiusRow
                                color: actionHover.hovered ? Theme.hover : Theme.clear
                                Behavior on color { ColorAnimation { duration: Theme.fast } }
                                Accessible.role: Accessible.MenuItem
                                Accessible.name: modelData.label
                                HoverHandler { id: actionHover; cursorShape: Qt.PointingHandCursor }
                                TapHandler { onTapped: { walletMenu.close(); window.startCreate(action.modelData.mode) } }
                                Icon { id: actionIcon; x: 14; anchors.verticalCenter: parent.verticalCenter; name: action.modelData.icon }
                                Text { anchors.left: actionIcon.right; anchors.leftMargin: 12; anchors.verticalCenter: parent.verticalCenter; text: action.modelData.label; color: Theme.text; font.pixelSize: Theme.fontLabel }
                            }
                        }
                    }
                }
            }
            Row {
                anchors.right: parent.right
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                spacing: 2
                Item {
                    width: 24
                    height: 28
                    Rectangle {
                        anchors.centerIn: parent
                        width: 8
                        height: 8
                        radius: 4
                        color: window.torStatus === "ready" ? Theme.good : window.torStatus === "failed" ? Theme.danger : Theme.warn
                    }
                    HoverHandler { id: torHover }
                    Tip {
                        visible: torHover.hovered
                        text: window.torStatus === "ready" ? qsTr("Tor подключён")
                            : window.torStatus === "failed" ? qsTr("Tor не запустился") : qsTr("Tor запускается…")
                    }
                }
                IconBtn { icon: "refresh-cw"; tip: qsTr("Обновить балансы") + "  Ctrl+R"; onClicked: wallet.refresh("") }
                IconBtn { icon: "search"; tip: qsTr("Поиск") + "  Ctrl+K"; onClicked: window.openSearch() }
                IconBtn { icon: "circle-help"; tip: qsTr("Справка") + "  F1"; onClicked: window.screen = "guide" }
                IconBtn { icon: "settings"; tip: qsTr("Настройки кошелька") + "  Ctrl+,"; onClicked: window.openSettings() }
                IconBtn { icon: "lock"; tip: qsTr("Заблокировать") + "  Ctrl+L"; onClicked: vault.lock() }
            }
        }

        Column {
            Layout.fillWidth: true
            Layout.topMargin: 16
            spacing: 2
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                // без курса над названием кошелька подписи нет: сумму сложить не из чего
                text: wallet.testnet ? qsTr("Тестовые сети") : window.priced ? qsTr("Всего") : " "
                color: wallet.testnet ? Theme.warn : Theme.muted
                font.pixelSize: Theme.fontLabel
            }
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                // без курса показываем название кошелька: сумму сложить не из чего
                text: window.priced ? window.money(window.shownTotal) : (window.currentWallet.title || "")
                color: Theme.text
                font.pixelSize: window.priced ? Theme.fontHero : Theme.fontDisplay
                font.weight: Font.DemiBold
                // нажатие на сумму прячет все суммы и показывает снова
                HoverHandler { id: totalHover; cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: window.toggleHidden() }
                Tip { visible: totalHover.hovered; text: qsTr("Скрыть или показать суммы") + "  Ctrl+H" }
            }
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                // строка держит своё место и когда пуста: кнопки под суммой не прыгают
                opacity: window.priced && !window.totalKnown ? 1 : 0
                text: qsTr("ещё считаем…")
                color: Theme.faint
                font.pixelSize: Theme.fontSmall
            }
        }

        Row {
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: 16
            Layout.bottomMargin: 20
            spacing: 12
            RoundAction {
                main: true
                icon: "external-link"
                label: qsTr("Отправить")
                // наблюдение за ключом сетей с монетами-выходами подписывает в другом кошельке
                enabled: window.network.state === "ready" && (window.network.watch !== true || window.network.many === true)
                // у сетей со счетами перевод идёт с адреса, выбранного для получения
                onClicked: { window.screen = "send"; wallet.prepareSend(window.network.id, Math.max(0, window.receiveIndex)) }
            }
            RoundAction { icon: "download"; label: qsTr("Получить"); enabled: window.receiveAddress.length > 0; onClicked: window.screen = "receive" }
            RoundAction {
                icon: "arrow-up-down"
                label: qsTr("Обменять")
                readonly property bool offered: (window.network.id || "") !== "sol"
                enabled: offered && window.network.state === "ready" && !wallet.testnet
                tip: !offered ? qsTr("Из этой сети обмена нет") : wallet.testnet ? qsTr("Обмен работает только в Mainnet") : ""
                onClicked: window.openSwap()
            }
            RoundAction {
                icon: "timer"
                label: qsTr("Стейкинг")
                readonly property bool offered: ["sol", "tron"].includes(window.network.id || "")
                enabled: offered && window.network.state === "ready"
                tip: offered ? "" : qsTr("В этой сети стейкинга нет")
                onClicked: window.openStake()
            }
        }

        WalletAdvice {
            id: adviceView
            visible: advice.length > 0
            Layout.fillWidth: true
            Layout.leftMargin: 12
            Layout.rightMargin: 12
            Layout.bottomMargin: 12
            onActed: action => {
                if (action === "settings") {
                    window.openSettings()
                } else if (action === "seed") {
                    window.showSeed()
                } else if (action === "mainnet") {
                    wallet.setSetting("testnet", false)
                } else if (action === "spend_auth") {
                    wallet.setKeywardenPrefs({ spend_auth: true })
                }
            }
            // советы зависят от кошелька, сети, Tor и настроек: спрашиваем заново после перемен
            Connections {
                target: wallet
                function onChanged() { adviceView.reload() }
                function onSettingsChanged() { adviceView.reload() }
            }
            Component.onCompleted: reload()
        }

        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            leftMargin: 8
            rightMargin: 8
            bottomMargin: 8
            clip: true
            model: window.listRows
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: ScrollBar {}
            delegate: Rectangle {
                id: row
                required property var modelData
                readonly property var net: modelData.net
                // строка токена: у неё есть token, у строки сети его нет
                readonly property var token: modelData.token
                readonly property bool current: !token && net.id === window.network.id
                width: list.width - 16
                height: window.rowHeight
                radius: Theme.radiusLarge
                color: current ? Theme.selected : rowHover.hovered ? Theme.hover : Theme.clear
                Behavior on color { ColorAnimation { duration: Theme.fast } }
                Accessible.role: Accessible.ListItem
                Accessible.name: token ? token.symbol + ", " + net.name : net.name
                HoverHandler { id: rowHover; cursorShape: Qt.PointingHandCursor }
                TapHandler {
                    onTapped: {
                        window.coin = row.net.id
                        window.screen = "coin"
                        if (row.token)
                            window.coinTab = "tokens"
                    }
                }
                EntryTile {
                    id: tile
                    x: 12
                    anchors.verticalCenter: parent.verticalCenter
                    round: true
                    size: window.coinSize
                    kind: "login"
                    letter: (row.token ? row.token.symbol : row.net.name)[0]
                    tint: vault.entries.tintOf(row.token ? row.token.symbol : row.net.name)
                    brand: row.token ? "" : (row.net.brand || "")
                    brandInk: row.net.brandInk || "white"
                    // значок сети на кружке токена: в какой сети он лежит
                    EntryTile {
                        visible: !!row.token
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        anchors.margins: -3
                        round: true
                        size: 18
                        kind: "login"
                        letter: row.net.name[0]
                        tint: vault.entries.tintOf(row.net.name)
                        brand: row.net.brand || ""
                        brandInk: row.net.brandInk || "white"
                    }
                }
                Column {
                    anchors.left: tile.right
                    anchors.leftMargin: 12
                    anchors.right: worth.left
                    anchors.rightMargin: 8
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 2
                    Text {
                        width: parent.width
                        text: row.token ? row.token.symbol : row.net.name
                        color: Theme.text
                        font.pixelSize: Theme.fontBody
                        font.weight: Font.Medium
                        elide: Text.ElideRight
                    }
                    Text {
                        width: parent.width
                        text: row.token ? row.token.text + "  ·  " + row.net.name
                            : row.net.state === "failed" ? qsTr("нет ответа")
                            : row.net.text !== undefined ? row.net.text : qsTr("загрузка…")
                        color: !row.token && row.net.state === "failed" ? Theme.danger : Theme.muted
                        font.pixelSize: Theme.fontLabel
                        elide: Text.ElideRight
                    }
                }
                Text {
                    id: worth
                    anchors.right: parent.right
                    anchors.rightMargin: 12
                    anchors.verticalCenter: parent.verticalCenter
                    // у токенов курса нет: стоимость показываем только у монеты сети
                    visible: !row.token && typeof row.net.fiat_value === "number" && row.net.state !== "failed"
                    text: visible ? window.money(row.net.fiat_value) : ""
                    color: Theme.text
                    font.pixelSize: Theme.fontBody
                    font.weight: Font.Medium
                }
            }
            footer: Item {
                width: list.width - 16
                height: visible ? 48 : 0
                // когда пусты все сети, сворачивать нечего: они и так показаны
                visible: !wallet.showEmpty && window.filled.length > 0 && window.filled.length < wallet.networks.length
                Rectangle { x: 12; width: parent.width - 24; height: 1; color: Theme.border }
                Text {
                    anchors.centerIn: parent
                    text: window.showEmpty ? qsTr("скрыть сети без остатка")
                        : qsTr("ещё %1 без остатка").arg(window.hiddenCount + " " + Theme.plural(window.hiddenCount, qsTr("сеть"), qsTr("сети"), qsTr("сетей")))
                    color: emptyHover.hovered ? Theme.text : Theme.faint
                    font.pixelSize: Theme.fontLabel
                }
                HoverHandler { id: emptyHover; cursorShape: Qt.PointingHandCursor }
                // открытая монета остаётся открытой: без этого выбор прыгнул бы на первую строку
                TapHandler { onTapped: { window.coin = window.network.id || ""; window.showEmpty = !window.showEmpty } }
            }
            Text {
                visible: wallet.wallets.length > 0 && wallet.networks.length === 0 && wallet.failure.length === 0
                anchors.centerIn: parent
                width: parent.width - 2 * window.margin
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                text: qsTr("Все сети скрыты. Включите нужные в настройках.")
                color: Theme.faint
                font.pixelSize: Theme.fontLabel
            }
            Text {
                visible: wallet.wallets.length === 0 && wallet.failure.length === 0
                anchors.centerIn: parent
                width: parent.width - 2 * window.margin
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                text: qsTr("Кошельков пока нет. Создайте первый: кнопка с названием кошелька вверху.")
                color: Theme.faint
                font.pixelSize: Theme.fontLabel
            }
        }
    }

        component RoundAction: Item {
            id: action
            property string icon
            property string label
            property string tip
            property bool main: false
            signal clicked()
            width: 68
            height: 78
            opacity: enabled ? 1 : 0.4
            activeFocusOnTab: enabled
            Accessible.role: Accessible.Button
            Accessible.name: label
            Keys.onReturnPressed: clicked()
            Keys.onSpacePressed: clicked()
            HoverHandler { id: actionHover; cursorShape: action.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor }
            TapHandler { id: actionTap; enabled: action.enabled; onTapped: action.clicked() }
            Tip { visible: actionHover.hovered && action.tip.length > 0; text: action.tip }
            Rectangle {
                id: disc
                anchors.horizontalCenter: parent.horizontalCenter
                width: 52
                height: 52
                radius: 26
                color: action.main ? (actionHover.hovered ? Qt.lighter(Theme.accent, 1.12) : Theme.accent)
                                   : actionHover.hovered ? Theme.hover : Theme.surface
                border.width: action.main ? 0 : 1
                border.color: actionHover.hovered ? Theme.accent : Theme.border
                scale: actionTap.pressed ? 0.95 : 1
                Behavior on scale { NumberAnimation { duration: Theme.fast } }
                Behavior on color { ColorAnimation { duration: Theme.fast } }
                FocusRing { target: action }
                Icon { anchors.centerIn: parent; name: action.icon; size: 20; color: action.main ? Theme.accentText : Theme.text }
            }
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                text: action.label
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }
        }
}
