import QtQuick
import QtQuick.Controls

// Редактор записи: черновик приходит из vault.compose() или vault.edit().
Flickable {
    id: pane

    property var draft: ({})
    readonly property bool fresh: !draft.id
    signal closed()

    contentHeight: body.height + 48
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: ScrollBar {}

    Entrance { id: entrance; target: body }
    function load(next) {
        entrance.play()
        draft = next
        title.text = next.title
        tags.text = next.tags
        notes.text = next.notes
        expires.text = next.expires
        autotype.checked = next.autotype
        sequence.text = next.sequence
        windows.text = next.autotypeWindows
        group.currentIndex = Math.max(0, vault.groupChoices.findIndex(g => g.id === next.group))
        fields.clear()
        for (const field of next.fields)
            fields.append({ name: field.name, label: field.label, value: field.value,
                            secret: field.protected, hint: field.hint, custom: field.custom, shown: false })
        confirmDelete.armed = false
        contentY = 0
        title.forceActiveFocus()
        opened = snapshot()
        rateNow()
    }

    // правка закрыта или база заблокирована: пароли черновика не остаются в памяти окна
    function wipe() {
        draft = ({})
        fields.clear()
        for (const input of [title, tags, notes, expires, sequence, windows])
            input.clear()
        opened = ""
    }

    // всё, что введено, одной строкой: по ней видно, менялось ли что-то с открытия
    property string opened
    function snapshot() {
        const parts = [title.text, tags.text, notes.text, expires.text, sequence.text, windows.text,
                       autotype.checked, group.currentIndex]
        for (let i = 0; i < fields.count; i++)
            parts.push(fields.get(i).name, fields.get(i).value)
        return JSON.stringify(parts)
    }
    readonly property bool dirty: visible && opened.length > 0 && snapshot() !== opened
    // закрыть с вопросом, если есть несохранённое
    signal closeRequested()

    function submit() {
        if (title.text.trim().length === 0) {
            title.forceActiveFocus()
            return
        }
        const list = []
        for (let i = 0; i < fields.count; i++) {
            const field = fields.get(i)
            list.push({ name: field.name, value: field.value, protected: field.secret, custom: field.custom })
        }
        vault.save({ id: draft.id, kind: draft.kind, title: title.text, tags: tags.text, notes: notes.text, expires: expires.text,
                     autotype: autotype.checked, sequence: sequence.text, autotypeWindows: windows.text,
                     group: vault.groupChoices[group.currentIndex].id, fields: list, existing: draft.existing })
    }

    ListModel { id: fields }
    Connections {
        target: vault
        function onSaved() { pane.closed() }
    }
    Shortcut { sequence: "Ctrl+S"; enabled: pane.visible; onActivated: pane.submit() }
    Shortcut { sequence: "Escape"; enabled: pane.visible && !generator.opened; onActivated: pane.closeRequested() }

    DatePopup { id: calendar; onPicked: date => expires.text = date }
    // оценка пароля приходит от службы: тот же счёт, что в проверке паролей
    property int strength: -1
    // тот же пароль в других записях: утечка одного сайта открывает и их
    property var reused: []
    property int reusedCount: 0
    Timer { id: rateLater; interval: 250; onTriggered: pane.rateNow() }
    function rateNow() {
        for (let i = 0; i < fields.count; i++)
            if (fields.get(i).name === "Password") {
                const value = fields.get(i).value
                if (value.length === 0) { strength = -1; reusedCount = 0; return }
                const login = [...Array(fields.count).keys()].map(k => fields.get(k)).find(f => f.name === "UserName")
                return vault.rate(value, [title.text, login ? login.value : ""].filter(w => w.length > 0), draft.id || "")
            }
        strength = -1
        reusedCount = 0
    }
    Connections {
        target: vault
        enabled: pane.visible
        function onRated(score, reused, count) {
            pane.strength = score
            pane.reused = reused
            pane.reusedCount = count
        }
    }
    GeneratorPopup {
        id: generator
        property int row: -1
        accept: qsTr("Вставить")
        onPicked: value => { fields.setProperty(row, "value", value); fields.setProperty(row, "shown", true); pane.rateNow() }
    }

    component Caption: Text { color: Theme.muted; font.pixelSize: Theme.fontSmall; font.weight: Font.Medium }

    Column {
        id: body
        x: 24
        y: 24
        width: Math.min(pane.width - 48, 640)
        spacing: 16

        Item {
            width: parent.width
            height: 36
            Text {
                anchors.verticalCenter: parent.verticalCenter
                width: parent.width - kindSelect.width - 12
                elide: Text.ElideRight
                text: pane.fresh ? qsTr("Новая запись") : qsTr("Правка записи")
                color: Theme.text
                font.pixelSize: Theme.fontHeading
                font.weight: Font.DemiBold
            }
            Select {
                id: kindSelect
                anchors.right: parent.right
                width: Math.min(220, parent.width * 0.48)
                readonly property var kinds: Theme.kinds.filter(k => ["login", "card", "identity", "note", "ssh_host"].includes(k.kind))
                model: kinds.map(k => ({ kind: k.kind, label: vault.kindLabels[k.kind] || k.label }))
                textRole: "label"
                currentIndex: Math.max(0, kinds.findIndex(k => k.kind === pane.draft.kind))
                // другой тип это другие поля: черновик собирается заново, несохранённое спросят
                onActivated: index => pane.fresh ? vault.compose(kinds[index].kind) : vault.edit(kinds[index].kind)
            }
        }

        Column {
            width: parent.width
            spacing: 6
            Caption { text: qsTr("Название") }
            Input { id: title; width: parent.width }
        }

        Row {
            width: parent.width
            spacing: 12
            Column {
                width: (parent.width - 12) / 2
                spacing: 6
                Caption { text: qsTr("Папка") }
                Select {
                    id: group
                    width: parent.width
                    model: vault.groupChoices
                    textRole: "label"
                }
            }
            Column {
                width: (parent.width - 12) / 2
                spacing: 6
                Caption { text: qsTr("Теги через запятую") }
                Input { id: tags; width: parent.width }
                // теги, которые уже есть в базе: щелчок добавляет
                Flow {
                    width: parent.width
                    spacing: 6
                    Repeater {
                        model: vault.tags.map(t => t.name).filter(t => !tags.text.split(/[,;]/).map(x => x.trim().replace(/^#/, "")).includes(t)).slice(0, 8)
                        Badge {
                            required property string modelData
                            text: "#" + modelData
                            tone: Theme.muted
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                            TapHandler { onTapped: tags.text = (tags.text.trim().length > 0 ? tags.text.trim() + ", " : "") + parent.modelData }
                        }
                    }
                }
            }
        }

        Repeater {
            model: fields
            Column {
                id: fieldBlock
                required property int index
                required property string name
                required property string label
                required property string value
                required property bool secret
                required property string hint
                required property bool custom
                required property bool shown
                width: body.width
                spacing: 6
                Caption { text: fieldBlock.label }
                Row {
                    visible: fieldBlock.name === "Password" && pane.strength >= 0
                    spacing: 8
                    readonly property var tones: [Theme.danger, Theme.danger, Theme.warn, Theme.good, Theme.good]
                    readonly property var words: [qsTr("очень слабый"), qsTr("слабый"), qsTr("средний"), qsTr("хороший"), qsTr("стойкий")]
                    Row {
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 3
                        Repeater {
                            model: 4
                            Rectangle {
                                required property int index
                                width: 28
                                height: 4
                                radius: 2
                                color: index < Math.max(pane.strength, 1) ? parent.parent.tones[Math.max(pane.strength, 0)] : Theme.selected
                            }
                        }
                    }
                    Text { text: parent.words[Math.max(pane.strength, 0)]; color: parent.tones[Math.max(pane.strength, 0)]; font.pixelSize: Theme.fontSmall }
                }
                Text {
                    visible: fieldBlock.name === "Password" && pane.reusedCount > 0
                    width: parent.width
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    text: pane.reusedCount === 1
                          ? qsTr("Этот пароль уже стоит в записи «%1». Утечка одного сайта откроет оба").arg(pane.reused[0])
                          : pane.reusedCount > pane.reused.length
                          ? qsTr("Этот пароль уже стоит в %1 записях, среди них %2. Утечка одного сайта откроет все").arg(pane.reusedCount).arg(pane.reused.join(", "))
                          : qsTr("Этот пароль уже стоит в записях %1. Утечка одного сайта откроет все").arg(pane.reused.join(", "))
                    color: Theme.warn
                    font.pixelSize: Theme.fontSmall
                }
                Row {
                    width: parent.width
                    spacing: 8
                    Input {
                        width: parent.width - tools.width - (tools.visible ? 8 : 0)
                        text: fieldBlock.value
                        placeholderText: fieldBlock.hint
                        echoMode: fieldBlock.secret && !fieldBlock.shown ? TextInput.Password : TextInput.Normal
                        font.family: fieldBlock.secret && fieldBlock.shown ? Theme.mono : Qt.application.font.family
                        onTextEdited: {
                            fields.setProperty(fieldBlock.index, "value", text)
                            if (fieldBlock.name === "Password")
                                rateLater.restart()
                        }
                    }
                    Row {
                        id: tools
                        spacing: 8
                        visible: fieldBlock.secret || fieldBlock.custom
                        Btn {
                            visible: fieldBlock.secret
                            icon: fieldBlock.shown ? "eye-off" : "eye"
                            onClicked: fields.setProperty(fieldBlock.index, "shown", !fieldBlock.shown)
                        }
                        Btn {
                            visible: fieldBlock.name === "Password"
                            icon: "wand-sparkles"
                            onClicked: { generator.row = fieldBlock.index; generator.open() }
                        }
                        Btn {
                            visible: fieldBlock.custom
                            icon: "trash"
                            danger: true
                            onClicked: fields.remove(fieldBlock.index)
                        }
                    }
                }
            }
        }

        Column {
            width: parent.width
            spacing: 6
            Caption { text: qsTr("Своё поле") }
            Flow {
                width: parent.width
                spacing: 8
                Input { id: newName; width: 220; placeholderText: qsTr("Название поля") }
                Toggle { id: newSecret; height: Theme.control + 4; text: qsTr("скрытое") }
                Btn {
                    icon: "plus"
                    text: qsTr("Добавить")
                    enabled: newName.text.trim().length > 0
                    onClicked: {
                        const name = newName.text.trim()
                        for (let i = 0; i < fields.count; i++)
                            if (fields.get(i).name === name)
                                return
                        fields.append({ name: name, label: name, value: "", secret: newSecret.checked,
                                        hint: "", custom: true, shown: true })
                        newName.clear()
                    }
                }
            }
        }

        Column {
            width: parent.width
            spacing: 6
            Caption { text: qsTr("Срок действия") }
            // в узком окне кнопки переносятся на вторую строку, а не уезжают за край
            Flow {
                width: parent.width
                spacing: 8
                Input {
                    id: expires
                    width: Math.min(Theme.system ? 150 : 260, parent.width)
                    placeholderText: qsTr("ГГГГ-ММ-ДД, пусто: без срока")
                    validator: RegularExpressionValidator { regularExpression: /^(\d{4}-\d{2}-\d{2})?$/ }
                }
                Repeater {
                    model: [{ label: qsTr("3 месяца"), months: 3 }, { label: qsTr("Год"), months: 12 }]
                    Btn {
                        required property var modelData
                        text: modelData.label
                        onClicked: {
                            const day = new Date()
                            day.setMonth(day.getMonth() + modelData.months)
                            expires.text = day.toISOString().slice(0, 10)
                        }
                    }
                }
                Btn { icon: "calendar"; onClicked: calendar.show(expires.text) }
                Btn { visible: expires.text.length > 0; text: qsTr("Без срока"); onClicked: expires.clear() }
            }
        }

        Column {
            width: parent.width
            spacing: 6
            Caption { text: qsTr("Автоввод") }
            Flow {
                width: parent.width
                spacing: 12
                Toggle { id: autotype; height: 36; checked: true; text: qsTr("разрешён") }
                Input {
                    id: sequence
                    width: Math.min(320, parent.width)
                    enabled: autotype.checked
                    placeholderText: "{USERNAME}{TAB}{PASSWORD}{ENTER}"
                }
            }
            TextArea {
                id: windows
                width: parent.width
                enabled: autotype.checked
                color: Theme.text
                placeholderTextColor: Theme.faint
                placeholderText: qsTr("Окна для автоввода, по одному в строке: *Firefox* или *Банк* = {PASSWORD}{ENTER}")
                font.pixelSize: Theme.fontLabel
                wrapMode: TextEdit.Wrap
                padding: 9
                background: Rectangle {
                    radius: Theme.radiusRow
                    color: Theme.field
                    border.color: windows.activeFocus ? Theme.accent : Theme.fieldBorder
                }
            }
        }

        Column {
            width: parent.width
            spacing: 6
            Caption { text: qsTr("Заметки") }
            TextArea {
                id: notes
                width: parent.width
                height: Math.max(96, implicitHeight)
                color: Theme.text
                selectionColor: Theme.accent
                font.pixelSize: Theme.fontBody
                wrapMode: TextEdit.Wrap
                padding: 11
                background: Rectangle {
                    radius: Theme.radiusRow
                    color: Theme.field
                    border.color: notes.activeFocus ? Theme.accent : Theme.fieldBorder
                }
            }
        }

        Item {
            width: parent.width
            height: 32
            Btn {
                id: confirmDelete
                property bool armed: false
                visible: !pane.fresh
                danger: true
                icon: "trash"
                // второе нажатие подтверждает: запись уходит в корзину базы
                text: armed ? qsTr("Точно удалить?") : qsTr("Удалить")
                onClicked: {
                    if (!armed) { armed = true; return }
                    vault.remove(pane.draft.id)
                    pane.closed()
                }
            }
            Row {
                anchors.right: parent.right
                spacing: 8
                Btn { text: qsTr("Отмена"); onClicked: pane.closeRequested() }
                Btn { text: qsTr("Сохранить"); primary: true; onClicked: pane.submit() }
            }
        }
        Text {
            anchors.right: parent.right
            text: qsTr("Ctrl+S сохранить  ·  Esc отмена")
            color: Theme.faint
            font.pixelSize: Theme.fontSmall
        }
    }
}
