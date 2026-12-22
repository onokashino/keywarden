import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// Окно кошелька. Слева обзор, он на месте всегда: кошелёк, сумма, действия, монеты.
// Справа один экран за раз: выбранная монета, а получение открывается на её месте.
// Сети опрашивает служба keywarden-walletd, подписывает keywardend.
ApplicationWindow {
    id: window

    width: 1200
    height: 780
    minimumWidth: 920
    minimumHeight: 600
    visible: true
    title: qsTr("Кошелёк Keywarden")
    color: Theme.window

    palette.window: Theme.sidebar
    palette.base: Theme.surface
    palette.button: Theme.surface
    palette.text: Theme.text
    palette.buttonText: Theme.text
    palette.windowText: Theme.text
    palette.highlight: Theme.accent
    palette.highlightedText: Theme.accentText
    palette.mid: Theme.border
    palette.dark: Theme.muted

    Settings {
        category: "wallet-window"
        property alias width: window.width
        property alias height: window.height
    }

    // сетка окна: поля экрана, высота строки списка, кружок монеты
    readonly property int margin: 20
    readonly property int rowHeight: 64
    readonly property int coinSize: 40

    readonly property bool locked: vault.locked || !vault.connected
    // база открылась: список кошельков и балансы спрашиваются заново
    onLockedChanged: locked ? lockScreen.focusInput() : wallet.load()
    Component.onCompleted: {
        loadStorage()
        if (locked)
            lockScreen.focusInput()
        else
            wallet.load()
    }

    // выбранная монета (id сети) и экран справа: "coin", "receive", "send", "create" или "settings"
    property string coin
    property string screen: "coin"
    // ушли с экрана перевода: начатый перевод не остаётся висеть
    onScreenChanged: {
        if (screen !== "send" && wallet.sending.coin !== undefined)
            wallet.closeSend()
        // недописанная форма кошелька с фразой на экране не переживает уход с экрана
        if (screen !== "create")
            createForm.leave()
        // фраза на экране не переживает уход с него
        if (screen !== "seed")
            seedView.hide()
        // вглубь экран выезжает справа, обратно к монете слева
        stageEntrance.fromX = screen === "coin" ? -28 : 28
        stageEntrance.fromY = 0
        stageEntrance.play()
    }
    // пока монету не выбрали, открыта первая из показанных в списке
    readonly property var network: wallet.networks.find(n => n.id === coin) || shownNetworks[0] || ({})
    onCoinChanged: { screen = "coin"; receiveIndex = -1; addressFilter = 0; addressQuery = ""; stageEntrance.fromX = 0; stageEntrance.fromY = 10; stageEntrance.play() }
    // адрес приёма, выбранный человеком (номер в цепочке приёма); -1: первый свободный
    property int receiveIndex: -1
    // отбор в списке адресов: 0 все, 1 с монетами, 2 свободные, 3 сдача
    property int addressFilter: 0
    property string addressQuery
    readonly property var addressRows: {
        const many = network.many === true
        const query = addressQuery.trim().toLowerCase()
        let free = 0
        return (network.addresses || []).filter(a => {
            if (addressFilter === 1) return a.funded
            if (addressFilter === 2) return a.chain === 0 && !a.used
            if (addressFilter === 3) return a.chain === 1 && a.used
            // «Все»: использованные и три ближайших свободных адреса приёма
            if (!many || a.used) return true
            free += 1
            return a.chain === 0 && free <= 3
        }).filter(a => query.length === 0 || a.address.toLowerCase().includes(query)
                       || (a.label || "").toLowerCase().includes(query)).slice(0, 200)
    }
    // «Новый адрес»: у сетей с обходом следующий свободный, у остальных ещё один счёт
    function nextAddress() {
        if (network.many !== true) {
            receiveIndex = network.count || 1
            wallet.addAddress(network.id)
            return
        }
        const free = (network.addresses || []).filter(a => a.chain === 0 && !a.used).map(a => a.index)
        const current = (network.addresses || []).find(a => a.address === receiveAddress)
        // дальше обхода не уходим: адрес за его пределами кошелёк потом не найдёт
        const next = free.find(index => current && index > current.index)
        receiveIndex = next !== undefined ? next : (free.length > 0 ? free[0] : -1)
    }
    readonly property string torStatus: wallet.tor.status || "starting"
    readonly property var currentWallet: wallet.wallets.find(w => w.id === wallet.walletId) || ({})
    // кошельки по папкам базы: записи без папки идут первыми
    readonly property var walletGroups: {
        const names = [...new Set(wallet.wallets.map(w => w.group || ""))].sort()
        return names.map(name => ({ name: name, wallets: wallet.wallets.filter(w => (w.group || "") === name) }))
    }
    // суммы кошельков, открытых в этом сеансе: видны в списке кошельков
    property var seen: ({})
    onTotalKnownChanged: rememberTotal()
    onTotalChanged: rememberTotal()
    function rememberTotal() {
        if (!priced || !totalKnown || wallet.walletId.length === 0)
            return
        const next = Object.assign({}, seen)
        next[wallet.walletId] = money(total)
        seen = next
    }
    // сумма доезжает до нового значения, а не перескакивает
    property real shownTotal: total
    Behavior on shownTotal { enabled: Theme.motion; NumberAnimation { duration: 450; easing.type: Easing.OutCubic } }

    // где лежат ключи: база Keywarden или своё хранилище кошелька (свой движок и своя база)
    property var storage: ({})
    function loadStorage() {
        wallet.ask({ cmd: "storage" }, reply => {
            window.storage = reply
            if (reply.own === true)
                vault.switchProfile(reply.profile)
        })
    }
    // хранилище выбирается при запуске службы: после смены окно запускается заново
    function setStorage(own) {
        wallet.ask({ cmd: "set_storage", own: own }, reply => {
            if (reply.error !== undefined)
                toast.show(reply.error, true, false)
            else
                wallet.restart()
        })
    }
    Connections {
        target: vault
        // база своего хранилища появляется после первого пароля
        function onChanged() { if (window.storage.own === true && window.storage.exists === false) window.loadStorage() }
    }

    function openSettings() {
        wallet.loadSettings()
        screen = "settings"
    }
    // сети без монет свёрнуты одной строкой, пока человек их не раскроет
    property bool showEmpty: false
    // токены сети, которые стоит показывать: с остатком и не из неизвестных (их рассылают как мусор)
    function shownTokens(n) { return (n.tokens || []).filter(t => t.funded && t.origin !== "unknown") }
    readonly property var filled: wallet.networks.filter(n => !(n.state === "ready" && n.empty === true && shownTokens(n).length === 0))
    readonly property var hiddenCount: wallet.networks.length - filled.length
    readonly property var shownNetworks: showEmpty || wallet.showEmpty || filled.length === 0 ? wallet.networks : filled
    // строки списка слева: сеть, а под ней её токены
    readonly property var listRows: {
        const out = []
        for (const n of shownNetworks) {
            out.push({ net: n })
            for (const t of shownTokens(n))
                out.push({ net: n, token: t })
        }
        return out
    }
    // вкладка экрана монеты: "activity", "addresses" или "tokens"
    property string coinTab: "activity"
    // операция, у которой раскрыты подробности (номер транзакции)
    property string openMove
    readonly property bool hasTokens: ["eth", "bnb", "sol", "tron"].includes(network.id || "")
    // вкладки экрана монеты: связи адресов есть только у сетей с обходом адресов
    readonly property var coinTabs: [{ key: "activity", label: qsTr("Операции") }, { key: "addresses", label: qsTr("Адреса") }]
        .concat(hasTokens ? [{ key: "tokens", label: qsTr("Токены") }] : [])
        .concat(network.many === true ? [{ key: "links", label: qsTr("Связи") }] : [])
        .concat([{ key: "sign", label: qsTr("Подпись") }])
    onCoinTabsChanged: if (!coinTabs.some(tab => tab.key === coinTab)) coinTab = "activity"
    // операции спрашиваются, когда их вкладка на экране, а баланс уже есть
    readonly property bool wantActivity: !locked && screen === "coin" && (coinTab === "activity" || coinTab === "links")
                                         && network.state === "ready" && network.activity_state === undefined
    onWantActivityChanged: if (wantActivity) wallet.requestActivity(network.id)

    // общая стоимость кошелька: складывается из стоимости сетей, которые уже ответили
    readonly property bool priced: wallet.fiat.length > 0 && !wallet.testnet
    readonly property real total: wallet.networks.reduce((sum, n) => sum + (n.fiat_value || 0), 0)
    readonly property bool totalKnown: wallet.networks.length > 0 && wallet.networks.every(n => typeof n.fiat_value === "number" || n.state === "failed")
    function money(value) {
        const sign = { usd: "$", eur: "€", rub: "₽" }[wallet.fiat] || ""
        const parts = value.toFixed(2).split(".")
        return sign + parts[0].replace(/\B(?=(\d{3})+(?!\d))/g, " ") + "." + parts[1]
    }

    Shortcut { sequence: "Ctrl+L"; onActivated: vault.lock() }
    Shortcut { sequence: "Ctrl+,"; enabled: !window.locked; onActivated: window.openSettings() }
    Shortcut { sequence: "Ctrl+R"; enabled: !window.locked; onActivated: wallet.refresh("") }
    Shortcut { sequence: "F1"; enabled: !window.locked; onActivated: window.screen = "guide" }
    Shortcut { sequence: "Ctrl+K"; enabled: !window.locked; onActivated: searchPopup.open() }
    Shortcut { sequence: "Ctrl+N"; enabled: !window.locked; onActivated: { createForm.mode = "new"; window.screen = "create" } }
    Shortcut { sequence: "Ctrl+Shift+R"; enabled: !window.locked && window.network.watch !== true; onActivated: { window.screen = "seed"; seedView.start() } }
    Shortcut { sequence: "Ctrl+T"; enabled: !window.locked; onActivated: wallet.setSetting("testnet", !wallet.testnet) }
    // спрятать суммы на экране или показать снова
    function toggleHidden() {
        wallet.ask({ cmd: "settings" }, now => wallet.setSetting("hide_balances", now.hide_balances !== true))
    }
    Shortcut { sequence: "Ctrl+H"; enabled: !window.locked; onActivated: window.toggleHidden() }
    Shortcut { sequence: "Alt+Down"; enabled: !window.locked; onActivated: walletMenu.open() }
    // в поле ввода Ctrl+C копирует выделенное, как обычно
    Shortcut {
        sequence: "Ctrl+C"
        enabled: !window.locked && window.receiveAddress.length > 0
                 && !(window.activeFocusItem && window.activeFocusItem.selectedText !== undefined)
        onActivated: vault.copyText(window.receiveAddress, false)
    }
    Shortcut { sequence: "Escape"; enabled: !window.locked && window.screen !== "coin"; onActivated: window.screen = ["seed", "journal"].includes(window.screen) ? "settings" : "coin" }

    // адрес для получения выбранной монеты и его QR-код
    readonly property string receiveAddress: {
        const picked = receiveIndex >= 0 ? (network.addresses || []).find(a => a.chain === 0 && a.index === receiveIndex) : undefined
        return picked ? picked.address : (network.receive || network.address || "")
    }
    property int qrSize: 0
    property string qrCells
    // в QR адрес или, если запрошена сумма, ссылка на оплату с ней
    readonly property string qrText: receiveView.link.length > 0 ? receiveView.link : receiveAddress
    onQrTextChanged: {
        qrSize = 0
        qrCells = ""
        if (qrText.length > 0)
            wallet.requestQr(qrText)
    }
    Connections {
        target: wallet
        function onProblem(text) { toast.show(text, true, false) }
        function onDone(text) { toast.show(text, false, false) }
        function onQrReady(text, size, cells) {
            if (text !== window.qrText)
                return
            window.qrSize = size
            window.qrCells = cells
        }
    }

    // круглая кнопка действия с подписью; главная залита цветом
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

    component Label: Text {
        leftPadding: window.margin
        topPadding: 16
        bottomPadding: 8
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }

    RowLayout {
        anchors.fill: parent
        visible: !window.locked
        spacing: 0

        // обзор
        Rectangle {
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
                                        TapHandler { onTapped: { walletMenu.close(); createForm.mode = action.modelData.mode; window.screen = "create" } }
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
                        IconBtn { icon: "search"; tip: qsTr("Поиск") + "  Ctrl+K"; onClicked: searchPopup.open() }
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
                        // наблюдению подписывать нечем
                        enabled: window.network.state === "ready" && window.network.watch !== true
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
                        onClicked: { window.screen = "swap"; swapView.open() }
                    }
                    RoundAction {
                        icon: "timer"
                        label: qsTr("Стейкинг")
                        readonly property bool offered: ["sol", "tron"].includes(window.network.id || "")
                        enabled: offered && window.network.state === "ready"
                        tip: offered ? "" : qsTr("В этой сети стейкинга нет")
                        onClicked: { window.screen = "stake"; stakeView.open() }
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
                            window.screen = "seed"
                            seedView.start()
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
        }
        Rectangle { Layout.preferredWidth: 1; Layout.fillHeight: true; color: Theme.border }

        // экран справа
        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0

            // служба не работает или Tor не поднялся: без этого балансов не будет
            Rectangle {
                readonly property string problem: wallet.failure.length > 0 ? wallet.failure
                    : window.torStatus === "failed" ? (wallet.tor.error || qsTr("Tor не запустился")) : ""
                visible: problem.length > 0
                Layout.fillWidth: true
                Layout.preferredHeight: visible ? problemText.implicitHeight + 24 : 0
                color: Qt.alpha(Theme.danger, 0.12)
                Text {
                    id: problemText
                    x: window.margin
                    y: 12
                    width: parent.width - 2 * window.margin
                    wrapMode: Text.Wrap
                    text: parent.problem
                    color: Theme.text
                    font.pixelSize: Theme.fontLabel
                }
            }

            Item {
                Layout.fillWidth: true
                Layout.preferredHeight: 56
                IconBtn {
                    x: 12
                    anchors.verticalCenter: parent.verticalCenter
                    visible: window.screen !== "coin"
                    icon: "chevron-left"
                    tip: qsTr("Назад") + "  Esc"
                    onClicked: window.screen = ["seed", "journal"].includes(window.screen) ? "settings" : "coin"
                }
                Text {
                    anchors.centerIn: parent
                    text: window.screen === "receive" ? qsTr("Получить %1").arg(window.network.symbol || "")
                        : window.screen === "send" ? (wallet.sending.bare === "replace" ? qsTr("Замена перевода") : wallet.sending.bare === "stake" ? qsTr("Стейкинг")
                            : wallet.sending.bare === "swap" ? qsTr("Обмен")
                            : qsTr("Отправить %1").arg(window.network.symbol || ""))
                        : window.screen === "stake" ? qsTr("Стейкинг %1").arg(window.network.symbol || "")
                        : window.screen === "swap" ? qsTr("Обмен %1").arg(window.network.symbol || "")
                        : window.screen === "journal" ? qsTr("Журнал кошелька")
                        : window.screen === "guide" ? qsTr("Справка")
                        : window.screen === "create" ? qsTr("Новый кошелёк")
                        : window.screen === "settings" ? qsTr("Настройки кошелька")
                        : window.screen === "seed" ? qsTr("Сид-фраза кошелька") : (window.network.name || "")
                    color: Theme.text
                    font.pixelSize: Theme.fontBody
                    font.weight: Font.DemiBold
                }
                Row {
                    anchors.right: parent.right
                    anchors.rightMargin: 12
                    anchors.verticalCenter: parent.verticalCenter
                    visible: window.screen === "coin" && window.network.id !== undefined
                    spacing: 2
                    IconBtn { icon: "refresh-cw"; tip: qsTr("Обновить баланс"); onClicked: wallet.refresh(window.network.id) }
                    // у наблюдения и отдельного ключа счёта нет: менять нечего
                    IconBtn { visible: window.network.watch !== true; icon: "settings"; tip: qsTr("Вид адреса и счёт"); onClicked: window.screen = "receive" }
                }
            }

            // один экран по центру, не шире удобной для чтения колонки
            Item {
                id: stage
                Layout.fillWidth: true
                Layout.fillHeight: true
                // в широком окне колонка растёт вместе с ним, иначе экран теряется рядом со списком
                readonly property int column: Math.min(Math.max(480, Math.round(width * 0.5)), 620, width - 2 * window.margin)
                // смена экрана и монеты: содержимое проявляется с небольшим сдвигом
                Entrance { id: stageEntrance; target: stage }

                // монета: остаток, адрес для получения, адреса
                Flickable {
                    visible: window.screen === "coin" && window.network.id !== undefined
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: stage.column
                    height: parent.height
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
                                : window.network.watch ? qsTr("Только наблюдение: подписать нечем")
                                : (window.network.fiat || "")
                            color: window.network.state === "failed" ? Theme.danger : Theme.muted
                            font.pixelSize: Theme.fontLabel
                        }

                        Label { leftPadding: 0; topPadding: 28; text: qsTr("Адрес для получения") }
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
                                    onClicked: { settingsView.section = "networks"; window.openSettings() }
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
                                        border.color: move.modelData.failed ? Theme.danger : move.modelData.pending ? Theme.warn : Theme.border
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
                                            text: move.modelData.failed ? qsTr("Не прошла")
                                                : move.modelData.pending ? (move.modelData.incoming ? qsTr("Поступает") : qsTr("Отправляется"))
                                                : move.modelData.incoming ? qsTr("Получено") : qsTr("Отправлено")
                                            color: Theme.text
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
                                        visible: move.modelData.replaceable === true && window.network.watch !== true
                                        anchors.right: parent.right
                                        anchors.rightMargin: 10
                                        anchors.verticalCenter: parent.verticalCenter
                                        spacing: 6
                                        function replace(cancel) {
                                            window.screen = "send"
                                            wallet.replaceStuck(window.network.id, move.modelData.txid, cancel)
                                        }
                                        Btn { implicitHeight: Theme.controlSmall; text: qsTr("Ускорить"); onClicked: moveActions.replace(false) }
                                        Btn { implicitHeight: Theme.controlSmall; text: qsTr("Отменить перевод"); onClicked: moveActions.replace(true) }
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
                                            onClicked: { labelPopup.address = line.modelData.address; labelPopup.ask(line.modelData.label || "") }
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

                // настройки: строкам с полями нужна колонка пошире обычной
                WalletSettings {
                    id: settingsView
                    visible: window.screen === "settings"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: Math.min(640, stage.width - 2 * window.margin)
                    height: parent.height
                    walletTitle: window.currentWallet.title || ""
                    walletLook: window.currentWallet
                    storage: window.storage
                    onStorageWanted: own => window.setStorage(own)
                    onSeedRequested: { window.screen = "seed"; seedView.start() }
                    onJournalRequested: window.screen = "journal"
                }

                // справка: как пользоваться кошельком и чего остерегаться
                WalletGuide {
                    visible: window.screen === "guide"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: Math.min(640, stage.width - 2 * window.margin)
                    height: parent.height
                }

                // журнал кошелька: что он делает прямо сейчас
                WalletJournal {
                    visible: window.screen === "journal"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: Math.min(760, stage.width - 2 * window.margin)
                    height: parent.height
                }

                // сид-фраза открытого кошелька
                WalletSeed {
                    id: seedView
                    visible: window.screen === "seed"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: stage.column
                    height: parent.height
                    onClosed: window.screen = "settings"
                }

                // новый кошелёк: своя фраза, импорт или наблюдение
                WalletCreate {
                    id: createForm
                    visible: window.screen === "create"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: stage.column
                    height: parent.height
                    onClosed: window.screen = "coin"
                }

                // отправить: получатели, сумма, комиссия, монеты
                WalletSend {
                    visible: window.screen === "send"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: stage.column
                    height: parent.height
                    network: window.network
                    fromIndex: Math.max(0, window.receiveIndex)
                    onFromPicked: index => { window.receiveIndex = index; wallet.prepareSend(window.network.id, index) }
                    onClosed: {
                        // после операции стейкинга человек возвращается к своим стейкам
                        if (wallet.sending.bare === "stake") {
                            stakeView.settle = true
                            window.screen = "stake"
                            stakeView.open()
                        } else {
                            window.screen = "coin"
                        }
                    }
                }

                // обмен: внутри сети и в другую сеть
                WalletSwap {
                    id: swapView
                    visible: window.screen === "swap"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: stage.column
                    height: parent.height
                    network: window.network
                    fromIndex: Math.max(0, window.receiveIndex)
                    onFromPicked: index => { window.receiveIndex = index; swapView.open() }
                }

                // стейкинг: ресурсы и голоса TRON, счета стейка Solana
                WalletStake {
                    id: stakeView
                    visible: window.screen === "stake"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: stage.column
                    height: parent.height
                    network: window.network
                    fromIndex: Math.max(0, window.receiveIndex)
                    onFromPicked: index => { window.receiveIndex = index; stakeView.open() }
                }

                // получить: QR и адрес, выбор адреса, вид адреса, счёт и путь ключа
                WalletReceive {
                    id: receiveView
                    visible: window.screen === "receive"
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: stage.column
                    height: parent.height
                    network: window.network
                    address: window.receiveAddress
                    qrSize: window.qrSize
                    qrCells: window.qrCells
                    onPicked: index => window.receiveIndex = index
                    onNextWanted: window.nextAddress()
                    onLabelWanted: (address, label) => { labelPopup.address = address; labelPopup.ask(label) }
                    onAllWanted: { window.coinTab = "addresses"; window.screen = "coin" }
                    // у каждого запроса свой адрес: дальше принимаем на следующий
                    onRequestKept: { window.nextAddress(); toast.show(qsTr("Запрос сохранён, адрес получения сменён"), false, false) }
                }
            }
        }
    }

    LockScreen {
        id: lockScreen
        anchors.fill: parent
        visible: window.locked
        walletMode: true
        ownStorage: window.storage.own === true
        // базы своего хранилища ещё нет: её создаёт первый ввод пароля
        ownDb: window.storage.own === true && window.storage.exists === false ? window.storage.db : ""
        onStorageWanted: own => window.setStorage(own)
    }
    Toast { id: toast; locked: window.locked }
    WalletSearch {
        id: searchPopup
        parent: Overlay.overlay
        onPicked: hit => {
            if (hit.kind === "wallet") {
                wallet.open(hit.id)
            } else if (hit.kind === "contact") {
                vault.copyText(hit.address, false)
            } else {
                // сеть могла быть свёрнута среди пустых
                window.showEmpty = true
                window.coin = hit.coin
                window.screen = "coin"
                if (hit.kind === "address") {
                    // список адресов сразу отфильтрован до найденного
                    window.coinTab = "addresses"
                    window.addressQuery = hit.address
                }
            }
        }
    }
    NamePopup {
        id: labelPopup
        property string address
        title: qsTr("Метка адреса")
        placeholder: qsTr("От кого или за что")
        allowEmpty: true
        onAccepted: name => wallet.setLabel(window.network.id, address, name)
    }
}
