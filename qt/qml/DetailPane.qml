import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs

// Карточка открытой записи: шапка с действиями, код 2FA, поля, заметки, вложения, история.
Flickable {
    id: pane

    readonly property var entry: vault.entry
    readonly property bool empty: entry.id === undefined
    // у этих типов свои мастера (ключи, сид-фразы): общий редактор их испортит
    readonly property bool editable: !empty && entry.kind !== "crypto_wallet" && entry.kind !== "ssh_key"
    readonly property bool isLogin: !empty && entry.kind === "login"
    // карточке тесно: кнопки без подписей, отсчёт кода под кодом
    readonly property bool narrow: width < 460
    readonly property bool hasSecrets: !empty && entry.fields.some(f => f.protected)
    // запись сменилась: содержимое проявляется заново
    readonly property string shownId: entry.id || ""
    onShownIdChanged: { contentY = 0; entrance.play() }

    contentHeight: body.height + 48
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: ScrollBar {}

    Entrance { id: entrance; target: body }
    Connections {
        target: vault
        // окна этой карточки не должны висеть над экраном блокировки
        function onChanged() {
            if (vault.locked) {
                otpPopup.close(); otpTarget.close(); more.close(); qrPopup.close()
                folderMenu.close(); tagMenu.close(); addTagMenu.close(); newTag.close()
            }
        }
    }
    FilePicker {
        id: saveDialog
        property string attachment
        fileMode: FileDialog.SaveFile
        onAccepted: vault.saveAttachment(attachment, selectedFile)
    }
    FilePicker { id: addDialog; fileMode: FileDialog.OpenFile; onAccepted: vault.addAttachment(selectedFile) }
    OtpPopup { id: otpPopup }
    PickPopup {
        id: otpTarget
        title: qsTr("Перенести 2FA в запись")
        onPicked: id => vault.moveOtp(id)
    }

    // редкие действия с записью: не висят кнопками под полями
    PopMenu {
        id: more
        PopItem { text: qsTr("Сделать копию"); enabled: pane.editable; height: enabled ? implicitHeight : 0; visible: enabled; onTriggered: vault.duplicate(pane.entry.id) }
        PopItem { text: qsTr("Добавить 2FA"); enabled: pane.isLogin && !pane.entry.hasOtp; height: enabled ? implicitHeight : 0; visible: enabled; onTriggered: otpPopup.open() }
        PopItem { text: qsTr("QR-код 2FA"); enabled: !!pane.entry.hasOtp; height: enabled ? implicitHeight : 0; visible: enabled; onTriggered: vault.requestOtpQr() }
        PopItem { text: qsTr("Ссылка 2FA в буфер"); enabled: !!pane.entry.hasOtp; height: enabled ? implicitHeight : 0; visible: enabled; onTriggered: vault.copyOtpUri() }
        PopItem { text: qsTr("Перенести 2FA в другую запись…"); enabled: !!pane.entry.hasOtp; height: enabled ? implicitHeight : 0; visible: enabled; onTriggered: otpTarget.open() }
        PopItem { text: qsTr("Вынести 2FA в отдельную запись"); enabled: pane.isLogin && !!pane.entry.hasOtp; height: enabled ? implicitHeight : 0; visible: enabled; onTriggered: vault.detachOtp() }
        PopItem {
            text: pane.entry.icon ? qsTr("Убрать значок") : qsTr("Скачать значок сайта")
            enabled: pane.isLogin && !!pane.entry.url
            height: enabled ? implicitHeight : 0
            visible: enabled
            onTriggered: vault.fetchIcon(!pane.entry.icon)
        }
        PopItem { text: qsTr("Добавить файл…"); onTriggered: addDialog.pick() }
    }

    QrPopup { id: qrPopup }
    readonly property var entryTags: empty ? [] : (entry.tags || [])
    // избранное показано звездой в шапке, среди тегов его не повторяем
    readonly property var plainTags: entryTags.filter(tag => tag !== vault.favoriteTag)
    readonly property bool favorite: entryTags.includes(vault.favoriteTag)
    readonly property var binGroup: vault.groups.find(group => group.bin)
    readonly property bool inBin: !empty && !!binGroup && (entry.group === binGroup.name || (entry.group || "").startsWith(binGroup.name + "/"))

    PopMenu {
        id: folderMenu
        Repeater {
            model: vault.groupChoices
            PopItem {
                required property var modelData
                text: modelData.label
                onTriggered: vault.moveEntry(pane.entry.id, modelData.id)
            }
        }
    }
    PopMenu {
        id: tagMenu
        property string tag
        PopItem {
            text: vault.tagFilter.includes(tagMenu.tag) ? qsTr("Снять отбор по тегу") : qsTr("Показать записи с этим тегом")
            onTriggered: vault.toggleTag(tagMenu.tag)
        }
        PopItem { text: qsTr("Убрать с записи"); onTriggered: vault.untagEntry(pane.entry.id, tagMenu.tag) }
    }
    PopMenu {
        id: addTagMenu
        Repeater {
            model: vault.tags.filter(tag => tag.name !== vault.favoriteTag && !pane.entryTags.includes(tag.name))
            PopItem {
                required property var modelData
                text: "#" + modelData.name
                onTriggered: vault.tagEntry(pane.entry.id, modelData.name)
            }
        }
        PopItem { text: qsTr("Новый тег…"); onTriggered: newTag.ask("") }
    }
    NamePopup { id: newTag; title: qsTr("Новый тег"); onAccepted: name => vault.tagEntry(pane.entry.id, name) }

    // плашка в шапке, которую можно нажать: папка, тег, «+ тег»
    component Chip: Rectangle {
        id: chip
        property string text
        property string icon
        property string tip
        property color tone: Theme.muted
        signal clicked()
        implicitWidth: chipRow.implicitWidth + 14
        implicitHeight: 22
        radius: Theme.radiusSmall
        color: chipHover.hovered ? Qt.alpha(tone, 0.26) : Qt.alpha(tone, 0.12)
        border.color: Qt.alpha(tone, 0.35)
        activeFocusOnTab: true
        Accessible.role: Accessible.Button
        Accessible.name: tip.length > 0 ? tip : text
        Behavior on color { ColorAnimation { duration: Theme.fast } }
        HoverHandler { id: chipHover; cursorShape: Qt.PointingHandCursor }
        TapHandler { onTapped: chip.clicked() }
        Keys.onReturnPressed: clicked()
        Keys.onSpacePressed: clicked()
        FocusRing {}
        Tip { visible: chipHover.hovered && chip.tip.length > 0; text: chip.tip }
        Row {
            id: chipRow
            anchors.centerIn: parent
            spacing: 5
            Icon { visible: chip.icon.length > 0; anchors.verticalCenter: parent.verticalCenter; name: chip.icon; color: chip.tone; size: 12 }
            Text { anchors.verticalCenter: parent.verticalCenter; text: chip.text; textFormat: Text.PlainText; color: chip.tone; font.pixelSize: Theme.fontSmall; font.weight: Font.Medium }
        }
    }

    // крупная кнопка частого действия вверху карточки
    component QuickAction: Rectangle {
        id: quick
        property string icon
        property string title
        property string hint
        signal clicked()
        height: 54
        radius: Theme.radiusLarge
        color: quickHover.hovered ? Theme.hover : Theme.surface
        border.color: quickHover.hovered ? Theme.accent : Theme.border
        activeFocusOnTab: true
        Accessible.role: Accessible.Button
        Accessible.name: title
        Behavior on color { ColorAnimation { duration: Theme.fast } }
        HoverHandler { id: quickHover; cursorShape: Qt.PointingHandCursor }
        TapHandler { onTapped: quick.clicked() }
        Keys.onReturnPressed: clicked()
        Keys.onSpacePressed: clicked()
        FocusRing {}
        Icon { id: quickIcon; x: 14; anchors.verticalCenter: parent.verticalCenter; name: quick.icon; color: Theme.text }
        Column {
            anchors.left: quickIcon.right
            anchors.leftMargin: 12
            anchors.right: parent.right
            anchors.rightMargin: 12
            anchors.verticalCenter: parent.verticalCenter
            spacing: 2
            Text { width: parent.width; text: quick.title; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium; elide: Text.ElideRight }
            Text { width: parent.width; visible: text.length > 0; text: quick.hint; color: Theme.faint; font.pixelSize: Theme.fontSmall; elide: Text.ElideMiddle }
        }
    }
    readonly property var loginField: empty ? undefined : entry.fields.find(f => f.copyAs === "username" && f.value.length > 0)
    readonly property var passwordField: empty ? undefined : entry.fields.find(f => f.copyAs === "password")

    // раздел карточки: заголовок, справа необязательная кнопка, ниже рамка со строками
    component Section: Column {
        id: section
        property string title
        property alias tools: toolRow.data
        default property alias rows: content.data
        width: parent.width
        spacing: 8
        Item {
            width: parent.width
            height: Theme.controlSmall
            Text { anchors.verticalCenter: parent.verticalCenter; x: 2; text: section.title; color: Theme.text; font.pixelSize: Theme.fontBody; font.weight: Font.DemiBold }
            Row { id: toolRow; anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; spacing: 8 }
        }
        Rectangle {
            width: parent.width
            height: content.height
            radius: Theme.radiusLarge
            color: Theme.surface
            border.color: Theme.border
            Column { id: content; width: parent.width }
        }
    }

    // подсказка стоит по центру видимой области, а не содержимого
    Column {
        visible: pane.empty
        parent: pane
        anchors.centerIn: parent
        spacing: 12
        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 52
            height: 52
            radius: Theme.radiusLarge
            color: Theme.surface
            border.color: Theme.border
            Icon { anchors.centerIn: parent; name: "key-round"; size: 22 }
        }
        Text { anchors.horizontalCenter: parent.horizontalCenter; text: qsTr("Выберите запись"); color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.Medium }
        Text { anchors.horizontalCenter: parent.horizontalCenter; text: qsTr("Или создайте новую: Ctrl+N"); color: Theme.muted; font.pixelSize: Theme.fontLabel }
    }

    Column {
        id: body
        visible: !pane.empty
        x: 24
        y: 24
        width: pane.width - 48
        spacing: 22

        Item {
            width: parent.width
            height: Math.max(44, headText.height)
            EntryTile {
                id: headTile
                size: 44
                kind: pane.entry.kind || "login"
                letter: pane.entry.letter || ""
                tint: pane.entry.tint || "transparent"
                brand: pane.entry.brand || ""
                brandInk: pane.entry.brandInk || "transparent"
            }
            Column {
                id: headText
                anchors.left: headTile.right
                anchors.leftMargin: 12
                anchors.right: actions.left
                anchors.rightMargin: 12
                spacing: 5
                Text {
                    width: parent.width
                    text: pane.entry.title || ""
                    textFormat: Text.PlainText
                    color: Theme.text
                    font.pixelSize: Theme.fontHeading
                    font.weight: Font.DemiBold
                    elide: Text.ElideRight
                }
                Flow {
                    width: parent.width
                    spacing: 6
                    Badge { text: (vault.kindLabels[pane.entry.kind || ""] || Theme.kindOf(pane.entry.kind || "").label) }
                    Badge { visible: !!pane.entry.expired; text: qsTr("срок истёк"); tone: Theme.danger }
                    // папка записи: щелчок переносит в другую
                    Chip {
                        id: folderChip
                        icon: "folder"
                        text: pane.entry.group || qsTr("Без папки")
                        tip: qsTr("Перенести в другую папку")
                        onClicked: folderMenu.popup(folderChip, 0, height + 4)
                    }
                    Repeater {
                        model: pane.plainTags
                        Chip {
                            id: tagChip
                            required property string modelData
                            text: "#" + modelData
                            tone: Theme.tagColor(modelData)
                            onClicked: { tagMenu.tag = modelData; tagMenu.popup(tagChip, 0, height + 4) }
                        }
                    }
                    Chip {
                        id: addTag
                        icon: "plus"
                        text: qsTr("тег")
                        tip: qsTr("Добавить тег")
                        onClicked: addTagMenu.popup(addTag, 0, height + 4)
                    }
                }
            }
            Row {
                id: actions
                anchors.right: parent.right
                y: 6
                spacing: 8
                IconBtn {
                    size: Theme.control
                    icon: "star"
                    ink: pane.favorite ? Theme.warn : Theme.muted
                    tip: pane.favorite ? qsTr("Убрать из избранного") : qsTr("В избранное")
                    onClicked: pane.favorite ? vault.untagEntry(pane.entry.id, vault.favoriteTag) : vault.tagEntry(pane.entry.id, vault.favoriteTag)
                }
                Btn { visible: pane.editable; icon: "pencil"; text: pane.narrow ? "" : qsTr("Изменить"); onClicked: vault.edit() }
                Btn {
                    visible: !pane.empty && pane.entry.kind === "crypto_wallet"
                    icon: "wallet"
                    text: pane.narrow ? "" : qsTr("Открыть кошелёк")
                    onClicked: vault.openWallet()
                }
                Btn { id: moreButton; icon: "ellipsis"; onClicked: more.popup(moreButton, moreButton.width - 290, moreButton.height + 4) }
            }
        }

        // запись лежит в корзине: вернуть её можно отсюда же
        Rectangle {
            visible: pane.inBin
            width: parent.width
            height: 48
            radius: Theme.radiusLarge
            color: Qt.alpha(Theme.warn, 0.12)
            border.color: Qt.alpha(Theme.warn, 0.35)
            Icon { id: binIcon; x: 14; anchors.verticalCenter: parent.verticalCenter; name: "trash"; color: Theme.warn }
            Text {
                anchors.left: binIcon.right
                anchors.leftMargin: 10
                anchors.right: restoreButton.left
                anchors.rightMargin: 10
                anchors.verticalCenter: parent.verticalCenter
                text: qsTr("Запись в корзине")
                color: Theme.text
                font.pixelSize: Theme.fontLabel
                elide: Text.ElideRight
            }
            Btn {
                id: restoreButton
                anchors.right: parent.right
                anchors.rightMargin: 10
                anchors.verticalCenter: parent.verticalCenter
                implicitHeight: Theme.controlSmall
                text: qsTr("Восстановить в…")
                onClicked: folderMenu.popup(restoreButton, restoreButton.width - 290, height + 4)
            }
        }

        // то, за чем запись открывают чаще всего: одним щелчком, без поиска нужной строки
        Column {
            width: parent.width
            spacing: 8
            visible: !!pane.loginField || !!pane.passwordField || !!pane.entry.url
            Row {
                width: parent.width
                spacing: 8
                visible: !!pane.loginField || !!pane.passwordField
                QuickAction {
                    visible: !!pane.loginField
                    width: pane.passwordField ? (parent.width - 8) / 2 : parent.width
                    icon: "copy"
                    title: qsTr("Логин")
                    hint: pane.loginField ? pane.loginField.value : ""
                    onClicked: vault.copy(pane.entry.id, "username")
                }
                QuickAction {
                    visible: !!pane.passwordField
                    width: pane.loginField ? (parent.width - 8) / 2 : parent.width
                    icon: "key-round"
                    title: qsTr("Пароль")
                    hint: qsTr("скопировать")
                    onClicked: vault.copy(pane.entry.id, "password")
                }
            }
            QuickAction {
                visible: !!pane.entry.url
                width: parent.width
                icon: "external-link"
                title: qsTr("Открыть сайт")
                hint: pane.entry.url || ""
                onClicked: Qt.openUrlExternally(pane.entry.url)
            }
        }

        // код 2FA: шаг раз в секунду, полоса доезжает короткой анимацией
        Rectangle {
            visible: vault.totp.code !== undefined
            width: parent.width
            height: 84
            radius: Theme.radiusLarge
            color: totpHover.hovered ? Theme.hover : Theme.surface
            border.color: Theme.border
            Behavior on color { ColorAnimation { duration: Theme.fast } }
            HoverHandler { id: totpHover; cursorShape: Qt.PointingHandCursor }
            TapHandler { onTapped: vault.copy(pane.entry.id, "totp") }
            Column {
                x: Theme.inset
                anchors.verticalCenter: parent.verticalCenter
                spacing: 6
                Text {
                    text: pane.narrow ? qsTr("Код 2FA  ·  ещё %1 с").arg(vault.totp.remaining || 0) : qsTr("Код 2FA")
                    color: pane.narrow && (vault.totp.remaining || 0) <= 5 ? Theme.danger : Theme.muted
                    font.pixelSize: Theme.fontSmall
                }
                Text {
                    readonly property string code: vault.totp.code || ""
                    text: code.slice(0, Math.ceil(code.length / 2)) + "  " + code.slice(Math.ceil(code.length / 2))
                    color: Theme.text
                    font.pixelSize: 26
                    font.weight: Font.DemiBold
                }
            }
            Column {
                visible: !pane.narrow
                anchors.right: parent.right
                anchors.rightMargin: Theme.inset
                anchors.verticalCenter: parent.verticalCenter
                spacing: 8
                Text {
                    anchors.right: parent.right
                    text: qsTr("ещё %1 с").arg(vault.totp.remaining || 0)
                    color: (vault.totp.remaining || 0) <= 5 ? Theme.danger : Theme.muted
                    font.pixelSize: Theme.fontSmall
                }
                Pills {
                    width: 120
                    value: vault.totp.remaining || 0
                    total: vault.totp.period || 30
                    tone: (vault.totp.remaining || 0) <= 5 ? Theme.danger : Theme.accent
                }
            }
        }

        Section {
            title: qsTr("Свойства")
            visible: !pane.empty && pane.entry.fields.length > 0
            tools: Btn {
                visible: pane.hasSecrets
                icon: vault.revealed ? "eye-off" : "eye"
                text: vault.revealed ? qsTr("Скрыть") : qsTr("Показать")
                implicitHeight: Theme.controlSmall
                onClicked: vault.setRevealed(!vault.revealed)
            }
            Repeater {
                model: pane.entry.fields || []
                FieldRow {
                    required property var modelData
                    required property int index
                    width: body.width
                    label: modelData.label
                    value: modelData.value
                    hidden: modelData.hidden
                    secret: modelData.protected
                    first: index === 0
                    last: index === pane.entry.fields.length - 1
                    onCopied: vault.copy(pane.entry.id, modelData.copyAs)
                }
            }
        }

        // как агент SSH обращается с этим ключом
        Section {
            id: agent
            readonly property string keyId: !pane.empty && pane.entry.kind === "ssh_key" ? pane.entry.id : ""
            readonly property var options: vault.sshOptions.id === keyId ? vault.sshOptions : ({})
            readonly property var hosts: options.hosts || []
            onKeyIdChanged: if (keyId.length > 0) vault.loadSshOptions(keyId)
            title: qsTr("Агент SSH")
            visible: keyId.length > 0 && options.id !== undefined
            Card {
                width: body.width
                SettingRow {
                    title: qsTr("Предлагать серверам")
                    hint: qsTr("Выключено: агент не показывает этот ключ ни одному серверу")
                    value: agent.options.offer === true
                    onChanged: next => vault.setSshOption(agent.keyId, "offer", next)
                }
                SettingRow {
                    title: qsTr("Спрашивать перед каждой подписью")
                    value: agent.options.confirm === true
                    onChanged: next => vault.setSshOption(agent.keyId, "confirm", next)
                }
                SettingRow {
                    kind: "text"
                    title: qsTr("Серверы")
                    hint: qsTr("Через пробел, можно с *: github.com *.example.com")
                    placeholder: "github.com"
                    value: agent.hosts.join(" ")
                    onChanged: next => vault.setSshHosts(agent.keyId, next)
                }
                SettingRow {
                    title: qsTr("Только для своих серверов")
                    hint: agent.hosts.length > 0
                          ? qsTr("Ключ увидят и получат подпись только %1. Сервер узнаётся по его ключу в known_hosts").arg(agent.hosts.join(", "))
                          : qsTr("Серверов нет: впишите их выше, иначе ключ не достанется никому")
                    value: agent.options.only_hosts === true
                    onChanged: next => vault.setSshOption(agent.keyId, "only_hosts", next)
                }
            }
        }

        Section {
            title: pane.entry.kind === "ssh_key" ? qsTr("Открытый ключ") : qsTr("Заметки")
            visible: !pane.empty && pane.entry.notes.length > 0
            tools: Btn { icon: "copy"; text: qsTr("Копировать"); implicitHeight: Theme.controlSmall; onClicked: vault.copyText(pane.entry.notes, false) }
            Text {
                width: body.width
                padding: Theme.inset
                text: pane.entry.notes || ""
                textFormat: Text.PlainText
                color: Theme.text
                font.pixelSize: Theme.fontBody
                lineHeight: 1.25
                wrapMode: Text.Wrap
            }
        }

        Section {
            title: qsTr("Вложения")
            visible: !pane.empty && pane.entry.attachments.length > 0
            Repeater {
                model: pane.entry.attachments || []
                Item {
                    id: file
                    required property var modelData
                    required property int index
                    width: body.width
                    height: 46
                    Rectangle { visible: file.index > 0; x: Theme.inset; width: parent.width - 2 * Theme.inset; height: 1; color: Theme.border }
                    Icon { id: clip; x: 16; anchors.verticalCenter: parent.verticalCenter; name: "paperclip" }
                    Text {
                        anchors.left: clip.right
                        anchors.leftMargin: 10
                        anchors.right: fileTools.left
                        anchors.rightMargin: 10
                        anchors.verticalCenter: parent.verticalCenter
                        text: qsTr("%1  ·  %2 КиБ").arg(file.modelData.name).arg(Math.ceil(file.modelData.size / 1024))
                        color: Theme.text
                        font.pixelSize: Theme.fontBody
                        elide: Text.ElideMiddle
                    }
                    Row {
                        id: fileTools
                        anchors.right: parent.right
                        anchors.rightMargin: 12
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 8
                        Btn {
                            icon: "download"
                            implicitHeight: Theme.controlSmall
                            onClicked: {
                                saveDialog.attachment = file.modelData.name
                                saveDialog.selectedFile = saveDialog.currentFolder + "/" + file.modelData.name
                                saveDialog.pick()
                            }
                        }
                        Btn { icon: "trash"; danger: true; implicitHeight: Theme.controlSmall; onClicked: vault.removeAttachment(file.modelData.name) }
                    }
                }
            }
        }

        Section {
            title: qsTr("История")
            visible: !pane.empty && pane.entry.history.length > 0
            Repeater {
                model: pane.entry.history || []
                Item {
                    id: version
                    required property var modelData
                    required property int index
                    width: body.width
                    height: 46
                    Rectangle { visible: version.index > 0; x: Theme.inset; width: parent.width - 2 * Theme.inset; height: 1; color: Theme.border }
                    Column {
                        x: 16
                        width: parent.width - restore.width - 44
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 2
                        Text { width: parent.width; text: version.modelData.title; color: Theme.text; font.pixelSize: Theme.fontLabel; elide: Text.ElideRight }
                        Text { text: version.modelData.modified || ""; color: Theme.muted; font.pixelSize: Theme.fontSmall }
                    }
                    Btn {
                        id: restore
                        anchors.right: parent.right
                        anchors.rightMargin: 12
                        anchors.verticalCenter: parent.verticalCenter
                        implicitHeight: Theme.controlSmall
                        text: qsTr("Вернуть")
                        onClicked: vault.restoreHistory(version.modelData.index)
                    }
                }
            }
        }

        Text {
            width: parent.width
            text: (pane.entry.expires ? qsTr("Действует до %1").arg(pane.entry.expires) + "  ·  " : "")
                  + qsTr("Создана %1  ·  изменена %2").arg(pane.entry.created || "").arg(pane.entry.modified || "")
            color: Theme.faint
            font.pixelSize: Theme.fontSmall
            elide: Text.ElideRight
        }
    }
}
