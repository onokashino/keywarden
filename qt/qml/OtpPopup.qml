import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs

// Добавить 2FA открытой записи: секрет, ссылка otpauth:// или QR-код с картинки.
Sheet {
    id: popup

    property string code
    property string problem

    width: 480
    onOpened: { input.clear(); code = ""; problem = ""; input.forceActiveFocus() }

    FilePicker {
        id: imageDialog
        fileMode: FileDialog.OpenFile
        nameFilters: [qsTr("Картинки (*.png *.jpg *.jpeg *.webp *.gif)")]
        onAccepted: vault.scanOtp(selectedFile)
    }
    Connections {
        target: vault
        enabled: popup.opened
        function onOtpPreviewed(code, error) { popup.code = code; popup.problem = error }
        function onOtpScanned(text) { input.text = text; vault.previewOtp(text) }
    }

    contentItem: Column {
        spacing: 14
        Text { text: qsTr("Добавить 2FA"); color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
        Text {
            width: parent.width
            wrapMode: Text.Wrap
            text: qsTr("Вставьте секрет или ссылку otpauth:// с сайта либо покажите картинку с QR-кодом")
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
        }
        Input {
            id: input
            width: parent.width
            echoMode: TextInput.Password
            placeholderText: qsTr("Секрет или otpauth://…")
            onAccepted: if (popup.code.length > 0) { vault.setOtp(text); popup.close() }
            onTextEdited: text.trim().length > 0 ? vault.previewOtp(text) : (popup.code = "", popup.problem = "")
        }
        Row {
            spacing: 8
            Btn { text: qsTr("QR из буфера обмена"); onClicked: vault.scanOtp("") }
            Btn { text: qsTr("QR из файла…"); onClicked: imageDialog.pick() }
        }
        Text {
            visible: popup.code.length > 0 || popup.problem.length > 0
            text: popup.code.length > 0 ? qsTr("Код сейчас: %1. Сверьте его с сайтом").arg(popup.code) : popup.problem
            color: popup.code.length > 0 ? Theme.good : Theme.danger
            font.pixelSize: Theme.fontLabel
        }
        Row {
            anchors.right: parent.right
            spacing: 8
            Btn { text: qsTr("Отмена"); onClicked: popup.close() }
            Btn {
                text: qsTr("Сохранить")
                primary: true
                enabled: popup.code.length > 0
                onClicked: { vault.setOtp(input.text); popup.close() }
            }
        }
    }
}
