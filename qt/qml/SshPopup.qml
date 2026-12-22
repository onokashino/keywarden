import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs

// Ключ SSH: создать новый в базе или взять из файла. Агент отдаёт его программам ssh и git.
Sheet {
    id: popup

    property url keyFile

    width: 480
    onOpened: { title.clear(); passphrase.clear(); keyFile = ""; title.forceActiveFocus() }

    FilePicker {
        id: keyDialog
        fileMode: FileDialog.OpenFile
        onAccepted: popup.keyFile = selectedFile
    }

    contentItem: Column {
        spacing: 14
        Text { text: qsTr("Ключ SSH"); color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
        Input { id: title; width: parent.width; placeholderText: qsTr("Название, например GitHub") }
        Row {
            spacing: 8
            Text { anchors.verticalCenter: parent.verticalCenter; text: qsTr("Алгоритм"); color: Theme.muted; font.pixelSize: Theme.fontLabel }
            Select { id: algorithm; width: 160; model: ["ed25519", "ecdsa", "rsa"] }
        }
        Toggle { id: confirm; text: qsTr("Спрашивать подтверждение при каждом использовании") }
        Rectangle { width: parent.width; height: 1; color: Theme.border }
        Row {
            spacing: 8
            Btn {
                text: popup.keyFile.toString().length > 0 ? decodeURIComponent(popup.keyFile.toString().split("/").pop())
                                                          : qsTr("Взять ключ из файла…")
                onClicked: keyDialog.pick()
            }
            Input {
                id: passphrase
                visible: popup.keyFile.toString().length > 0
                width: 200
                echoMode: TextInput.Password
                placeholderText: qsTr("Пароль ключа, если есть")
            }
        }
        Row {
            anchors.right: parent.right
            spacing: 8
            Btn { text: qsTr("Отмена"); onClicked: popup.close() }
            Btn {
                primary: true
                enabled: title.text.trim().length > 0
                text: popup.keyFile.toString().length > 0 ? qsTr("Добавить из файла") : qsTr("Создать новый")
                onClicked: {
                    if (popup.keyFile.toString().length > 0)
                        vault.importSshKey(title.text, popup.keyFile, passphrase.text, confirm.checked)
                    else
                        vault.generateSshKey(title.text, algorithm.currentText, confirm.checked)
                    popup.close()
                }
            }
        }
    }
}
