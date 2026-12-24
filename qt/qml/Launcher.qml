import QtQuick
import QtQuick.Controls

// Лаунчер: `keywarden-qt --launcher`, окно поверх всего по горячей клавише.
// Enter копирует пароль (с --autotype печатает запись в окно), Ctrl+U логин, Ctrl+T код 2FA.
// После действия окно закрывается: буфер обслуживает служба, а не этот процесс.
Window {
    id: window

    width: 720
    height: 600
    visible: false
    title: "Keywarden"
    color: "transparent"
    flags: Qt.Dialog | Qt.FramelessWindowHint

    readonly property bool locked: vault.locked || !vault.connected
    readonly property bool usePin: locked && vault.quickUnlock
    onLockedChanged: if (!locked) { input.clear(); vault.search(""); vault.loadSettings() }
    Component.onCompleted: input.forceActiveFocus()
    onVisibleChanged: if (visible) entrance.play()
    Entrance { id: entrance; target: card }

    // ключ SSH с сервером: Enter открывает терминал с ssh (выключается в настройках)
    function connects(row) {
        return row.kind === "ssh_key" && row.url.length > 0 && vault.prefs.ssh_connect !== false
    }

    // Enter пришёл раньше ответа на поиск: действие ждёт новый список, иначе оно ушло бы
    // на запись из прежней выдачи (с автовводом это чужой пароль в чужую форму)
    property string pending: ""
    function request(field) {
        if (vault.searching)
            pending = field
        else
            act(field)
    }

    function act(field) {
        if (!list.currentItem)
            return
        if (field === "password" && autotypeMode)
            vault.autotype(list.currentItem.entryId)
        else if (field === "password" && window.connects(list.currentItem))
            vault.sshConnect(list.currentItem.entryId)
        else
            vault.copy(list.currentItem.entryId, field)
    }

    Connections {
        target: vault
        function onDelivered() { Qt.quit() }
        function onSearchingChanged() {
            if (vault.searching || window.pending.length === 0)
                return
            const field = window.pending
            window.pending = ""
            // выбор первой строки после поиска тоже отложен: действие встаёт за ним
            Qt.callLater(() => window.act(field))
        }
    }
    Connections {
        target: vault.entries
        // после каждого поиска выбрана первая находка: Enter сразу действует на неё
        // список узнаёт о новых строках чуть позже модели
        function onModelReset() { Qt.callLater(() => list.currentIndex = list.count > 0 ? 0 : -1) }
    }
    Shortcut { sequence: "Escape"; onActivated: Qt.quit() }
    Shortcut { sequence: "Ctrl+U"; enabled: !window.locked; onActivated: window.request("username") }
    Shortcut { sequence: "Ctrl+T"; enabled: !window.locked; onActivated: window.request("totp") }
    Shortcut { sequences: ["Ctrl+N", "Ctrl+J"]; onActivated: list.incrementCurrentIndex() }
    Shortcut { sequences: ["Ctrl+P", "Ctrl+K"]; onActivated: list.decrementCurrentIndex() }

    Rectangle {
        id: card
        anchors.fill: parent
        anchors.margins: 12
        radius: Theme.radiusLarge
        color: Theme.window
        border.color: Theme.border
        clip: true

        Input {
            id: input
            x: 16
            y: 16
            width: parent.width - 32
            font.pixelSize: Theme.fontTitle
            leftPadding: 38
            topPadding: 11
            bottomPadding: 11
            enabled: vault.connected
            echoMode: window.locked ? TextInput.Password : TextInput.Normal
            placeholderText: !vault.connected ? qsTr("Подключаюсь к keywardend…")
                : window.usePin ? qsTr("PIN")
                : window.locked ? qsTr("Мастер-пароль") : qsTr("Найти запись…")
            onTextEdited: if (!window.locked) vault.search(text)
            onAccepted: {
                if (!window.locked)
                    return window.request("password")
                window.usePin ? vault.unlockPin(text) : vault.unlock(text)
                clear()
            }
            Keys.onDownPressed: list.incrementCurrentIndex()
            Keys.onUpPressed: list.decrementCurrentIndex()
            Icon { x: 13; anchors.verticalCenter: parent.verticalCenter; name: window.locked ? "lock" : "search"; size: 17 }
        }

        ListView {
            id: list
            anchors.top: input.bottom
            anchors.topMargin: 8
            anchors.bottom: foot.top
            x: 8
            width: parent.width - 16
            visible: !window.locked
            clip: true
            model: vault.entries
            boundsBehavior: Flickable.StopAtBounds
            highlightMoveDuration: 0
            ScrollBar.vertical: ScrollBar {}
            // выбранная запись открывается: для неё служба считает код 2FA
            onCurrentItemChanged: if (currentItem) vault.open(currentItem.entryId)
            delegate: EntryRow {
                width: list.width
                current: ListView.isCurrentItem
                onPicked: list.currentIndex = index
                onActivated: { list.currentIndex = index; window.act("password") }
            }
            Text {
                anchors.centerIn: parent
                visible: list.count === 0
                text: vault.total === 0 ? qsTr("В базе пока нет записей") : qsTr("Ничего не найдено")
                color: Theme.muted
                font.pixelSize: Theme.fontBody
            }
        }

        Column {
            anchors.centerIn: parent
            visible: window.locked
            spacing: 8
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                text: qsTr("Хранилище заблокировано")
                color: Theme.text
                font.pixelSize: Theme.fontTitle
                font.weight: Font.DemiBold
            }
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                text: window.usePin ? qsTr("%1: введите PIN и нажмите Enter").arg(vault.fileName)
                                    : qsTr("%1: введите мастер-пароль и нажмите Enter").arg(vault.fileName)
                color: Theme.muted
                font.pixelSize: Theme.fontLabel
            }
        }

        Item {
            id: foot
            anchors.bottom: parent.bottom
            width: parent.width
            height: 40
            Rectangle { width: parent.width; height: 1; color: Theme.border }
            // живой код 2FA выбранной записи
            Text {
                id: liveCode
                anchors.right: parent.right
                anchors.rightMargin: 16
                anchors.verticalCenter: parent.verticalCenter
                visible: !window.locked && vault.totp.code !== undefined
                readonly property string code: vault.totp.code || ""
                text: qsTr("2FA %1  ·  ещё %2 с").arg(code.slice(0, Math.ceil(code.length / 2)) + " " + code.slice(Math.ceil(code.length / 2))).arg(vault.totp.remaining || 0)
                color: (vault.totp.remaining || 0) <= 5 ? Theme.danger : Theme.text
                font.pixelSize: Theme.fontLabel
                font.weight: Font.Medium
            }
            Text {
                x: 16
                width: parent.width - 32 - (liveCode.visible ? liveCode.width + 16 : 0)
                anchors.verticalCenter: parent.verticalCenter
                elide: Text.ElideRight
                font.pixelSize: Theme.fontSmall
                color: vault.message.length > 0 ? Theme.danger : Theme.faint
                text: vault.message.length > 0 ? vault.message
                    : window.locked ? qsTr("Enter открыть  ·  Esc закрыть")
                    : autotypeMode ? qsTr("Enter напечатать в окно  ·  Ctrl+U логин  ·  Ctrl+T 2FA  ·  Esc закрыть")
                    : list.currentItem && window.connects(list.currentItem) ? qsTr("Enter подключиться  ·  Ctrl+U логин  ·  Esc закрыть")
                    : qsTr("Enter пароль  ·  Ctrl+U логин  ·  Ctrl+T 2FA  ·  Esc закрыть")
            }
        }
    }
}
