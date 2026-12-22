import QtQuick
import QtQuick.Controls

// Окно с одним полем: спросить название (папки, тега).
Sheet {
    id: popup

    property string title
    property string placeholder: qsTr("Название")
    // пустой ответ допустим: так метку адреса убирают
    property bool allowEmpty: false
    signal accepted(string name)

    width: 380

    function ask(text) {
        field.text = text
        open()
        field.forceActiveFocus()
        field.selectAll()
    }
    function submit() {
        if (field.text.trim().length === 0 && !allowEmpty)
            return
        accepted(field.text.trim())
        close()
    }

    contentItem: Column {
        spacing: 14
        Text { text: popup.title; color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
        Input { id: field; width: parent.width; placeholderText: popup.placeholder; onAccepted: popup.submit() }
        Row {
            anchors.right: parent.right
            spacing: 8
            Btn { text: qsTr("Отмена"); onClicked: popup.close() }
            Btn { text: qsTr("Готово"); primary: true; enabled: popup.allowEmpty || field.text.trim().length > 0; onClicked: popup.submit() }
        }
    }
}
