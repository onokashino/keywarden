import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs

// Экран заблокированной базы: поле мастер-пароля.
Rectangle {
    id: screen
    color: Theme.window

    // у службы нет базы: ни открытой, ни заданной в конфиге
    // своё хранилище кошелька, которого ещё нет: файл известен заранее, выбирать его не нужно
    property string ownDb
    readonly property bool own: ownDb.length > 0
    // окно кошелька: чем заняться, если Keywarden не запущен, и как вернуться к его базе
    property bool walletMode: false
    property bool ownStorage: false
    signal storageWanted(bool own)

    readonly property bool fresh: vault.connected && (vault.fileName.length === 0 || own)
    property url newFile
    // `own` к этому моменту ещё не пересчитан: смотрим на сам путь
    onOwnDbChanged: newFile = ownDb.length > 0 ? "file://" + ownDb : ""

    function focusInput() { password.forceActiveFocus() }

    FilePicker {
        id: newDialog
        fileMode: FileDialog.SaveFile
        nameFilters: ["KeePass (*.kdbx)"]
        defaultSuffix: "kdbx"
        onAccepted: { screen.newFile = selectedFile; password.forceActiveFocus() }
    }

    onVisibleChanged: if (visible) entrance.play()
    Entrance { id: entrance; target: form }
    Column {
        id: form
        anchors.centerIn: parent
        width: 340
        spacing: 14

        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 56
            height: 56
            radius: Theme.radiusLarge
            color: Theme.surface
            border.color: Theme.border
            // значок говорит, какое это окно: у менеджера паролей и кошелька экран блокировки общий
            Icon { anchors.centerIn: parent; name: screen.walletMode ? "wallet" : "key-round"; color: Theme.accent; size: 24 }
        }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: screen.ownStorage ? qsTr("Своё хранилище кошелька") : "Keywarden"
            color: Theme.text
            font.pixelSize: Theme.fontDisplay
            font.weight: Font.DemiBold
        }
        Badge {
            anchors.horizontalCenter: parent.horizontalCenter
            visible: !screen.ownStorage
            text: screen.walletMode ? qsTr("Кошелёк") : qsTr("Пароли")
            tone: Theme.accentInk
            fill: Qt.alpha(Theme.accent, 0.16)
        }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: !vault.connected ? qsTr("Служба Keywarden не запущена")
                : screen.own ? qsTr("Придумайте мастер-пароль: им шифруются сид-фразы")
                : screen.fresh ? qsTr("Базы пока нет: создайте новую")
                : vault.keyHint.length > 0 ? vault.fileName + "  ·  " + vault.keyHint : vault.fileName
            color: Theme.muted
            font.pixelSize: Theme.fontLabel
        }
        Btn {
            visible: screen.fresh && !screen.own
            anchors.horizontalCenter: parent.horizontalCenter
            text: screen.newFile.toString().length > 0 ? decodeURIComponent(screen.newFile.toString().split("/").pop())
                                                       : qsTr("Выбрать файл новой базы…")
            onClicked: newDialog.pick()
        }
        TextField {
            id: password
            width: parent.width
            enabled: vault.connected && !vault.busy
            property bool shown: false
            // буква пришла заглавной без Shift: включён Caps Lock
            property bool caps: false
            Keys.onPressed: event => {
                const letter = event.text.length === 1 && event.text.toLowerCase() !== event.text.toUpperCase()
                if (letter)
                    caps = (event.text === event.text.toUpperCase()) !== !!(event.modifiers & Qt.ShiftModifier)
            }
            rightPadding: 44
            echoMode: shown ? TextInput.Normal : TextInput.Password
            Icon {
                anchors.right: parent.right
                anchors.rightMargin: 14
                anchors.verticalCenter: parent.verticalCenter
                name: password.shown ? "eye-off" : "eye"
                HoverHandler { cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: password.shown = !password.shown }
            }
            placeholderText: qsTr("Мастер-пароль")
            placeholderTextColor: Theme.faint
            color: Theme.text
            font.pixelSize: Theme.fontTitle
            padding: 11
            background: Rectangle {
                radius: Theme.radius
                color: Theme.field
                border.color: password.activeFocus ? Theme.accent : Theme.fieldBorder
            }
            onAccepted: {
                if (!screen.fresh) {
                    vault.unlock(text)
                    clear()
                } else if (screen.newFile.toString().length > 0 && text.length >= (screen.own ? 8 : 1) && text === again.text) {
                    vault.create(screen.newFile, text)
                    clear()
                    again.clear()
                }
            }
        }
        TextField {
            id: again
            visible: screen.fresh
            width: parent.width
            echoMode: TextInput.Password
            placeholderText: qsTr("Мастер-пароль ещё раз")
            placeholderTextColor: Theme.faint
            color: Theme.text
            font.pixelSize: Theme.fontTitle
            padding: 11
            background: Rectangle {
                radius: Theme.radius
                color: Theme.field
                border.color: again.activeFocus ? Theme.accent : Theme.fieldBorder
            }
            onAccepted: password.accepted()
        }
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            visible: text.length > 0
            text: vault.busy ? qsTr("Открываю базу…")
                : screen.fresh && again.text.length > 0 && again.text !== password.text ? qsTr("Пароли не совпадают")
                : screen.own && password.text.length > 0 && password.text.length < 8 ? qsTr("Мастер-пароль: не короче 8 символов")
                : password.caps ? qsTr("Включён Caps Lock") : vault.message
            color: vault.busy ? Theme.muted : password.caps && !vault.message ? Theme.warn : Theme.danger
            font.pixelSize: Theme.fontLabel
            wrapMode: Text.Wrap
        }
        Text {
            visible: screen.own
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: qsTr("Восстановить пароль нельзя. Сами деньги при этом вернёт записанная сид-фраза.")
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
        }
        // кошельку Keywarden не обязателен: у него может быть своё хранилище с отдельным паролем
        Text {
            visible: screen.walletMode && !vault.connected && !screen.ownStorage
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: qsTr("Запустите Keywarden или работайте без него: кошелёк заведёт своё хранилище с отдельным мастер-паролем. Кошельки потом можно перенести.")
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
        }
        Btn {
            visible: screen.walletMode && !vault.connected && !screen.ownStorage
            anchors.horizontalCenter: parent.horizontalCenter
            text: qsTr("Работать без Keywarden")
            onClicked: screen.storageWanted(true)
        }
        Btn {
            visible: screen.walletMode && screen.ownStorage
            anchors.horizontalCenter: parent.horizontalCenter
            text: qsTr("К базе Keywarden")
            onClicked: screen.storageWanted(false)
        }
    }
}
