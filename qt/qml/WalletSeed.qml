import QtQuick
import QtQuick.Controls

// Сид-фраза открытого кошелька. Keywarden отдаёт её только после PIN или мастер-пароля;
// показанная фраза сама прячется по таймеру из настроек.
Item {
    id: view

    signal closed()

    // "asking", "auth", "shown" или "failed"
    property string step: "asking"
    property var words: []
    property string passphrase
    property int remaining: 0
    property bool hasPin: false
    property bool byPin: true
    property string error

    function start() {
        hide()
        step = "asking"
        wallet.requestSeed("", true)
    }
    // убрать фразу с экрана и из памяти окна
    function hide() {
        words = []
        passphrase = ""
        remaining = 0
        error = ""
        secret.clear()
    }
    Connections {
        target: wallet
        function onSeedReady(result) {
            if (!view.visible)
                return
            if (result.error !== undefined) {
                view.error = result.error
                // отказ на шаге подтверждения: человек пробует ещё раз
                if (view.step !== "auth")
                    view.step = "failed"
            } else if (result.need_auth === true) {
                view.hasPin = result.pin === true
                view.byPin = view.hasPin
                view.step = "auth"
            } else {
                view.error = ""
                view.words = String(result.phrase || "").split(" ").filter(word => word.length > 0)
                view.passphrase = result.passphrase || ""
                view.remaining = result.seconds || 30
                view.step = "shown"
            }
        }
    }
    Timer {
        interval: 1000
        repeat: true
        running: view.step === "shown" && view.visible
        onTriggered: {
            view.remaining -= 1
            if (view.remaining <= 0) {
                view.hide()
                view.closed()
            }
        }
    }

    component Caption: Text {
        topPadding: 16
        bottomPadding: 8
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }

    Text {
        visible: view.step === "asking" || view.step === "failed"
        anchors.centerIn: parent
        width: parent.width
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
        text: view.step === "failed" ? view.error : qsTr("Спрашиваем Keywarden…")
        color: view.step === "failed" ? Theme.danger : Theme.muted
        font.pixelSize: Theme.fontLabel
    }

    // подтверждение: фразу Keywarden показывает только после PIN или мастер-пароля
    Column {
        visible: view.step === "auth"
        width: parent.width
        Caption { topPadding: 8; text: qsTr("Подтвердите, что это вы") }
        Text {
            width: parent.width
            wrapMode: Text.Wrap
            bottomPadding: 12
            text: qsTr("Фразу Keywarden показывает только после PIN или мастер-пароля.")
            color: Theme.muted
            font.pixelSize: Theme.fontLabel
        }
        Row {
            visible: view.hasPin
            width: parent.width
            spacing: 8
            bottomPadding: 12
            Repeater {
                model: [{ pin: true, label: qsTr("PIN") }, { pin: false, label: qsTr("Мастер-пароль") }]
                Rectangle {
                    id: way
                    required property var modelData
                    readonly property bool on: view.byPin === modelData.pin
                    width: (parent.width - 8) / 2
                    height: 36
                    radius: Theme.radiusLarge
                    color: on ? Qt.alpha(Theme.accent, 0.16) : wayHover.hovered ? Theme.hover : Theme.surface
                    Behavior on color { ColorAnimation { duration: Theme.fast } }
                    border.color: on ? Theme.accent : Theme.border
                    Accessible.role: Accessible.RadioButton
                    Accessible.name: modelData.label
                    HoverHandler { id: wayHover; cursorShape: Qt.PointingHandCursor }
                    TapHandler { onTapped: view.byPin = way.modelData.pin }
                    Text { anchors.centerIn: parent; text: way.modelData.label; color: Theme.text; font.pixelSize: Theme.fontLabel }
                }
            }
        }
        Input {
            id: secret
            width: parent.width
            echoMode: TextInput.Password
            placeholderText: view.byPin && view.hasPin ? qsTr("PIN") : qsTr("Мастер-пароль")
            onVisibleChanged: if (visible) forceActiveFocus()
            onAccepted: confirm.clicked()
        }
    }

    // фраза: слова по номерам, как их записывают на бумагу
    Column {
        visible: view.step === "shown"
        width: parent.width
        Caption { topPadding: 8; text: qsTr("Сид-фраза") }
        Text {
            width: parent.width
            wrapMode: Text.Wrap
            bottomPadding: 12
            text: qsTr("Никому не показывайте и не вводите на сайтах: этими словами тратятся деньги.")
            color: Theme.warn
            font.pixelSize: Theme.fontLabel
        }
        Grid {
            width: parent.width
            columns: 3
            spacing: 8
            Repeater {
                model: view.words
                Rectangle {
                    required property string modelData
                    required property int index
                    width: (view.width - 16) / 3
                    height: 36
                    radius: Theme.radiusRow
                    color: Theme.surface
                    border.color: Theme.border
                    Text { x: 10; anchors.verticalCenter: parent.verticalCenter; text: index + 1; color: Theme.faint; font.family: Theme.mono; font.pixelSize: Theme.fontSmall }
                    Text { x: 34; anchors.verticalCenter: parent.verticalCenter; text: modelData; color: Theme.text; font.family: Theme.mono; font.pixelSize: Theme.fontLabel }
                }
            }
        }
        Caption { visible: view.passphrase.length > 0; text: qsTr("Дополнительное слово") }
        Text { visible: view.passphrase.length > 0; text: view.passphrase; color: Theme.text; font.family: Theme.mono; font.pixelSize: Theme.fontBody }
        Item { width: 1; height: 16 }
        Row {
            spacing: 8
            Btn { icon: "copy"; text: qsTr("Скопировать"); onClicked: wallet.copySeed() }
            Text { anchors.verticalCenter: parent.verticalCenter; text: qsTr("Скроется через %1 с").arg(view.remaining); color: Theme.faint; font.pixelSize: Theme.fontSmall }
        }
    }

    Column {
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 20
        width: parent.width
        spacing: 10
        visible: view.step === "auth" || view.step === "shown"
        Text {
            visible: view.step === "auth" && view.error.length > 0
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: view.error
            color: Theme.danger
            font.pixelSize: Theme.fontLabel
        }
        WideButton {
            id: confirm
            width: parent.width
            text: view.step === "shown" ? qsTr("Скрыть") : qsTr("Показать фразу")
            onClicked: {
                if (view.step === "shown") {
                    view.hide()
                    view.closed()
                } else if (secret.text.length > 0) {
                    view.error = ""
                    wallet.requestSeed(secret.text, view.byPin)
                    // введённое в поле не остаётся: служба своё уже получила
                    secret.clear()
                }
            }
        }
    }
}
