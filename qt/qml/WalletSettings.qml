import QtQuick
import QtQuick.Controls

// Настройки кошелька: общие, этот кошелёк, сети и серверы, переводы, приватность, безопасность.
Item {
    id: page

    readonly property var settings: wallet.settings
    readonly property bool loaded: settings.networks !== undefined
    // раздел на экране: general, wallet, networks, transfers, privacy, security
    property string section: "general"
    property string walletTitle
    // цвет и значок открытого кошелька: color_index и icon
    property var walletLook: ({})
    function setLook(color, icon) {
        wallet.ask({ cmd: "set_look", color: color, icon: icon }, reply => {
            // сменился только вид: сети заново не опрашиваем
            if (reply.error === undefined)
                wallet.load(false)
        })
    }
    signal seedRequested()
    signal journalRequested()
    // где лежат ключи: own, db_shown
    property var storage: ({})
    signal storageWanted(bool own)
    property string transferNote
    property bool transferFailed: false
    property bool transferring: false
    function transfer() {
        if (transferPassword.text.length === 0 || transferring)
            return
        transferring = true
        transferNote = ""
        wallet.ask({ cmd: "transfer", password: transferPassword.text }, reply => {
            page.transferring = false
            page.transferFailed = reply.error !== undefined
            page.transferNote = reply.error !== undefined ? reply.error : reply.text
            if (reply.error === undefined)
                wallet.load()
        })
        // введённое в поле не остаётся: служба своё уже получила
        transferPassword.clear()
    }
    // сеть, у которой открыт выбор сервера
    property var picking: ({})
    property var pinged: []
    property bool pinging: false

    function minutes(value, off) { return value === 0 ? off : qsTr("%1 мин").arg(value) }
    function openServers(network) {
        picking = network
        pinged = []
        pinging = true
        servers.open()
        wallet.pingServers(network.id)
    }
    Connections {
        target: wallet
        function onServersPinged(coin, list) {
            if (coin !== page.picking.id)
                return
            page.pinged = list
            page.pinging = false
        }
    }

    // выбор из нескольких значений кнопками в строке настройки
    component Choice: Row {
        id: choice
        property var options: []
        property var current
        signal picked(var value)
        spacing: 6
        Repeater {
            model: choice.options
            Rectangle {
                id: option
                required property var modelData
                readonly property bool on: choice.current === modelData.value
                width: optionText.implicitWidth + 20
                height: Theme.controlSmall
                radius: Theme.radius
                color: on ? Qt.alpha(Theme.accent, 0.16) : optionHover.hovered ? Theme.hover : Theme.clear
                Behavior on color { ColorAnimation { duration: Theme.fast } }
                border.color: on ? Theme.accent : Theme.border
                Accessible.role: Accessible.RadioButton
                Accessible.name: modelData.label
                HoverHandler { id: optionHover; cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: choice.picked(option.modelData.value) }
                Text { id: optionText; anchors.centerIn: parent; text: option.modelData.label; color: Theme.text; font.pixelSize: Theme.fontSmall }
            }
        }
    }

    Text {
        visible: !page.loaded
        anchors.centerIn: parent
        text: qsTr("Загружаем настройки…")
        color: Theme.muted
        font.pixelSize: Theme.fontLabel
    }

    // разделы одной строкой сверху
    Flickable {
        id: tabs
        visible: page.loaded
        width: parent.width
        height: 36
        contentWidth: tabRow.width
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        Row {
            id: tabRow
            spacing: 6
            Repeater {
                model: [
                    { key: "general", label: qsTr("Общие") },
                    { key: "wallet", label: qsTr("Кошелёк") },
                    { key: "networks", label: qsTr("Сети") },
                    { key: "transfers", label: qsTr("Переводы") },
                    { key: "privacy", label: qsTr("Приватность") },
                    { key: "security", label: qsTr("Безопасность") }
                ]
                Rectangle {
                    id: tab
                    required property var modelData
                    readonly property bool on: page.section === modelData.key
                    width: tabText.implicitWidth + 24
                    height: 32
                    radius: Theme.radius
                    color: on ? Theme.selected : tabHover.hovered ? Theme.hover : Theme.clear
                    Behavior on color { ColorAnimation { duration: Theme.fast } }
                    Accessible.role: Accessible.PageTab
                    Accessible.name: modelData.label
                    HoverHandler { id: tabHover; cursorShape: Qt.PointingHandCursor }
                    TapHandler { onTapped: page.section = tab.modelData.key }
                    Text { id: tabText; anchors.centerIn: parent; text: tab.modelData.label; color: tab.on ? Theme.text : Theme.muted; font.pixelSize: Theme.fontLabel; font.weight: tab.on ? Font.Medium : Font.Normal }
                }
            }
        }
    }

    Flickable {
        visible: page.loaded
        anchors.top: tabs.bottom
        anchors.topMargin: 16
        anchors.bottom: parent.bottom
        width: parent.width
        contentHeight: body.height + 32
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}

        Column {
            id: body
            width: parent.width
            spacing: 24

            // ---- общие
            Card {
                visible: page.section === "general"
                title: qsTr("Стоимость")
                note: qsTr("Сколько стоят монеты в обычных деньгах. Курсы спрашиваются одним запросом на все сети, через Tor: по нему не видно, что у вас есть")
                SettingRow {
                    kind: "custom"
                    title: qsTr("Показывать в")
                    Choice {
                        options: [{ value: "", label: qsTr("Выкл") }].concat((page.settings.fiats || []).map(f => ({ value: f.code, label: f.sign + " " + f.code.toUpperCase() })))
                        current: page.settings.fiat
                        onPicked: value => wallet.setSetting("fiat", value)
                    }
                }
            }
            Card {
                visible: page.section === "general"
                title: qsTr("Обновление и ротация")
                note: qsTr("Что кошелёк делает сам, без нажатий")
                SettingRow {
                    kind: "custom"
                    title: qsTr("Балансы")
                    hint: qsTr("Как часто спрашивать сети заново")
                    Choice {
                        options: (page.settings.refresh_choices || []).map(m => ({ value: m, label: page.minutes(m, qsTr("вручную")) }))
                        current: page.settings.refresh_minutes
                        onPicked: value => wallet.setSetting("refresh_minutes", value)
                    }
                }
                SettingRow {
                    kind: "custom"
                    title: qsTr("Личность Tor")
                    hint: qsTr("Как часто менять цепочки для всех запросов")
                    Choice {
                        options: (page.settings.tor_rotate_choices || []).map(m => ({ value: m, label: page.minutes(m, qsTr("вручную")) }))
                        current: page.settings.tor_rotate_minutes
                        onPicked: value => wallet.setSetting("tor_rotate_minutes", value)
                    }
                }
            }
            Card {
                visible: page.section === "general"
                title: qsTr("Режим и список")
                note: qsTr("В Testnet монеты ничего не стоят, их бесплатно раздают краны: удобно для пробы без риска")
                SettingRow { title: qsTr("Работать в Testnet"); value: page.settings.testnet === true; onChanged: next => wallet.setSetting("testnet", next) }
                SettingRow { title: qsTr("Показывать в списке и сети без монет"); value: page.settings.show_empty === true; onChanged: next => wallet.setSetting("show_empty", next) }
            }

            Card {
                visible: page.section === "general"
                title: qsTr("Язык")
                note: qsTr("Хранится на этом компьютере. После смены кошелёк запустится заново")
                SettingRow {
                    kind: "custom"
                    title: qsTr("Язык интерфейса")
                    Select {
                        width: 220
                        model: vault.languages
                        textRole: "name"
                        valueRole: "code"
                        Component.onCompleted: currentIndex = Math.max(0, indexOfValue(vault.language))
                        onActivated: {
                            vault.setLanguage(currentValue)
                            // язык читается при запуске и окном, и службой кошелька
                            wallet.restart()
                        }
                    }
                }
            }
            Card {
                visible: page.section === "general"
                title: qsTr("Журнал")
                note: qsTr("Что кошелёк делает прямо сейчас: запросы к серверам сетей и обращения к Keywarden. Секретов в журнале нет")
                SettingRow {
                    kind: "custom"
                    title: qsTr("Журнал кошелька")
                    Btn { icon: "list"; text: qsTr("Открыть"); onClicked: page.journalRequested() }
                }
            }

            // ---- этот кошелёк
            Card {
                visible: page.section === "wallet"
                title: qsTr("Этот кошелёк")
                note: qsTr("Название видно только вам. Удаление убирает запись из хранилища, монеты остаются в сети")
                SettingRow {
                    id: renameRow
                    kind: "text"
                    title: qsTr("Название")
                    placeholder: qsTr("Название кошелька")
                    text: page.walletTitle
                }
                SettingRow {
                    kind: "custom"
                    title: qsTr("Цвет")
                    Row {
                        spacing: 6
                        Repeater {
                            model: page.settings.look_colors || []
                            Rectangle {
                                id: swatch
                                required property string modelData
                                required property int index
                                readonly property bool on: page.walletLook.color_index === index
                                width: 22
                                height: 22
                                radius: 11
                                color: modelData
                                border.width: on ? 2 : 0
                                border.color: Theme.text
                                Accessible.role: Accessible.RadioButton
                                Accessible.name: qsTr("Цвет %1").arg(index + 1)
                                HoverHandler { cursorShape: Qt.PointingHandCursor }
                                TapHandler { onTapped: page.setLook(swatch.index, page.walletLook.icon || "wallet") }
                            }
                        }
                    }
                }
                SettingRow {
                    kind: "custom"
                    title: qsTr("Значок")
                    Row {
                        spacing: 4
                        Repeater {
                            model: page.settings.look_icons || []
                            Rectangle {
                                id: glyph
                                required property string modelData
                                readonly property bool on: page.walletLook.icon === modelData
                                width: 28
                                height: 28
                                radius: Theme.radius
                                color: on ? Qt.alpha(page.walletLook.color || Theme.accent, 0.18) : glyphHover.hovered ? Theme.hover : Theme.clear
                                Behavior on color { ColorAnimation { duration: Theme.fast } }
                                border.color: on ? (page.walletLook.color || Theme.accent) : Theme.clear
                                Accessible.role: Accessible.RadioButton
                                Accessible.name: modelData
                                HoverHandler { id: glyphHover; cursorShape: Qt.PointingHandCursor }
                                TapHandler { onTapped: page.setLook(page.walletLook.color_index || 0, glyph.modelData) }
                                Icon { anchors.centerIn: parent; name: "glyph-" + glyph.modelData; color: glyph.on ? (page.walletLook.color || Theme.accent) : Theme.muted }
                            }
                        }
                    }
                }
                SettingRow {
                    kind: "custom"
                    title: qsTr("Сид-фраза")
                    hint: qsTr("Показать слова, чтобы переписать на бумагу. Нужен PIN или мастер-пароль")
                    Btn { icon: "eye"; text: qsTr("Показать"); onClicked: page.seedRequested() }
                }
                SettingRow {
                    kind: "custom"
                    title: qsTr("Удаление")
                    hint: qsTr("Запись уйдёт в корзину хранилища. Без записанной сид-фразы доступ к монетам пропадёт")
                    Btn { danger: true; icon: "trash"; text: qsTr("Удалить кошелёк"); onClicked: confirmDelete.open() }
                }
                footer: Btn {
                    primary: true
                    text: qsTr("Переименовать")
                    enabled: renameRow.text.trim().length > 0 && renameRow.text.trim() !== page.walletTitle
                    onClicked: wallet.renameWallet(renameRow.text.trim())
                }
            }

            // ---- сети и серверы
            Card {
                visible: page.section === "networks"
                title: qsTr("Сети и серверы")
                note: qsTr("Выключенная сеть не показывается и не опрашивается. Сервер выбирается из открытых или задаётся свой")
                Repeater {
                    model: page.settings.networks || []
                    SettingRow {
                        id: networkRow
                        required property var modelData
                        kind: "custom"
                        title: modelData.name
                        hint: modelData.server.length > 0 ? modelData.server : qsTr("по умолчанию: %1").arg(modelData.default_server)
                        Btn { implicitHeight: Theme.controlSmall; icon: "server"; text: qsTr("Сервер"); onClicked: page.openServers(networkRow.modelData) }
                        Rectangle {
                            anchors.verticalCenter: parent.verticalCenter
                            width: 38
                            height: 22
                            radius: 11
                            color: networkRow.modelData.shown ? Theme.accent : Theme.selected
                            border.color: networkRow.modelData.shown ? Theme.accent : Theme.fieldBorder
                            Accessible.role: Accessible.CheckBox
                            Accessible.name: qsTr("Показывать сеть %1").arg(networkRow.modelData.name)
                            Rectangle { width: 16; height: 16; radius: Theme.radius; y: 3; x: networkRow.modelData.shown ? 19 : 3; color: networkRow.modelData.shown ? Theme.accentText : Theme.muted }
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                            TapHandler { onTapped: wallet.showNetwork(networkRow.modelData.id, !networkRow.modelData.shown) }
                        }
                    }
                }
            }
            Card {
                visible: page.section === "networks"
                title: qsTr("Серверы истории")
                note: qsTr("Историю и список токенов этих сетей отдаёт не нода, а сервер-обозреватель. Свой сервер должен быть того же вида. Пустое поле: сервер по умолчанию")
                Repeater {
                    model: (page.settings.networks || []).filter(n => n.history_default !== null || n.history_server.length > 0)
                    SettingRow {
                        required property var modelData
                        kind: "text"
                        title: modelData.name
                        placeholder: modelData.history_default || qsTr("открытого сервера нет")
                        value: modelData.history_server
                        onChanged: next => wallet.setServer(modelData.id, String(next), true)
                    }
                }
            }

            // ---- переводы
            Card {
                visible: page.section === "transfers"
                title: qsTr("Переводы")
                note: qsTr("С какой скорости начинает форма перевода. В самой форме её всегда можно сменить")
                SettingRow {
                    kind: "custom"
                    title: "Bitcoin, Litecoin, Dogecoin"
                    Choice {
                        options: [{ value: 0, label: qsTr("За сутки") }, { value: 1, label: qsTr("За час") }, { value: 2, label: qsTr("Следующий блок") }]
                        current: page.settings.send_speed
                        onPicked: value => wallet.setSetting("send_speed", value)
                    }
                }
                SettingRow {
                    kind: "custom"
                    title: "Ethereum, BNB"
                    Choice {
                        options: [{ value: 0, label: qsTr("Не спеша") }, { value: 1, label: qsTr("Обычно") }, { value: 2, label: qsTr("Быстро") }]
                        current: page.settings.evm_speed
                        onPicked: value => wallet.setSetting("evm_speed", value)
                    }
                }
                SettingRow {
                    kind: "custom"
                    title: "Solana"
                    hint: qsTr("Приоритет перевода")
                    Choice {
                        options: [{ value: 0, label: qsTr("Без доплаты") }, { value: 1, label: qsTr("Выше") }, { value: 2, label: qsTr("Высокий") }]
                        current: page.settings.sol_priority
                        onPicked: value => wallet.setSetting("sol_priority", value)
                    }
                }
                SettingRow {
                    kind: "custom"
                    title: qsTr("Замороженные монеты")
                    hint: (page.settings.frozen || 0) > 0 ? qsTr("во всех кошельках: %1").arg(page.settings.frozen) : qsTr("нет")
                    Btn { implicitHeight: Theme.controlSmall; enabled: (page.settings.frozen || 0) > 0; text: qsTr("Разморозить все"); onClicked: wallet.unfreezeAll() }
                }
            }

            // ---- приватность
            Card {
                visible: page.section === "privacy"
                title: "Tor"
                note: qsTr("Кошелёк выходит в сеть только через Tor. О каждом адресе сервер спрашивается отдельной цепочкой")
                SettingRow {
                    kind: "custom"
                    title: qsTr("Состояние")
                    Text {
                        readonly property string status: (wallet.tor.status || "starting")
                        anchors.verticalCenter: parent.verticalCenter
                        text: status === "ready" ? qsTr("подключён") : status === "failed" ? qsTr("не запустился") : qsTr("запускается…")
                        color: status === "ready" ? Theme.good : status === "failed" ? Theme.danger : Theme.warn
                        font.pixelSize: Theme.fontLabel
                    }
                }
                SettingRow {
                    kind: "custom"
                    title: qsTr("Личность")
                    hint: qsTr("Все следующие запросы пойдут новыми цепочками")
                    Btn { implicitHeight: Theme.controlSmall; icon: "refresh-cw"; text: qsTr("Новая личность"); onClicked: wallet.newIdentity() }
                }
            }
            Card {
                visible: page.section === "privacy"
                title: qsTr("Сторонние серверы")
                note: qsTr("Ноды сетей нужны всегда. Серверы-обозреватели нужны только для истории и поиска токенов: им виден адрес, о котором вы спрашиваете")
                SettingRow { title: qsTr("Спрашивать серверы-обозреватели"); hint: qsTr("История и токены"); value: page.settings.indexers === true; onChanged: next => wallet.setSetting("indexers", next) }
            }
            Card {
                visible: page.section === "privacy"
                title: qsTr("Суммы")
                SettingRow { title: qsTr("Скрывать балансы на экране"); hint: qsTr("Вместо сумм точки, пока настройка включена"); value: page.settings.hide_balances === true; onChanged: next => wallet.setSetting("hide_balances", next) }
            }

            // ---- безопасность
            Card {
                visible: page.section === "security"
                title: qsTr("Хранилище ключей")
                note: qsTr("Где лежат сид-фразы и кто подписывает переводы. После смены кошелёк запустится заново")
                SettingRow {
                    kind: "custom"
                    title: qsTr("Режим")
                    hint: page.storage.own === true ? qsTr("Отдельная база с своим мастер-паролем: %1").arg(page.storage.db_shown || "")
                                                    : qsTr("База Keywarden: кошельки лежат рядом с паролями")
                    Choice {
                        options: [{ value: false, label: "Keywarden" }, { value: true, label: qsTr("Своё хранилище") }]
                        current: page.storage.own === true
                        onPicked: value => { if (value !== (page.storage.own === true)) page.storageWanted(value) }
                    }
                }
                SettingRow {
                    kind: "custom"
                    title: page.storage.own === true ? qsTr("Забрать кошельки из Keywarden") : qsTr("Забрать кошельки из своего хранилища")
                    hint: page.transferNote.length > 0 ? page.transferNote
                        : page.storage.own === true ? qsTr("Нужен пароль базы Keywarden: им она открывается и им же подтверждается выдача фраз. Одинаковые кошельки пропускаются, в источнике ничего не меняется")
                        : qsTr("Нужен пароль своего хранилища: им оно открывается и им же подтверждается выдача фраз. Одинаковые кошельки пропускаются, в источнике ничего не меняется")
                    Row {
                        spacing: 8
                        Input {
                            id: transferPassword
                            width: 170
                            echoMode: TextInput.Password
                            placeholderText: qsTr("Мастер-пароль")
                            onAccepted: page.transfer()
                        }
                        Btn { enabled: !page.transferring && transferPassword.text.length > 0; text: qsTr("Перенести"); onClicked: page.transfer() }
                    }
                }
            }
            Card {
                visible: page.section === "security"
                title: qsTr("Безопасность")
                note: qsTr("Ключи и сид-фразы хранит Keywarden. Кошелёк получает их на экран только после PIN или мастер-пароля")
                SettingRow {
                    visible: page.settings.spend_auth !== null && page.settings.spend_auth !== undefined
                    title: qsTr("Просить PIN или мастер-пароль перед переводом")
                    value: page.settings.spend_auth === true
                    onChanged: next => wallet.setKeywardenPrefs({ spend_auth: next })
                }
                SettingRow {
                    visible: page.settings.autolock_minutes !== null && page.settings.autolock_minutes !== undefined
                    kind: "custom"
                    title: qsTr("Блокировка при простое")
                    Choice {
                        options: (page.settings.autolock_choices || []).map(m => ({ value: m, label: page.minutes(m, qsTr("Выкл")) }))
                        current: page.settings.autolock_minutes
                        onPicked: value => wallet.setKeywardenPrefs({ autolock_minutes: value })
                    }
                }
                SettingRow {
                    kind: "custom"
                    title: qsTr("Сид-фраза на экране")
                    hint: qsTr("Через сколько показанная фраза прячется сама")
                    Choice {
                        options: (page.settings.seed_choices || []).map(s => ({ value: s, label: qsTr("%1 с").arg(s) }))
                        current: page.settings.seed_seconds
                        onPicked: value => wallet.setSetting("seed_seconds", value)
                    }
                }
                footer: Btn { icon: "lock"; text: qsTr("Заблокировать сейчас"); onClicked: vault.lock() }
            }
        }
    }

    // выбор сервера сети: открытые серверы с замером и свой адрес
    Sheet {
        id: servers
        width: 520
        contentItem: Column {
            spacing: 12
            Text { text: qsTr("Сервер сети %1").arg(page.picking.name || ""); color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
            Text {
                width: parent.width
                wrapMode: Text.Wrap
                text: qsTr("Открытые серверы без ключа и учётной записи. Время ответа замерено тем же путём, каким ходит кошелёк")
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }
            Text { visible: page.pinging; text: qsTr("Замеряем через Tor…"); color: Theme.muted; font.pixelSize: Theme.fontLabel }
            Column {
                width: parent.width
                Repeater {
                    model: page.pinged
                    Rectangle {
                        id: line
                        required property var modelData
                        width: parent.width
                        height: 44
                        radius: Theme.radiusRow
                        color: lineHover.hovered ? Theme.hover : line.modelData.chosen ? Theme.selected : Theme.clear
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: modelData.url
                        HoverHandler { id: lineHover; cursorShape: Qt.PointingHandCursor }
                        TapHandler { onTapped: { wallet.setServer(page.picking.id, line.modelData.url, false); servers.close() } }
                        Text {
                            x: 10
                            anchors.verticalCenter: parent.verticalCenter
                            width: parent.width - marks.width - 30
                            text: line.modelData.url
                            color: Theme.text
                            font.family: Theme.mono
                            font.pixelSize: Theme.fontSmall
                            elide: Text.ElideMiddle
                        }
                        Row {
                            id: marks
                            anchors.right: parent.right
                            anchors.rightMargin: 10
                            anchors.verticalCenter: parent.verticalCenter
                            spacing: 6
                            Badge { visible: line.modelData.default; text: qsTr("по умолчанию") }
                            Badge { visible: line.modelData.fastest; text: qsTr("быстрее всех"); tone: Theme.good; fill: Theme.goodSurface }
                            Text {
                                anchors.verticalCenter: parent.verticalCenter
                                text: line.modelData.ms !== null && line.modelData.ms !== undefined ? qsTr("%1 мс").arg(line.modelData.ms) : qsTr("не отвечает")
                                color: line.modelData.ms !== null && line.modelData.ms !== undefined ? Theme.text : Theme.danger
                                font.pixelSize: Theme.fontSmall
                            }
                            Icon { visible: line.modelData.chosen; anchors.verticalCenter: parent.verticalCenter; name: "check"; color: Theme.accentInk }
                        }
                    }
                }
            }
            Row {
                width: parent.width
                spacing: 8
                Input {
                    id: own
                    width: parent.width - ownButton.width - 8
                    font.pixelSize: Theme.fontLabel
                    placeholderText: page.picking.server_kind || ""
                    onAccepted: ownButton.clicked()
                }
                Btn {
                    id: ownButton
                    text: qsTr("Свой сервер")
                    enabled: own.text.trim().length > 0
                    onClicked: { wallet.setServer(page.picking.id, own.text.trim(), false); own.clear(); servers.close() }
                }
            }
            Row {
                anchors.right: parent.right
                spacing: 8
                Btn { icon: "refresh-cw"; text: qsTr("Замерить снова"); enabled: !page.pinging; onClicked: { page.pinging = true; wallet.pingServers(page.picking.id) } }
                Btn { text: qsTr("Закрыть"); onClicked: servers.close() }
            }
        }
    }

    // удаление кошелька: спрашиваем ещё раз, действие не из тех, что делают случайно
    Sheet {
        id: confirmDelete
        width: 440
        contentItem: Column {
            spacing: 14
            Text { text: qsTr("Удалить кошелёк «%1»?").arg(page.walletTitle); color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
            Text {
                width: parent.width
                wrapMode: Text.Wrap
                text: qsTr("Запись уйдёт в корзину хранилища. Монеты останутся в сети, но без записанной сид-фразы доступ к ним пропадёт вместе с записью.")
                color: Theme.muted
                font.pixelSize: Theme.fontLabel
            }
            Row {
                anchors.right: parent.right
                spacing: 8
                Btn { text: qsTr("Отмена"); onClicked: confirmDelete.close() }
                Btn { danger: true; icon: "trash"; text: qsTr("Удалить кошелёк"); onClicked: { confirmDelete.close(); wallet.deleteWallet() } }
            }
        }
    }
}
