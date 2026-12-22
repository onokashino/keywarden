import QtQuick
import QtQuick.Controls

// Подпись сообщения ключом своего адреса и проверка чужой подписи. Адрес и текст перед
// подписью целиком покажет Keywarden в своём окне.
Column {
    id: view

    property var network: ({})
    // адрес, которым подписываем: тот, что выбран для получения
    property string address

    property string signedAddress
    property string signature
    property bool busy: false
    property bool needAuth: false
    property bool hasPin: false
    property string error
    // итог проверки: "", "valid", "invalid" или текст ошибки в verifyError
    property string verdict
    property string verifyError

    onAddressChanged: { signature = ""; error = ""; needAuth = false }

    function sign() {
        busy = true
        error = ""
        signature = ""
        wallet.ask({ cmd: "sign_message", coin: network.id, address: address, message: message.text }, reply => {
            view.busy = false
            if (reply.error !== undefined) {
                view.error = reply.error
            } else if (reply.need_auth === true) {
                view.hasPin = reply.pin === true
                view.needAuth = true
            } else {
                view.needAuth = false
                view.signedAddress = reply.address
                view.signature = reply.signature
            }
        })
    }
    function confirm() {
        if (secret.text.length === 0)
            return
        wallet.ask({ cmd: "elevate", secret: secret.text }, reply => {
            if (reply.error !== undefined)
                view.error = reply.error
            else
                view.sign()
        })
        // введённое в поле не остаётся: служба своё уже получила
        secret.clear()
    }
    function verify() {
        verdict = ""
        verifyError = ""
        wallet.ask({ cmd: "verify_message", coin: network.id, address: checkAddress.text.trim(),
                     message: checkMessage.text, signature: checkSignature.text.trim() }, reply => {
            if (reply.error !== undefined)
                view.verifyError = reply.error
            else
                view.verdict = reply.valid === true ? "valid" : "invalid"
        })
    }

    component Caption: Text {
        topPadding: 12
        bottomPadding: 8
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }
    component Area: TextArea {
        id: area
        width: parent.width
        height: Math.max(72, implicitHeight)
        color: Theme.text
        selectionColor: Theme.accent
        placeholderTextColor: Theme.faint
        font.pixelSize: Theme.fontLabel
        wrapMode: TextEdit.Wrap
        padding: 9
        background: Rectangle {
            radius: Theme.radiusRow
            color: Theme.field
            border.color: area.activeFocus ? Theme.accent : Theme.fieldBorder
        }
    }

    Text {
        width: parent.width
        wrapMode: Text.Wrap
        text: qsTr("Подпись доказывает, что адрес ваш, без перевода. Адрес и текст покажет Keywarden в своём окне.")
        color: Theme.muted
        font.pixelSize: Theme.fontSmall
    }
    Caption { text: qsTr("Адрес") }
    Text {
        width: parent.width
        elide: Text.ElideMiddle
        text: view.address.length > 0 ? view.address : qsTr("Сначала дождитесь баланса сети")
        color: view.address.length > 0 ? Theme.text : Theme.muted
        font.family: Theme.mono
        font.pixelSize: Theme.fontLabel
    }
    Caption { text: qsTr("Сообщение") }
    Area { id: message; placeholderText: qsTr("Текст, который подтвердит, что адрес ваш") }
    Item { width: 1; height: 8 }
    Row {
        visible: view.needAuth
        width: parent.width
        spacing: 8
        Input {
            id: secret
            width: parent.width - confirmButton.width - 8
            echoMode: TextInput.Password
            placeholderText: view.hasPin ? qsTr("PIN") : qsTr("Мастер-пароль")
            onAccepted: view.confirm()
        }
        Btn { id: confirmButton; text: qsTr("Подтвердить"); onClicked: view.confirm() }
    }
    Btn {
        visible: !view.needAuth
        // наблюдению подписывать нечем
        enabled: !view.busy && view.address.length > 0 && view.network.watch !== true && message.text.length > 0
        icon: "key-round"
        text: view.busy ? qsTr("Подтвердите подпись в окне Keywarden") : qsTr("Подписать")
        onClicked: view.sign()
    }
    Text {
        visible: view.error.length > 0
        width: parent.width
        topPadding: 8
        wrapMode: Text.Wrap
        text: view.error
        color: Theme.danger
        font.pixelSize: Theme.fontLabel
    }
    Column {
        visible: view.signature.length > 0
        width: parent.width
        Caption { text: qsTr("Подпись") }
        Rectangle {
            width: parent.width
            height: signatureText.implicitHeight + 20
            radius: Theme.radiusRow
            color: Theme.surface
            border.color: Theme.border
            Text {
                id: signatureText
                x: 10
                y: 10
                width: parent.width - 20
                wrapMode: Text.WrapAnywhere
                text: view.signature
                color: Theme.text
                font.family: Theme.mono
                font.pixelSize: Theme.fontSmall
            }
        }
        Item { width: 1; height: 8 }
        Row {
            spacing: 8
            Btn { implicitHeight: Theme.controlSmall; icon: "copy"; text: qsTr("Скопировать подпись"); onClicked: vault.copyText(view.signature, false) }
            Btn {
                implicitHeight: Theme.controlSmall
                text: qsTr("Вместе с адресом")
                onClicked: vault.copyText(view.signedAddress + "\n" + view.signature, false)
            }
        }
    }

    Item { width: 1; height: 20 }
    Rectangle { width: parent.width; height: 1; color: Theme.border }
    Caption { topPadding: 16; text: qsTr("Проверка подписи") }
    Text {
        width: parent.width
        bottomPadding: 8
        wrapMode: Text.Wrap
        text: qsTr("Проверяется на этом устройстве: ключи и сеть для этого не нужны.")
        color: Theme.muted
        font.pixelSize: Theme.fontSmall
    }
    Input { id: checkAddress; width: parent.width; font.family: Theme.mono; font.pixelSize: Theme.fontLabel; placeholderText: qsTr("Адрес") }
    Item { width: 1; height: 8 }
    Area { id: checkMessage; placeholderText: qsTr("Текст в точности как его подписали") }
    Item { width: 1; height: 8 }
    Input { id: checkSignature; width: parent.width; font.family: Theme.mono; font.pixelSize: Theme.fontLabel; placeholderText: qsTr("Подпись") }
    Item { width: 1; height: 8 }
    Btn { text: qsTr("Проверить"); onClicked: view.verify() }
    Text {
        visible: view.verdict.length > 0 || view.verifyError.length > 0
        width: parent.width
        topPadding: 8
        wrapMode: Text.Wrap
        text: view.verifyError.length > 0 ? view.verifyError
            : view.verdict === "valid" ? qsTr("Подпись верна: её сделал владелец этого адреса")
            : qsTr("Подпись не подходит к этому адресу и тексту")
        color: view.verdict === "valid" && view.verifyError.length === 0 ? Theme.good : Theme.danger
        font.pixelSize: Theme.fontLabel
    }
    Item { width: 1; height: 16 }
}
