import QtQuick
import QtQuick.Controls

// Генератор паролей: окно поверх главного. `accept` задаёт подпись главной кнопки,
// по ней значение уходит сигналом picked (вставить в поле или скопировать).
Sheet {
    id: popup

    property string accept: qsTr("Копировать")
    property string value
    property real bits: 0
    signal picked(string value)

    width: 460

    function refresh() {
        vault.generate(phrase.checked
            ? { mode: "passphrase", words: Math.round(size.value), capitalize: upper.checked, number: digits.checked }
            : { mode: "password", length: Math.round(size.value), lower: true, upper: upper.checked,
                digits: digits.checked, symbols: symbols.checked, exclude_ambiguous: plain.checked })
    }
    onOpened: refresh()
    onClosed: value = ""

    Connections {
        target: vault
        enabled: popup.opened
        function onGenerated(value, bits) { popup.value = value; popup.bits = bits }
    }

    contentItem: Column {
        spacing: 14

        Text { text: qsTr("Генератор"); color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }

        Rectangle {
            width: parent.width
            height: Math.max(52, result.implicitHeight + 24)
            radius: Theme.radiusRow
            color: Theme.surface
            border.color: Theme.border
            Text {
                id: result
                x: 12
                width: parent.width - 24
                anchors.verticalCenter: parent.verticalCenter
                text: popup.value
                color: Theme.text
                font.family: Theme.mono
                font.pixelSize: Theme.fontTitle
                wrapMode: Text.WrapAnywhere
            }
        }
        Text {
            text: qsTr("Стойкость: %1 бит").arg(Math.round(popup.bits))
            color: popup.bits >= 80 ? Theme.good : popup.bits >= 50 ? Theme.muted : Theme.danger
            font.pixelSize: Theme.fontSmall
        }

        Toggle {
            id: phrase
            text: qsTr("Парольная фраза из слов")
            onToggled: { size.value = checked ? 6 : 20; popup.refresh() }
        }
        Row {
            spacing: 12
            Text {
                width: 150
                anchors.verticalCenter: parent.verticalCenter
                text: phrase.checked ? qsTr("Слов: %1").arg(Math.round(size.value))
                                     : qsTr("Длина: %1").arg(Math.round(size.value))
                color: Theme.text
                font.pixelSize: Theme.fontLabel
            }
            Slider {
                HoverHandler { cursorShape: Qt.PointingHandCursor }
                id: size
                width: 250
                from: phrase.checked ? 3 : 8
                to: phrase.checked ? 12 : 64
                stepSize: 1
                value: 20
                onMoved: popup.refresh()
            }
        }
        Toggle { id: upper; checked: true; text: qsTr("Заглавные буквы"); onToggled: popup.refresh() }
        Toggle { id: digits; checked: true; text: qsTr("Цифры"); onToggled: popup.refresh() }
        Toggle { id: symbols; visible: !phrase.checked; checked: true; text: qsTr("Знаки"); onToggled: popup.refresh() }
        Toggle {
            id: plain
            visible: !phrase.checked
            checked: true
            text: qsTr("Без похожих знаков (l, 1, O, 0)")
            onToggled: popup.refresh()
        }

        Row {
            anchors.right: parent.right
            topPadding: 4
            spacing: 8
            Btn { text: qsTr("Закрыть"); onClicked: popup.close() }
            Btn { icon: "refresh-cw"; text: qsTr("Другой"); onClicked: popup.refresh() }
            Btn { text: popup.accept; primary: true; enabled: popup.value.length > 0; onClicked: { popup.picked(popup.value); popup.close() } }
        }
    }
}
