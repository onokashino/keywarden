import QtQuick

// QR-код 2FA открытой записи: перенос кода в приложение на телефоне.
Sheet {
    id: popup

    property int size: 0
    property string cells

    width: 344
    Connections {
        target: vault
        function onOtpQrReady(size, cells) {
            popup.size = size
            popup.cells = cells
            popup.open()
        }
    }
    // в клетках секрет 2FA: закрытое окно его не хранит
    onClosed: { cells = ""; size = 0 }

    contentItem: Column {
        spacing: 14
        Text { text: qsTr("QR-код 2FA"); color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
        Text {
            width: parent.width
            wrapMode: Text.Wrap
            text: qsTr("Отсканируйте приложением для кодов. В коде секрет 2FA: не показывайте его посторонним.")
            color: Theme.muted
            font.pixelSize: Theme.fontLabel
        }
        QrView { width: parent.width; size: popup.size; cells: popup.cells }
        Btn { anchors.right: parent.right; text: qsTr("Закрыть"); onClicked: popup.close() }
    }
}
