import QtQuick
import QtQuick.Controls

// Новый кошелёк: создать фразу, импортировать фразу или ключ, наблюдать за адресами.
// Фраза показывается один раз, чтобы её записали; хранит её Keywarden.
Item {
    id: form

    // "new", "import" или "watch"
    property string mode: "new"
    signal closed()

    property int words: 12
    // фраза нового кошелька; пусто, пока её не создали
    property string phrase
    readonly property bool writing: phrase.length > 0
    property string error
    property bool busy: false
    // что служба узнала во введённой фразе или ключе
    property var check: ({})

    // уйти с экрана: несохранённая фраза не остаётся ни здесь, ни в службе
    function leave() {
        if (phrase.length > 0)
            wallet.forgetGenerated()
        phrase = ""
        error = ""
        busy = false
        check = ({})
        title.clear()
        passphrase.clear()
        entered.clear()
    }
    onModeChanged: { error = ""; check = ({}); entered.clear() }

    Connections {
        target: wallet
        function onGenerated(phrase) { form.busy = false; form.phrase = phrase }
        function onSeedChecked(text, result) { if (text === entered.text.trim()) form.check = result }
        function onCreated() { form.leave(); form.closed() }
        function onCreateFailed(text) { form.busy = false; form.error = text }
    }

    function submit() {
        if (busy)
            return
        error = ""
        if (title.text.trim().length === 0) {
            error = qsTr("Дайте кошельку название")
            return
        }
        busy = true
        if (mode === "new" && !writing)
            wallet.generate(words)
        else
            wallet.createWallet({ mode: mode, title: title.text.trim(), passphrase: passphrase.text, text: entered.text })
    }

    component Caption: Text {
        topPadding: 16
        bottomPadding: 8
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }
    component Hint: Text {
        width: parent.width
        topPadding: 8
        wrapMode: Text.Wrap
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
        lineHeight: 1.3
    }

    Flickable {
        anchors.top: parent.top
        anchors.bottom: foot.top
        anchors.bottomMargin: 8
        width: parent.width
        contentHeight: fields.height + 16
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}

        Column {
            id: fields
            width: parent.width

            // что делаем: пока фраза на экране, выбор уже сделан
            Rectangle {
                visible: !form.writing
                width: parent.width
                height: 36
                radius: Theme.radius + 2
                color: Theme.surface
                border.color: Theme.border
                Row {
                    x: 3
                    y: 3
                    Repeater {
                        model: [
                            { key: "new", label: qsTr("Создать новый") },
                            { key: "import", label: qsTr("Импортировать") },
                            { key: "watch", label: qsTr("Только наблюдать") }
                        ]
                        Rectangle {
                            id: tab
                            required property var modelData
                            readonly property bool on: form.mode === modelData.key
                            width: (fields.width - 6) / 3
                            height: 30
                            radius: Theme.radius
                            color: on ? Theme.selected : Theme.clear
                            Accessible.role: Accessible.PageTab
                            Accessible.name: modelData.label
                            HoverHandler { id: tabHover; cursorShape: Qt.PointingHandCursor }
                            TapHandler { onTapped: form.mode = tab.modelData.key }
                            Text { anchors.centerIn: parent; text: tab.modelData.label; color: tab.on || tabHover.hovered ? Theme.text : Theme.muted; font.pixelSize: Theme.fontLabel }
                        }
                    }
                }
            }
            Hint {
                visible: !form.writing
                text: form.mode === "new" ? qsTr("Сид-фраза создаётся на этом компьютере и сохраняется в Keywarden. Одна фраза даёт адреса во всех сетях.")
                    : form.mode === "import" ? qsTr("Фраза или приватный ключ одного адреса из другой программы. Сохранится в Keywarden.")
                    : qsTr("Только открытое: балансы и история видны, отправить отсюда нельзя. Сид-фраза не нужна и не хранится.")
            }

            Caption { visible: !form.writing; text: qsTr("Название") }
            Input {
                id: title
                visible: !form.writing
                width: parent.width
                placeholderText: qsTr("Например, Основной")
                onAccepted: form.submit()
            }

            Caption { visible: form.mode === "new" && !form.writing; text: qsTr("Длина фразы") }
            Row {
                visible: form.mode === "new" && !form.writing
                width: parent.width
                spacing: 8
                Repeater {
                    model: [{ count: 12, label: qsTr("12 слов") }, { count: 24, label: qsTr("24 слова") }]
                    Rectangle {
                        id: length
                        required property var modelData
                        readonly property bool on: form.words === modelData.count
                        width: (fields.width - 8) / 2
                        height: 40
                        radius: Theme.radiusLarge
                        color: on ? Qt.alpha(Theme.accent, 0.16) : lengthHover.hovered ? Theme.hover : Theme.surface
                        Behavior on color { ColorAnimation { duration: Theme.fast } }
                        border.color: on ? Theme.accent : Theme.border
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: modelData.label
                        HoverHandler { id: lengthHover; cursorShape: Qt.PointingHandCursor }
                        TapHandler { onTapped: form.words = length.modelData.count }
                        Text { anchors.centerIn: parent; text: length.modelData.label; color: Theme.text; font.pixelSize: Theme.fontLabel }
                    }
                }
            }

            Caption { visible: form.mode === "import"; text: qsTr("Фраза или ключ") }
            Caption { visible: form.mode === "watch"; text: qsTr("Ключи и адреса") }
            TextArea {
                id: entered
                visible: form.mode !== "new"
                width: parent.width
                height: 112
                wrapMode: TextEdit.Wrap
                color: Theme.text
                placeholderTextColor: Theme.faint
                selectionColor: Theme.accent
                selectedTextColor: Theme.accentText
                font.family: Theme.mono
                font.pixelSize: Theme.fontLabel
                leftPadding: 11
                rightPadding: 11
                topPadding: 9
                bottomPadding: 9
                placeholderText: form.mode === "import" ? qsTr("12 или 24 слова через пробел") : qsTr("По одному в строке")
                background: Rectangle { radius: Theme.radius; color: Theme.field; border.color: entered.activeFocus ? Theme.accent : Theme.fieldBorder }
                // проверка идёт с небольшой задержкой: не на каждую букву
                onTextChanged: { form.check = ({}); if (form.mode === "import" && text.trim().length > 0) checker.restart() }
            }
            Timer { id: checker; interval: 300; onTriggered: wallet.checkSeed(entered.text.trim()) }
            Text {
                visible: form.mode === "import" && form.check.ok !== undefined && entered.text.trim().length > 0
                topPadding: 8
                text: form.check.key ? qsTr("приватный ключ: %1").arg(form.check.key)
                    : form.check.ok ? (form.check.label || "") : (form.check.message || qsTr("не распознана"))
                color: form.check.ok ? Theme.good : Theme.warn
                font.pixelSize: Theme.fontSmall
            }
            Hint {
                visible: form.mode === "watch"
                text: qsTr("Bitcoin, Litecoin и Dogecoin: открытый ключ счёта (xpub, zpub, Ltub). Остальные сети: адрес. Перед адресом можно написать подпись через двоеточие.")
            }

            Caption { visible: form.mode !== "watch" && !form.writing && !form.check.key; text: qsTr("Дополнительное слово") }
            Input {
                id: passphrase
                visible: form.mode !== "watch" && !form.writing && !form.check.key
                width: parent.width
                placeholderText: qsTr("Необязательно")
            }
            Hint {
                visible: passphrase.visible
                text: qsTr("Дополнительное слово к фразе. Без него кошелёк не восстановить, его тоже надо записать.")
            }

            // фраза нового кошелька: слова по номерам, как их записывают на бумагу
            Caption { visible: form.writing; topPadding: 0; text: qsTr("Запишите фразу") }
            Hint {
                visible: form.writing
                topPadding: 0
                bottomPadding: 12
                text: qsTr("Фраза сохранится в Keywarden. Копия на бумаге спасёт деньги, если база потеряется. Не фотографируйте её и не храните в заметках.")
            }
            Grid {
                visible: form.writing
                width: parent.width
                columns: 3
                spacing: 8
                Repeater {
                    model: form.writing ? form.phrase.split(" ") : []
                    Rectangle {
                        required property string modelData
                        required property int index
                        width: (fields.width - 16) / 3
                        height: 36
                        radius: Theme.radiusRow
                        color: Theme.surface
                        border.color: Theme.border
                        Text { x: 10; anchors.verticalCenter: parent.verticalCenter; text: index + 1; color: Theme.faint; font.family: Theme.mono; font.pixelSize: Theme.fontSmall }
                        Text { x: 34; anchors.verticalCenter: parent.verticalCenter; text: modelData; color: Theme.text; font.family: Theme.mono; font.pixelSize: Theme.fontLabel }
                    }
                }
            }
        }
    }

    Column {
        id: foot
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 20
        width: parent.width
        spacing: 10
        Text {
            visible: form.error.length > 0
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: form.error
            color: Theme.danger
            font.pixelSize: Theme.fontLabel
        }
        WideButton {
            width: parent.width
            opacity: form.busy ? 0.5 : 1
            text: form.mode === "watch" ? qsTr("Наблюдать")
                : form.mode === "import" ? qsTr("Импортировать")
                : form.writing ? qsTr("Я записал фразу, сохранить кошелёк") : qsTr("Создать фразу")
            onClicked: form.submit()
        }
    }
}
