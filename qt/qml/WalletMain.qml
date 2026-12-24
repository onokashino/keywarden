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
    onLockedChanged: {
        if (!locked)
            return wallet.load()
        // фраза на экране не должна пережить блокировку и снова появиться после разблокировки
        seedView.hide()
        createForm.leave()
        lockScreen.focusInput()
    }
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
        .concat(["eth", "bnb", "tron"].includes(network.id || "") ? [{ key: "approvals", label: qsTr("Разрешения") }] : [])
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
    Shortcut { sequence: "Ctrl+K"; enabled: !window.locked; onActivated: window.openSearch() }
    Shortcut { sequence: "Ctrl+N"; enabled: !window.locked; onActivated: window.startCreate("new") }
    Shortcut { sequence: "Ctrl+Shift+R"; enabled: !window.locked && window.network.watch !== true; onActivated: window.showSeed() }
    Shortcut { sequence: "Ctrl+T"; enabled: !window.locked; onActivated: wallet.setSetting("testnet", !wallet.testnet) }
    // действия, которые зовут левая колонка и экран монеты (WalletOverview, WalletCoin)
    function startCreate(mode) { createForm.mode = mode; screen = "create" }
    function openSearch() { searchPopup.open() }
    function openSwap() { screen = "swap"; swapView.open() }
    function openStake() { screen = "stake"; stakeView.open() }
    function showSeed() { screen = "seed"; seedView.start() }
    function openNetworkSettings() { settingsView.section = "networks"; openSettings() }
    function labelAddress(address, label) { labelPopup.address = address; labelPopup.ask(label) }
    // спрятать суммы на экране или показать снова
    function toggleHidden() {
        wallet.ask({ cmd: "settings" }, now => wallet.setSetting("hide_balances", now.hide_balances !== true))
    }
    Shortcut { sequence: "Ctrl+H"; enabled: !window.locked; onActivated: window.toggleHidden() }
    Shortcut { sequence: "Alt+Down"; enabled: !window.locked; onActivated: overview.openWalletMenu() }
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

    RowLayout {
        anchors.fill: parent
        visible: !window.locked
        spacing: 0

        // обзор
        WalletOverview {
            id: overview
            window: window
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
                            : wallet.sending.bare === "revoke" ? qsTr("Отзыв разрешения")
                            : wallet.sending.bare === "child" ? qsTr("Ускорение перевода")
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
                WalletCoin {
                    window: window
                    visible: window.screen === "coin" && window.network.id !== undefined
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: stage.column
                    height: parent.height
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
