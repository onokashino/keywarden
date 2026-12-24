import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ApplicationWindow {
    id: window

    width: 1180
    height: 800
    minimumWidth: 920
    minimumHeight: 520
    visible: true
    title: "Keywarden"
    color: Theme.window

    // выпадающие списки и ползунки берут цвета отсюда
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

    property bool editing: false
    onEditingChanged: if (!editing) editor.wipe()
    // что показано справа от панели: "entries", "codes", "settings" или "health"
    property string page: "entries"
    onPageChanged: pageEntrance.play()
    function show(next) {
        if (next === "settings")
            vault.loadSettings()
        if (next === "health" && vault.health.checked === undefined)
            vault.checkHealth(false)
        page = next
    }
    // напоминание про ключи и серверы SSH вне базы: скрытое не возвращается, пока набор тот же
    Settings {
        id: reminders
        category: "reminders"
        property string sshDismissed
    }
    readonly property var outside: vault.sshOutside
    // при выключенном агенте напоминать не о чем
    readonly property bool remindSsh: vault.prefs.ssh_agent === true && (outside.keys > 0 || outside.hosts > 0)
                                      && outside.names !== reminders.sshDismissed
    // размер окна переживает перезапуск (положение на Wayland окно не выбирает)
    Settings {
        category: "window"
        property alias width: window.width
        property alias height: window.height
        property alias treeShown: layout.treeShown
    }
    // записи, отмеченные для действий над несколькими (id)
    property var chosen: []
    function toggleChosen(id) { chosen = chosen.includes(id) ? chosen.filter(x => x !== id) : chosen.concat([id]) }
    function chooseUpTo(index) {
        const from = Math.min(Math.max(list.currentIndex, 0), index), to = Math.max(list.currentIndex, index)
        const ids = chosen.slice()
        for (let row = from; row <= to; row++) {
            const id = vault.entries.data(vault.entries.index(row, 0), 257)
            if (!ids.includes(id))
                ids.push(id)
        }
        chosen = ids
    }
    // несохранённая правка: спросить, прежде чем потерять её
    property var afterGuard: null
    function guard(then) {
        // Esc редактора при открытом вопросе: это «вернуться к правке», а не второй вопрос
        if (discard.opened)
            return discard.close()
        if (!editor.dirty)
            return then()
        afterGuard = then
        discard.open()
    }
    QtObject {
        id: layout
        // колонка папок и тегов: скрывается кнопкой и Ctrl+B
        property bool treeShown: true
        // карточка и редактор одной ширины: колонки не прыгают при входе в правку; остальное достаётся списку
        readonly property int cardWidth: Math.max(380, Math.min(520, window.width * 0.38))
        // путь открытой папки от корня: папки приходят плоским списком в порядке дерева
        readonly property var path: {
            if (vault.scope !== "group")
                return [{ id: "", name: vault.scopeTitle }]
            const all = vault.groups
            const at = all.findIndex(g => g.id === vault.scopeValue)
            if (at < 0)
                return [{ id: "", name: vault.scopeTitle }]
            const out = [all[at]]
            for (let i = at - 1; i >= 0 && out[0].depth > 0; i--)
                if (all[i].depth < out[0].depth)
                    out.unshift(all[i])
            return out
        }
    }
    // показать запись в общем списке: отбор снимается, строка выделяется и прокручивается в окно
    function reveal(id) {
        vault.kindFilter = ""
        vault.tagFilter.forEach(tag => vault.toggleTag(tag))
        if (search.text.length > 0) { search.clear(); vault.search("") }
        vault.setScope("all", "", qsTr("Все записи"))
        vault.open(id)
        list.wanted = id
        list.selectWanted()
    }
    // проверка паролей без утечек идёт сама вскоре после разблокировки: число проблем видно на рейке
    Timer {
        interval: 4000
        running: !window.locked && vault.health.checked === undefined && !vault.healthBusy
        onTriggered: vault.checkHealth(false)
    }
    readonly property bool locked: vault.locked || !vault.connected
    onLockedChanged: {
        // несохранённый черновик с секретами не переживает блокировку
        editing = false
        chosen = []
        // и окна поверх главного: они не должны висеть над экраном блокировки
        if (locked) {
            discard.close(); palette.close(); generator.close(); sshPopup.close()
            entryMenu.close(); newMenu.close()
        }
        locked ? lockScreen.focusInput() : search.forceActiveFocus()
    }
    Component.onCompleted: locked ? lockScreen.focusInput() : search.forceActiveFocus()

    Shortcut { sequence: "Ctrl+F"; onActivated: search.forceActiveFocus() }
    Shortcut { sequence: "Ctrl+K"; enabled: !window.locked; onActivated: palette.open() }
    Shortcut { sequence: "Ctrl+L"; onActivated: vault.lock() }
    Shortcut { sequence: "Ctrl+B"; enabled: !window.locked && window.page === "entries"; onActivated: layout.treeShown = !layout.treeShown }
    // Ctrl+N сразу создаёт логин, самый частый тип; остальные типы в меню кнопки
    Shortcut { sequence: "Ctrl+N"; enabled: !window.locked; onActivated: vault.compose("login") }
    Shortcut { sequence: "Ctrl+Shift+N"; enabled: !window.locked; onActivated: newMenu.popup(newButton, newButton.width - 290, newButton.height + 4) }
    Shortcut { sequence: "Ctrl+E"; enabled: !window.locked && !window.editing && detail.editable; onActivated: vault.edit() }
    Shortcut {
        sequence: "Ctrl+,"
        enabled: !window.locked
        onActivated: window.show("settings")
    }
    Shortcut { sequence: "Ctrl+G"; enabled: !window.locked; onActivated: generator.open() }

    Connections {
        target: vault
        function onScopeChanged() { window.page = "entries"; list.toTop = true }
        function onEditorReady(draft) {
            // новый черновик поверх несохранённого: сначала спросить
            if (window.editing && editor.dirty) {
                window.guard(() => { window.editing = true; editor.load(draft) })
                return
            }
            window.page = "entries"
            window.editing = true
            editor.load(draft)
        }
        function onConfirmForever(count) { forever.count = count; forever.open() }
    }

    // удаление из корзины или в базе без корзины: записи не вернуть, поэтому спрашиваем
    Sheet {
        id: forever
        width: 440
        property int count: 0
        property bool decided: false
        onOpened: forceActiveFocus()
        onClosed: { if (!decided) vault.cancelRemove(); decided = false }
        contentItem: Column {
            spacing: 14
            Text {
                text: forever.count === 1 ? qsTr("Удалить запись насовсем?") : qsTr("Удалить насовсем записей: %1?").arg(forever.count)
                color: Theme.text
                font.pixelSize: Theme.fontTitle
                font.weight: Font.DemiBold
            }
            Text {
                width: parent.width
                wrapMode: Text.Wrap
                text: qsTr("Они уже в корзине или корзина в этой базе выключена. Отменить удаление будет нельзя.")
                color: Theme.muted
                font.pixelSize: Theme.fontLabel
            }
            Row {
                anchors.right: parent.right
                spacing: 8
                Btn { text: qsTr("Отмена"); onClicked: forever.close() }
                Btn { danger: true; text: qsTr("Удалить насовсем"); onClicked: { forever.decided = true; forever.close(); vault.confirmRemove() } }
            }
        }
    }

    SshPopup { id: sshPopup }
    GeneratorPopup {
        id: generator
        onPicked: value => vault.copyText(value)
    }

    PopMenu {
        id: newMenu
        Repeater {
            // у ключа SSH свой мастер ниже; ключи доступа создаёт браузер, кошельки приложение кошелька
            model: Theme.kinds.filter(k => ["login", "card", "identity", "note", "ssh_host"].includes(k.kind))
            PopItem {
                required property var modelData
                text: (vault.kindLabels[modelData.kind] || Theme.kindOf(modelData.kind).label)
                onTriggered: vault.compose(modelData.kind)
            }
        }
        PopItem { text: (vault.kindLabels["ssh_key"] || Theme.kindOf("ssh_key").label); onTriggered: sshPopup.open() }
    }
    Shortcut {
        sequence: "Ctrl+U"
        enabled: list.currentItem !== null
        onActivated: vault.copy(list.currentItem.entryId, "username")
    }

    Entrance {
        id: pageEntrance
        target: window.page === "settings" ? settingsPage : window.page === "health" ? healthPage
              : window.page === "codes" ? codesPage : entriesPage
    }
    RowLayout {
        anchors.fill: parent
        visible: !window.locked
        spacing: 0

        Rail {
            Layout.preferredWidth: 52
            Layout.fillHeight: true
            page: window.page
            treeHidden: !layout.treeShown
            issues: (vault.health.weak || 0) + (vault.health.reused || 0) + (vault.health.breached || 0) + (vault.health.expired || 0)
            onGeneratorRequested: generator.open()
            onPageRequested: next => window.show(next)
            onTreeRequested: layout.treeShown = true
        }
        Rectangle { Layout.preferredWidth: 1; Layout.fillHeight: true; color: Theme.border }

        SettingsPage {
            id: settingsPage
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: window.page === "settings"
            onEntryRequested: window.show("entries")
        }
        CodesPage {
            id: codesPage
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: window.page === "codes"
            shown: visible && !window.locked
            onPicked: id => window.reveal(id)
        }
        HealthPage {
            id: healthPage
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: window.page === "health"
            onPicked: id => window.reveal(id)
        }

        RowLayout {
            id: entriesPage
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: window.page === "entries"
            spacing: 0

            TreePanel {
                // скрытая колонка возвращается, пока тащат запись: её бросают на папку или тег
                visible: layout.treeShown || (ghost.visible && ghost.entryId.length > 0)
                Layout.preferredWidth: window.width < 1100 ? 212 : 236
                Layout.fillHeight: true
                onHideRequested: layout.treeShown = false
                onGroupDragStarted: (id, name) => { ghost.entryId = ""; ghost.groupId = id; ghost.title = name; ghost.visible = true }
                onGroupDragMoved: position => { ghost.x = position.x + 12; ghost.y = position.y + 8 }
                onGroupDragEnded: { ghost.Drag.drop(); ghost.visible = false }
            }
            Rectangle { visible: layout.treeShown; Layout.preferredWidth: 1; Layout.fillHeight: true; color: Theme.border }

            ColumnLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumWidth: 260
                spacing: 0

                RowLayout {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 54
                    Layout.leftMargin: 14
                    Layout.rightMargin: 14
                    spacing: 10
                    TextField {
                        id: search
                        Layout.fillWidth: true
                        placeholderText: qsTr("Поиск: слова, #тег, user:, url:")
                        placeholderTextColor: Theme.faint
                        color: Theme.text
                        font.pixelSize: Theme.fontBody
                        leftPadding: 34
                        rightPadding: 34
                        topPadding: 8
                        bottomPadding: 8
                        background: Rectangle {
                            radius: Theme.radius
                            color: Theme.field
                            border.color: search.activeFocus ? Theme.accent : Theme.fieldBorder
                            Icon { x: 11; anchors.verticalCenter: parent.verticalCenter; name: "search" }
                        }
                        onTextEdited: { list.toTop = true; vault.search(text) }
                        onAccepted: if (list.currentItem) vault.copy(list.currentItem.entryId, "password")
                        Keys.onDownPressed: list.incrementCurrentIndex()
                        Keys.onUpPressed: list.decrementCurrentIndex()
                        Keys.onEscapePressed: { clear(); list.toTop = true; vault.search("") }
                        Icon {
                            anchors.right: parent.right
                            anchors.rightMargin: 10
                            anchors.verticalCenter: parent.verticalCenter
                            name: "circle-help"
                            opacity: helpHover.hovered ? 1 : 0.6
                            HoverHandler { id: helpHover; cursorShape: Qt.PointingHandCursor }
                            TapHandler { onTapped: searchHelp.open() }
                        }
                        // Tab из поиска ведёт сразу в список, минуя кнопки шапки
                        Keys.onTabPressed: list.forceActiveFocus()
                    }
                    Btn {
                        id: newButton
                        primary: true
                        icon: "plus"
                        text: qsTr("Новая")
                        onClicked: newMenu.popup(newButton, newButton.width - 290, height + 4)
                    }
                }
                Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: Theme.border }

                // в ~/.ssh лежит то, чего нет в базе: агент этих ключей не отдаёт
                Rectangle {
                    visible: window.remindSsh
                    Layout.fillWidth: true
                    Layout.preferredHeight: visible ? 48 : 0
                    color: Qt.alpha(Theme.accent, 0.12)
                    Icon { id: remindIcon; x: 16; anchors.verticalCenter: parent.verticalCenter; name: "square-terminal"; color: Theme.accentInk }
                    Text {
                        anchors.left: remindIcon.right
                        anchors.leftMargin: 10
                        anchors.right: remindButtons.left
                        anchors.rightMargin: 12
                        anchors.verticalCenter: parent.verticalCenter
                        text: (window.outside.keys > 0 && window.outside.hosts > 0)
                                ? qsTr("В ~/.ssh есть ключи (%1) и серверы (%2), которых нет в базе").arg(window.outside.keys).arg(window.outside.hosts)
                            : window.outside.keys > 0 ? qsTr("В ~/.ssh есть ключи, которых нет в базе: %1").arg(window.outside.keys)
                            : qsTr("В ~/.ssh/config есть серверы, которых нет в базе: %1").arg(window.outside.hosts)
                        color: Theme.text
                        font.pixelSize: Theme.fontLabel
                        elide: Text.ElideRight
                    }
                    Row {
                        id: remindButtons
                        anchors.right: parent.right
                        anchors.rightMargin: 14
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 8
                        Btn { implicitHeight: Theme.controlSmall; text: qsTr("Перенести…"); onClicked: { window.show("settings"); settingsPage.openSection("apps") } }
                        Btn { implicitHeight: Theme.controlSmall; text: qsTr("Не напоминать"); onClicked: reminders.sshDismissed = window.outside.names }
                    }
                }

                // где мы и что отобрано: путь папки, отмеченные теги, тип, число записей, порядок
                Item {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 44
                    Row {
                        id: crumbs
                        x: 14
                        anchors.verticalCenter: parent.verticalCenter
                        width: Math.max(0, tools.x - 30)
                        clip: true
                        spacing: 4
                        Repeater {
                            model: layout.path
                            Row {
                                id: crumb
                                required property var modelData
                                required property int index
                                readonly property bool last: index === layout.path.length - 1
                                spacing: 4
                                Icon { visible: crumb.index > 0; anchors.verticalCenter: parent.verticalCenter; name: "chevron-right"; size: 12 }
                                Rectangle {
                                    width: crumbText.width + 12
                                    height: 26
                                    radius: Theme.radiusSmall
                                    color: crumbHover.hovered && !crumb.last ? Theme.hover : Theme.clear
                                    Behavior on color { ColorAnimation { duration: Theme.fast } }
                                    HoverHandler { id: crumbHover; cursorShape: crumb.last ? Qt.ArrowCursor : Qt.PointingHandCursor }
                                    TapHandler {
                                        enabled: !crumb.last
                                        onTapped: vault.setScope("group", crumb.modelData.id, crumb.modelData.name)
                                    }
                                    Text {
                                        id: crumbText
                                        anchors.centerIn: parent
                                        // длинное имя папки обрезается многоточием, а не краем колонки
                                        width: Math.min(implicitWidth, Math.max(48, crumbs.width - 16))
                                        elide: Text.ElideRight
                                        text: crumb.modelData.name
                                        color: crumb.last ? Theme.text : Theme.muted
                                        font.pixelSize: Theme.fontBody
                                        font.weight: crumb.last ? Font.DemiBold : Font.Normal
                                    }
                                }
                            }
                        }
                        Item { width: 4; height: 1 }
                        Repeater {
                            model: vault.tagFilter
                            Rectangle {
                                id: tagChip
                                required property string modelData
                                readonly property color tone: Theme.tagColor(modelData)
                                anchors.verticalCenter: parent.verticalCenter
                                width: tagChipText.implicitWidth + 30
                                height: 24
                                radius: Theme.radiusSmall
                                color: Qt.alpha(tone, 0.14)
                                border.color: Qt.alpha(tone, 0.35)
                                Text { id: tagChipText; x: 8; anchors.verticalCenter: parent.verticalCenter; text: "#" + tagChip.modelData; color: tagChip.tone; font.pixelSize: Theme.fontSmall; font.weight: Font.Medium }
                                Text { anchors.right: parent.right; anchors.rightMargin: 8; anchors.verticalCenter: parent.verticalCenter; text: "×"; color: Theme.muted; font.pixelSize: Theme.fontBody }
                                HoverHandler { cursorShape: Qt.PointingHandCursor }
                                TapHandler { onTapped: vault.toggleTag(tagChip.modelData) }
                                Accessible.role: Accessible.Button
                                Accessible.name: qsTr("Снять тег %1").arg(modelData)
                            }
                        }
                    }
                    Row {
                        id: tools
                        anchors.right: parent.right
                        anchors.rightMargin: 12
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 6
                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            // в узкой колонке место нужнее пути папки
                            visible: list.width > 380
                            rightPadding: 4
                            text: vault.count + " " + Theme.plural(vault.count, qsTr("запись"), qsTr("записи"), qsTr("записей"))
                            color: Theme.faint
                            font.pixelSize: Theme.fontSmall
                        }
                        Btn {
                            id: kindButton
                            implicitHeight: Theme.controlSmall
                            text: vault.kindFilter.length > 0 ? (vault.kindLabels[vault.kindFilter] || Theme.kindOf(vault.kindFilter).label)
                                                              : qsTr("Тип: все")
                            border.color: vault.kindFilter.length > 0 ? Theme.accent : Theme.border
                            onClicked: kindMenu.popup(kindButton, kindButton.width - 290, height + 4)
                            PopMenu {
                                id: kindMenu
                                PopItem { text: qsTr("Все типы"); onTriggered: vault.kindFilter = "" }
                                Repeater {
                                    model: Theme.kinds
                                    PopItem {
                                        required property var modelData
                                        text: vault.kindLabels[modelData.kind] || modelData.label
                                        onTriggered: vault.kindFilter = modelData.kind
                                    }
                                }
                            }
                        }
                        IconBtn {
                            id: sortButton
                            readonly property var modes: [
                                { key: "manual", label: qsTr("Вручную") },
                                { key: "relevance", label: qsTr("Недавно открытые") },
                                { key: "title", label: qsTr("По названию") },
                                { key: "modified", label: qsTr("Недавно изменённые") },
                                { key: "created", label: qsTr("Недавно созданные") }
                            ]
                            size: Theme.controlSmall
                            icon: "arrow-up-down"
                            tip: qsTr("Порядок: %1").arg((modes.find(m => m.key === vault.sort) || modes[0]).label)
                            onClicked: sortMenu.popup(sortButton, sortButton.width - 290, height + 4)
                            PopMenu {
                                id: sortMenu
                                Repeater {
                                    model: sortButton.modes
                                    PopItem {
                                        required property var modelData
                                        text: modelData.label + (modelData.key === vault.sort ? "  ✓" : "")
                                        onTriggered: vault.sort = modelData.key
                                    }
                                }
                            }
                        }
                    }
                }

                ListView {
                    id: list
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    topMargin: 2
                    bottomMargin: 8
                    // поля у самого списка: сдвиг, заданный строке, список сбрасывает
                    leftMargin: 8
                    rightMargin: 8
                    clip: true
                    model: vault.entries
                    boundsBehavior: Flickable.StopAtBounds
                    highlightMoveDuration: 0
                    ScrollBar.vertical: ScrollBar {}
                    onCurrentItemChanged: {
                        if (!currentItem)
                            return
                        // ушли на другую запись во время правки: правка без изменений закрывается сама,
                        // с изменениями сначала спрашиваем
                        if (window.editing && editor.draft.id !== currentItem.entryId)
                            window.guard(() => window.editing = false)
                        vault.open(currentItem.entryId)
                    }
                    // отбор ничего не оставил: карточка не должна показывать запись не из списка
                    onCountChanged: count === 0 ? vault.close() : selectWanted()
                    // запись, которую просили показать: список может прийти позже просьбы
                    property string wanted
                    function selectWanted() {
                        const row = wanted.length > 0 ? vault.entries.rowOf(wanted) : -1
                        if (row < 0)
                            return
                        wanted = ""
                        currentIndex = row
                        positionViewAtIndex(row, ListView.Contain)
                    }
                    // первое обычное слово поиска: его подсвечивают строки
                    readonly property string needle: (search.text.trim().split(/\s+/).find(word => word.length > 0 && !word.includes(":") && word[0] !== "#") || "").toLowerCase()
                    // список доступен с клавиатуры: Tab из поиска, стрелки, Enter, Delete, меню
                    activeFocusOnTab: true
                    keyNavigationEnabled: true
                    Accessible.role: Accessible.List
                    Accessible.name: vault.scopeTitle
                    Keys.onReturnPressed: if (currentItem) vault.copy(currentItem.entryId, "password")
                    Keys.onDeletePressed: {
                        if (window.chosen.length > 0) { vault.removeMany(window.chosen); window.chosen = [] }
                        else if (currentItem) vault.remove(currentItem.entryId)
                    }
                    Keys.onMenuPressed: if (currentItem) entryMenu.popup(currentItem, 40, currentItem.height)
                    Keys.onEscapePressed: window.chosen = []
                    // рамка выбранной строки нужна тому, кто ходит клавишами; щелчок мышью её убирает
                    property bool byKeyboard: false
                    onActiveFocusChanged: if (activeFocus) byKeyboard = true
                    Keys.onPressed: event => {
                        byKeyboard = true
                        // клавиши KeePassXC, пока в фокусе список: в полях ввода Ctrl+C копирует текст
                        if ((event.modifiers & Qt.ControlModifier) && !(event.modifiers & Qt.AltModifier)) {
                            const shift = (event.modifiers & Qt.ShiftModifier) !== 0
                            if (event.key === Qt.Key_A && !shift) {
                                window.chosen = vault.entries.ids()
                                event.accepted = true
                                return
                            }
                            if (!currentItem)
                                return
                            if (event.key === Qt.Key_C && !shift) {
                                vault.copy(currentItem.entryId, "password")
                                event.accepted = true
                            } else if (event.key === Qt.Key_T && !shift) {
                                vault.copy(currentItem.entryId, "totp")
                                event.accepted = true
                            } else if (event.key === Qt.Key_U && shift && currentItem.url.length > 0) {
                                Qt.openUrlExternally(currentItem.url)
                                event.accepted = true
                            }
                            return
                        }
                        // Alt+стрелки: свой порядок, как в прежнем окне
                        if (!(event.modifiers & Qt.AltModifier) || !currentItem || vault.sort !== "manual")
                            return
                        const step = event.key === Qt.Key_Up ? -1 : event.key === Qt.Key_Down ? 1 : 0
                        const target = currentIndex + step
                        if (step === 0 || target < 0 || target >= count)
                            return
                        vault.reorderEntry(currentItem.entryId, vault.entries.data(vault.entries.index(target, 0), 257), step > 0)
                        event.accepted = true
                    }
                    delegate: EntryRow {
                        width: list.width - 16
                        current: ListView.isCurrentItem
                        needle: list.needle
                        chosen: window.chosen.includes(entryId)
                        focused: ListView.isCurrentItem && list.activeFocus && list.byKeyboard
                        onToggled: window.toggleChosen(entryId)
                        onRanged: window.chooseUpTo(index)
                        onMenuRequested: { list.currentIndex = index; entryMenu.popup() }
                        // свой порядок есть только у полного списка без поиска
                        reorderable: vault.sort === "manual" && search.text.length === 0
                        onPicked: { window.chosen = []; list.currentIndex = index; list.forceActiveFocus(); list.byKeyboard = false }
                        onActivated: vault.copy(entryId, "password")
                        onDragStarted: { ghost.groupId = ""; ghost.entryId = entryId; ghost.title = title; ghost.visible = true }
                        onDragMoved: position => { ghost.x = position.x + 12; ghost.y = position.y + 8 }
                        onDragEnded: { ghost.Drag.drop(); ghost.visible = false }
                        onReordered: (movedId, after) => vault.reorderEntry(movedId, entryId, after)
                    }
                    // состав списка сменился: поиск или раздел ведут наверх, фоновое обновление
                    // базы оставляет прокрутку на месте
                    property bool toTop: false
                    property real keptY: 0
                    // где на экране стояла открытая запись: после обновления она остаётся там же
                    property real keptGap: 0
                    Connections {
                        target: vault.entries
                        function onModelAboutToBeReset() {
                            list.keptY = list.contentY
                            list.keptGap = list.currentItem ? list.currentItem.y - list.contentY : -1
                        }
                        function onModelReset() {
                            list.selectWanted()
                            const row = vault.entries.rowOf(vault.entry.id || "")
                            const top = list.toTop
                            list.toTop = false
                            if (row >= 0) {
                                list.currentIndex = row
                            } else if (list.count > 0 && (top || !vault.entry.id)) {
                                list.currentIndex = 0
                            } else {
                                // открытой записи в этом списке нет: карточка не должна показывать чужое
                                list.currentIndex = -1
                                vault.close()
                            }
                            if (top)
                                return
                            Qt.callLater(() => {
                                // строки могли сдвинуться (выше появилась новая): держимся за открытую запись
                                const wanted = row >= 0 && list.keptGap >= 0 && list.currentItem
                                    ? list.currentItem.y - list.keptGap : list.keptY
                                list.contentY = Math.max(list.originY - list.topMargin,
                                    Math.min(wanted, list.originY + list.contentHeight - list.height + list.bottomMargin))
                            })
                        }
                    }
                    // действия над несколькими отмеченными записями
                    Rectangle {
                        visible: window.chosen.length > 0
                        z: 5
                        x: 12
                        anchors.bottom: parent.bottom
                        anchors.bottomMargin: 16
                        width: bulk.implicitWidth + 24
                        height: 48
                        radius: Theme.radiusLarge
                        color: Theme.sidebar
                        border.color: Theme.accent
                        Row {
                            id: bulk
                            anchors.centerIn: parent
                            spacing: 8
                            Text { anchors.verticalCenter: parent.verticalCenter; text: qsTr("Выбрано: %1").arg(window.chosen.length); color: Theme.text; font.pixelSize: Theme.fontLabel }
                            Btn { id: bulkMove; text: qsTr("В папку…"); onClicked: bulkFolders.popup(bulkMove, 0, -bulkFolders.height - 4) }
                            Btn { text: qsTr("Тег…"); onClicked: bulkTag.ask("") }
                            Btn { danger: true; icon: "trash"; text: qsTr("Удалить"); onClicked: { vault.removeMany(window.chosen); window.chosen = [] } }
                            Btn { text: qsTr("Снять выбор"); onClicked: window.chosen = [] }
                        }
                        PopMenu {
                            id: bulkFolders
                            Repeater {
                                model: vault.groupChoices
                                PopItem {
                                    required property var modelData
                                    text: modelData.label
                                    onTriggered: { vault.moveMany(window.chosen, modelData.id); window.chosen = [] }
                                }
                            }
                        }
                        NamePopup { id: bulkTag; title: qsTr("Тег для выбранных записей"); onAccepted: name => { vault.tagMany(window.chosen, name); window.chosen = [] } }
                    }
                    Column {
                        anchors.centerIn: parent
                        visible: list.count === 0
                        spacing: 6
                        Text {
                            anchors.horizontalCenter: parent.horizontalCenter
                            text: search.text.length > 0 ? qsTr("Ничего не найдено") : qsTr("Здесь пока пусто")
                            color: Theme.text
                            font.pixelSize: Theme.fontBody
                            font.weight: Font.Medium
                        }
                        Text {
                            anchors.horizontalCenter: parent.horizontalCenter
                            visible: search.text.length > 0
                            text: qsTr("Esc очищает поиск")
                            color: Theme.muted
                            font.pixelSize: Theme.fontSmall
                        }
                    }
                }
            }
            Rectangle { Layout.preferredWidth: 1; Layout.fillHeight: true; color: Theme.border }
            DetailPane {
                id: detail
                Layout.preferredWidth: layout.cardWidth
                Layout.fillHeight: true
                visible: !window.editing
            }
            EditorPane {
                id: editor
                Layout.preferredWidth: layout.cardWidth
                Layout.fillHeight: true
                visible: window.editing
                onClosed: window.editing = false
                onCloseRequested: window.guard(() => window.editing = false)
            }
        }
    }

    // действия с записью под указателем
    PopMenu {
        id: entryMenu
        readonly property string entryId: list.currentItem ? list.currentItem.entryId : ""
        PopItem { text: qsTr("Копировать пароль"); onTriggered: vault.copy(entryMenu.entryId, "password") }
        PopItem { text: qsTr("Копировать логин"); onTriggered: vault.copy(entryMenu.entryId, "username") }
        PopItem { text: qsTr("Изменить"); enabled: detail.editable; onTriggered: vault.edit() }
        PopItem { text: qsTr("Сделать копию"); enabled: detail.editable; onTriggered: vault.duplicate(entryMenu.entryId) }
        PopItem { text: qsTr("Удалить"); onTriggered: vault.remove(entryMenu.entryId) }
    }

    // что умеет строка поиска
    Sheet {
        id: searchHelp
        width: 480
        contentItem: Column {
            spacing: 10
            Text { text: qsTr("Поиск"); color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
            Repeater {
                model: [
                    ["mail work", qsTr("все слова в названии, логине, адресе, заметках, тегах")],
                    ["#work", qsTr("записи с тегом")],
                    ["user:ivan", qsTr("только по логину; так же title:, url:, notes:")],
                    ["is:otp", qsTr("записи с кодом 2FA; так же is:expired, is:passkey, is:attachment")],
                    ["Ctrl+K", qsTr("палитра: действия и записи одним окном")]
                ]
                Row {
                    required property var modelData
                    spacing: 12
                    Text { width: 110; text: modelData[0]; color: Theme.accentInk; font.family: Theme.mono; font.pixelSize: Theme.fontLabel }
                    Text { width: 320; wrapMode: Text.Wrap; text: modelData[1]; color: Theme.text; font.pixelSize: Theme.fontLabel }
                }
            }
            Btn { anchors.right: parent.right; text: qsTr("Понятно"); onClicked: searchHelp.close() }
        }
    }

    // несохранённая правка
    Sheet {
        id: discard
        width: 420
        // окно закрыли без решения (Esc, «Вернуться»): правка продолжается, список возвращается к её записи
        property bool decided: false
        // вопрос появляется, когда клавиатура в поле редактора: забираем её, иначе Esc до окна не дойдёт
        onOpened: forceActiveFocus()
        onClosed: {
            if (!decided) {
                window.afterGuard = null
                const row = vault.entries.rowOf(editor.draft.id || "")
                if (row >= 0)
                    list.currentIndex = row
            }
            decided = false
        }
        contentItem: Column {
            spacing: 14
            Text { text: qsTr("Сохранить изменения?"); color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
            Text { width: parent.width; wrapMode: Text.Wrap; text: qsTr("В записи есть несохранённые правки."); color: Theme.muted; font.pixelSize: Theme.fontLabel }
            Row {
                anchors.right: parent.right
                spacing: 8
                Btn { text: qsTr("Вернуться к правке"); onClicked: discard.close() }
                Btn {
                    danger: true
                    text: qsTr("Не сохранять")
                    onClicked: {
                        discard.decided = true
                        discard.close()
                        window.editing = false
                        const then = window.afterGuard
                        window.afterGuard = null
                        if (then) then()
                    }
                }
                Btn { primary: true; text: qsTr("Сохранить"); onClicked: { discard.decided = true; discard.close(); window.afterGuard = null; editor.submit() } }
            }
        }
    }

    // палитра команд: одно окно для действий и записей
    Sheet {
        id: palette
        width: 560
        padding: 12
        readonly property var actions: [
            { label: qsTr("Новая запись: логин"), run: () => vault.compose("login") },
            { label: qsTr("Новая запись: заметка"), run: () => vault.compose("note") },
            { label: qsTr("Новая запись: карта"), run: () => vault.compose("card") },
            { label: qsTr("Генератор паролей"), run: () => generator.open() },
            { label: qsTr("Все записи"), run: () => vault.setScope("all", "", qsTr("Все записи")) },
            { label: qsTr("Коды 2FA"), run: () => window.show("codes") },
            { label: qsTr("Проверка паролей"), run: () => window.show("health") },
            { label: qsTr("Настройки"), run: () => window.show("settings") },
            { label: qsTr("Заблокировать"), run: () => vault.lock() }
        ]
        property var found: []
        readonly property var rows: actions.filter(a => a.label.toLowerCase().includes(query.text.trim().toLowerCase()))
            .concat(query.text.trim().length > 0 ? found : [])
        onOpened: { query.clear(); found = []; results.currentIndex = 0; query.forceActiveFocus() }
        function run(row) {
            close()
            if (row.run) row.run()
            else window.reveal(row.id)
        }
        Connections {
            target: vault
            enabled: palette.opened
            function onLookedUp(entries) { palette.found = entries }
        }
        contentItem: Column {
            spacing: 8
            Input {
                id: query
                width: parent.width
                font.pixelSize: Theme.fontTitle
                placeholderText: qsTr("Действие или запись…")
                onTextEdited: { results.currentIndex = 0; vault.lookup(text) }
                onAccepted: if (results.currentItem) palette.run(palette.rows[results.currentIndex])
                Keys.onDownPressed: results.incrementCurrentIndex()
                Keys.onUpPressed: results.decrementCurrentIndex()
            }
            ListView {
                id: results
                width: parent.width
                height: Math.min(contentHeight, 336)
                clip: true
                model: palette.rows
                boundsBehavior: Flickable.StopAtBounds
                highlightMoveDuration: 0
                delegate: Rectangle {
                    id: option
                    required property var modelData
                    required property int index
                    width: ListView.view.width
                    height: 42
                    radius: Theme.radiusRow
                    color: ListView.isCurrentItem ? Theme.selected : optionHover.hovered ? Theme.hover : Theme.clear
                    Behavior on color { ColorAnimation { duration: Theme.fast } }
                    HoverHandler { id: optionHover; cursorShape: Qt.PointingHandCursor }
                    TapHandler { onTapped: palette.run(option.modelData) }
                    Icon { id: optionIcon; x: 12; anchors.verticalCenter: parent.verticalCenter; name: option.modelData.run ? "chevron-right" : "key-round" }
                    Text {
                        anchors.left: optionIcon.right
                        anchors.leftMargin: 10
                        anchors.right: parent.right
                        anchors.rightMargin: 12
                        anchors.verticalCenter: parent.verticalCenter
                        text: option.modelData.label || (option.modelData.title + (option.modelData.username ? "  ·  " + option.modelData.username : ""))
                        color: Theme.text
                        font.pixelSize: Theme.fontBody
                        elide: Text.ElideRight
                    }
                }
            }
        }
    }

    // ярлык записи, которую тащат: по нему папки, теги и строки узнают, что на них бросили
    Rectangle {
        id: ghost
        property string entryId
        property string groupId
        property string title
        visible: false
        z: 100
        width: Math.min(ghostText.implicitWidth + 24, 260)
        height: 30
        radius: Theme.radiusRow
        color: Theme.selected
        border.color: Theme.accent
        Drag.active: visible
        Drag.keys: [groupId.length > 0 ? "keywarden/group" : "keywarden/entry"]
        Drag.hotSpot.x: -12
        Drag.hotSpot.y: -8
        Text {
            id: ghostText
            anchors.centerIn: parent
            width: Math.min(implicitWidth, parent.width - 24)
            text: ghost.title
            color: Theme.text
            font.pixelSize: Theme.fontLabel
            elide: Text.ElideRight
        }
    }

    LockScreen {
        id: lockScreen
        anchors.fill: parent
        visible: window.locked
    }

    // идёт долгое действие: полоса у верхнего края
    Rectangle {
        visible: vault.busy && !window.locked
        width: parent.width
        height: 2
        color: Theme.selected
        Rectangle {
            id: runner
            width: parent.width / 4
            height: parent.height
            color: Theme.accent
            // бегает, только пока видна: анимация кончается вместе с действием
            SequentialAnimation on x {
                running: vault.busy && !window.locked
                loops: Animation.Infinite
                NumberAnimation { from: -runner.width; to: window.width; duration: 1100; easing.type: Easing.InOutQuad }
            }
        }
    }

    Toast { locked: window.locked }
}
