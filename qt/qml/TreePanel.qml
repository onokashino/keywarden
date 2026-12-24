import QtCore
import QtQuick
import QtQuick.Controls

// Колонка рядом с рейкой: дерево папок и теги. Папка выбирается щелчком, теги отмечаются
// по нескольку; на папку и тег можно бросить запись.
Rectangle {
    id: panel

    signal groupDragStarted(string id, string name)
    signal groupDragMoved(point position)
    signal groupDragEnded()
    signal hideRequested()

    color: Theme.sidebar

    // свёрнутые папки переживают перезапуск
    Settings {
        id: stored
        category: "tree"
        property string collapsed: "[]"
    }
    readonly property var collapsed: JSON.parse(stored.collapsed)
    function toggle(id) {
        stored.collapsed = JSON.stringify(collapsed.includes(id) ? collapsed.filter(x => x !== id) : collapsed.concat([id]))
    }
    // папки приходят плоским списком в порядке дерева: вложенные в свёрнутую пропускаем
    readonly property var rows: {
        const out = []
        const all = vault.groups
        let hiddenBelow = -1
        for (let i = 0; i < all.length; i++) {
            const group = all[i]
            if (hiddenBelow >= 0 && group.depth > hiddenBelow)
                continue
            hiddenBelow = -1
            const kids = i + 1 < all.length && all[i + 1].depth > group.depth
            const open = !collapsed.includes(group.id)
            if (kids && !open)
                hiddenBelow = group.depth
            out.push({ group: group, kids: kids, open: open })
        }
        return out
    }

    // избранное стоит отдельной строкой под «Все записи», среди тегов его не повторяем
    readonly property var plainTags: vault.tags.filter(t => t.name !== vault.favoriteTag)

    component Heading: Item {
        property alias text: label.text
        default property alias tools: toolRow.data
        width: parent.width
        height: 36
        Text {
            id: label
            x: 8
            anchors.verticalCenter: parent.verticalCenter
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
            font.weight: Font.Medium
        }
        Row { id: toolRow; anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; spacing: 2 }
    }

    Flickable {
        anchors.fill: parent
        contentHeight: sections.height + 16
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}

        Column {
            id: sections
            x: 8
            y: 6
            width: parent.width - 16
            spacing: 1

            Heading {
                text: qsTr("Папки")
                IconBtn { size: 26; icon: "plus"; tip: qsTr("Новая папка"); onClicked: panel.askName(qsTr("Новая папка"), "", "", "") }
                IconBtn { size: 26; icon: "chevron-left"; tip: qsTr("Скрыть колонку") + "  Ctrl+B"; onClicked: panel.hideRequested() }
            }
            SidebarItem {
                width: parent.width
                icon: "inbox"
                label: qsTr("Все записи")
                entries: vault.total
                current: vault.scope === "all"
                onPicked: vault.setScope("all", "", label)
            }
            SidebarItem {
                readonly property var tag: vault.tags.find(t => t.name === vault.favoriteTag)
                width: parent.width
                icon: "star"
                label: vault.favoriteTag
                entries: tag ? tag.entries : 0
                checked: vault.tagFilter.includes(vault.favoriteTag)
                current: checked
                onPicked: vault.toggleTag(vault.favoriteTag)
                acceptsEntries: true
                onEntryDropped: entryId => vault.tagEntry(entryId, vault.favoriteTag)
            }
            Repeater {
                model: panel.rows
                SidebarItem {
                    required property var modelData
                    readonly property var group: modelData.group
                    width: sections.width
                    icon: group.bin ? "trash" : "folder"
                    label: group.name
                    depth: group.depth
                    entries: group.entries
                    expandable: modelData.kids
                    expanded: modelData.open
                    onExpandToggled: panel.toggle(group.id)
                    current: vault.scope === "group" && vault.scopeValue === group.id
                    onPicked: vault.setScope("group", group.id, label)
                    acceptsEntries: true
                    onEntryDropped: entryId => vault.moveEntry(entryId, group.id)
                    groupId: group.bin ? "" : group.id
                    onGroupDropped: (movedId, inside, after) => inside ? vault.moveGroup(movedId, group.id)
                                                                       : vault.reorderGroup(movedId, group.id, after)
                    onDragStarted: panel.groupDragStarted(group.id, group.name)
                    onDragMoved: position => panel.groupDragMoved(position)
                    onDragEnded: panel.groupDragEnded()
                    // корзину базы не переименовать и не удалить, её можно только очистить
                    TapHandler {
                        acceptedButtons: Qt.RightButton
                        onTapped: {
                            if (group.bin) {
                                binMenu.group = group
                                binMenu.popup()
                            } else {
                                groupMenu.group = group
                                groupMenu.popup()
                            }
                        }
                    }
                }
            }

            Item { width: 1; height: 10 }
            Heading {
                text: qsTr("Теги")
                IconBtn {
                    size: 26
                    visible: vault.tagFilter.length > 0
                    icon: "eye-off"
                    tip: qsTr("Снять отбор по тегам")
                    onClicked: vault.tagFilter.forEach(tag => vault.toggleTag(tag))
                }
            }
            Text {
                visible: panel.plainTags.length === 0
                x: 8
                width: parent.width - 16
                wrapMode: Text.Wrap
                text: qsTr("Тегов пока нет. Тег задаётся в записи.")
                color: Theme.faint
                font.pixelSize: Theme.fontSmall
            }
            Repeater {
                model: panel.plainTags
                SidebarItem {
                    required property var modelData
                    width: sections.width
                    dot: Theme.tagColor(modelData.name)
                    label: modelData.name
                    entries: modelData.entries
                    checked: vault.tagFilter.includes(modelData.name)
                    current: checked
                    onPicked: vault.toggleTag(modelData.name)
                    acceptsEntries: true
                    onEntryDropped: entryId => vault.tagEntry(entryId, modelData.name)
                    TapHandler {
                        acceptedButtons: Qt.RightButton
                        onTapped: { tagMenu.tag = modelData.name; tagMenu.popup() }
                    }
                }
            }
        }
    }

    NamePopup {
        id: tagPopup
        property string tag
        title: qsTr("Переименовать тег")
        onAccepted: name => {
            // выбранный цвет переезжает вместе с именем
            const hue = Theme.tagHueMap[tag]
            if (hue !== undefined) { Theme.setTagHue(tag, -1); Theme.setTagHue(name.trim(), hue) }
            vault.renameTag(tag, name)
        }
    }
    PopMenu {
        id: tagMenu
        property string tag
        PopItem { text: qsTr("Переименовать"); onTriggered: { tagPopup.tag = tagMenu.tag; tagPopup.ask(tagMenu.tag) } }
        PopItem { text: qsTr("Убрать у всех записей"); onTriggered: vault.removeTag(tagMenu.tag) }
        // цвет тега: восемь оттенков и «как было», когда цвет выводится из имени
        Item {
            implicitWidth: 278
            implicitHeight: 40
            Row {
                x: 8
                anchors.verticalCenter: parent.verticalCenter
                spacing: 8
                Repeater {
                    model: [-1, 0, 28, 50, 140, 185, 215, 265, 320]
                    Rectangle {
                        id: swatch
                        required property int modelData
                        readonly property bool current: modelData < 0 ? Theme.tagHueMap[tagMenu.tag] === undefined
                                                                      : Theme.tagHueMap[tagMenu.tag] === modelData
                        width: 22
                        height: 22
                        radius: 11
                        color: modelData < 0 ? Theme.clear : Qt.hsla(modelData / 360, 0.6, 0.68, 1)
                        border.width: current ? 2 : 1
                        border.color: current ? Theme.text : Theme.fieldBorder
                        Accessible.role: Accessible.Button
                        Accessible.name: modelData < 0 ? qsTr("Цвет по имени тега") : qsTr("Цвет тега")
                        Text { visible: swatch.modelData < 0; anchors.centerIn: parent; text: "A"; color: Theme.muted; font.pixelSize: Theme.fontSmall }
                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                        TapHandler { onTapped: { Theme.setTagHue(tagMenu.tag, swatch.modelData); tagMenu.close() } }
                    }
                }
            }
        }
    }
    NamePopup {
        id: namePopup
        property string groupId
        property string parentId
        onAccepted: name => groupId ? vault.renameGroup(groupId, name) : vault.addGroup(parentId, name)
    }
    function askName(title, text, groupId, parentId) {
        namePopup.title = title
        namePopup.groupId = groupId
        namePopup.parentId = parentId
        namePopup.ask(text)
    }
    PopMenu {
        id: groupMenu
        property var group: ({})
        PopItem { text: qsTr("Новая папка внутри"); onTriggered: panel.askName(qsTr("Новая папка"), "", "", groupMenu.group.id) }
        PopItem { text: qsTr("Переименовать"); onTriggered: panel.askName(qsTr("Переименовать папку"), groupMenu.group.name, groupMenu.group.id, "") }
        PopItem { text: qsTr("Удалить в корзину"); onTriggered: vault.removeGroup(groupMenu.group.id) }
    }
    PopMenu {
        id: binMenu
        property var group: ({})
        // спросит подтверждение: из корзины записи удаляются навсегда
        PopItem { text: qsTr("Очистить корзину"); enabled: (binMenu.group.entries || 0) > 0; onTriggered: vault.emptyBin(binMenu.group.id) }
    }
}
