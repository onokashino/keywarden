import QtQuick
import QtQuick.Controls

// Генератор паролей: окно поверх главного. `accept` задаёт подпись главной кнопки,
// по ней значение уходит сигналом picked (вставить в поле или скопировать).
Sheet {
    id: popup

    property string accept: qsTr("Копировать")
    property string value
    property real bits: 0
    property bool phrase: false
    property bool upper: true
    property bool digits: true
    property bool symbols: true
    property bool plain: true
    // ступень стойкости 1..4: по ней число горящих пилюль, цвет и подпись
    readonly property int level: bits >= 110 ? 4 : bits >= 80 ? 3 : bits >= 50 ? 2 : 1
    signal picked(string value)

    width: 480

    function refresh() {
        vault.generate(phrase
            ? { mode: "passphrase", words: Math.round(size.value), capitalize: upper, number: digits }
            : { mode: "password", length: Math.round(size.value), lower: true, upper: upper,
                digits: digits, symbols: symbols, exclude_ambiguous: plain })
    }
    // цифры и знаки своим цветом: так легче прочитать пароль глазами
    function tinted(text) {
        let out = ""
        for (const ch of text) {
            const safe = ch === "<" ? "&lt;" : ch === ">" ? "&gt;" : ch === "&" ? "&amp;" : ch
            if (/[0-9]/.test(ch))
                out += "<font color=\"" + Theme.accentInk + "\">" + safe + "</font>"
            else if (/[!-\/:-@\[-`{-~]/.test(ch))
                out += "<font color=\"" + Theme.warn + "\">" + safe + "</font>"
            else
                out += safe
        }
        return out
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
            height: result.height + 64
            radius: Theme.radiusLarge
            color: Theme.surface
            border.color: Theme.border

            Text {
                id: result
                x: Theme.inset
                y: 16
                width: parent.width - 2 * Theme.inset
                height: Math.max(44, implicitHeight)
                textFormat: Text.StyledText
                text: popup.tinted(popup.value)
                color: Theme.text
                font.family: Theme.mono
                font.pixelSize: Theme.fontHeading
                lineHeight: 1.25
                wrapMode: Text.WrapAnywhere
            }
            Pills {
                id: meter
                x: Theme.inset
                anchors.verticalCenter: again.verticalCenter
                width: 120
                count: 4
                total: 4
                value: popup.value.length > 0 ? popup.level : 0
                tone: popup.level >= 3 ? Theme.good : popup.level === 2 ? Theme.warn : Theme.danger
            }
            Text {
                anchors.left: meter.right
                anchors.leftMargin: 10
                anchors.verticalCenter: again.verticalCenter
                text: qsTr("%1 · %2 бит")
                    .arg([qsTr("слабый"), qsTr("средний"), qsTr("надёжный"), qsTr("очень надёжный")][popup.level - 1])
                    .arg(Math.round(popup.bits))
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }
            IconBtn {
                id: again
                anchors.right: parent.right
                anchors.rightMargin: 10
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 10
                icon: "refresh-cw"
                tip: qsTr("Другой")
                onClicked: popup.refresh()
            }
        }

        // пароль или фраза: бегунок переезжает под выбранное
        Rectangle {
            id: mode
            width: parent.width
            height: Theme.control
            radius: Theme.radius
            color: Theme.field

            Rectangle {
                x: popup.phrase ? mode.width / 2 : 3
                y: 3
                width: mode.width / 2 - 3
                height: mode.height - 6
                radius: Theme.radius
                color: Theme.buttonHover
                Behavior on x { NumberAnimation { duration: Theme.reveal; easing.type: Easing.OutCubic } }
            }
            Row {
                anchors.fill: parent
                Repeater {
                    model: [qsTr("Пароль"), qsTr("Фраза")]
                    Rectangle {
                        id: option
                        required property int index
                        required property string modelData
                        readonly property bool chosen: (index === 1) === popup.phrase
                        function pick() {
                            if (chosen)
                                return
                            popup.phrase = index === 1
                            size.value = popup.phrase ? 6 : 20
                            popup.refresh()
                        }
                        width: mode.width / 2
                        height: mode.height
                        radius: Theme.radius
                        color: "transparent"
                        activeFocusOnTab: true
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: modelData
                        Accessible.checked: chosen
                        Keys.onSpacePressed: pick()
                        Keys.onReturnPressed: pick()
                        FocusRing {}
                        Text {
                            anchors.centerIn: parent
                            text: option.modelData
                            color: option.chosen ? Theme.text : Theme.muted
                            font.pixelSize: Theme.fontLabel
                            font.weight: Font.Medium
                            Behavior on color { ColorAnimation { duration: Theme.fast } }
                        }
                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                        TapHandler { onTapped: option.pick() }
                    }
                }
            }
        }

        Rectangle {
            width: parent.width
            height: rows.height
            radius: Theme.radiusLarge
            color: Theme.surface
            border.color: Theme.border

            Column {
                id: rows
                width: parent.width

                SettingRow {
                    title: popup.phrase ? qsTr("Слов") : qsTr("Длина")
                    kind: "custom"
                    Slider {
                        id: size
                        width: 210
                        anchors.verticalCenter: parent.verticalCenter
                        from: popup.phrase ? 3 : 8
                        to: popup.phrase ? 12 : 64
                        stepSize: 1
                        value: 20
                        onMoved: popup.refresh()
                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                        background: Rectangle {
                            x: size.leftPadding
                            y: size.topPadding + size.availableHeight / 2 - 2
                            width: size.availableWidth
                            height: 4
                            radius: 2
                            color: Theme.selected
                            Rectangle { width: size.visualPosition * parent.width; height: 4; radius: 2; color: Theme.accent }
                        }
                        handle: Rectangle {
                            x: size.leftPadding + size.visualPosition * (size.availableWidth - width)
                            y: size.topPadding + size.availableHeight / 2 - 8
                            width: 16
                            height: 16
                            radius: 8
                            color: Theme.text
                            scale: size.pressed ? 1.2 : 1
                            Behavior on scale { NumberAnimation { duration: Theme.fast } }
                        }
                    }
                    Text {
                        width: 24
                        anchors.verticalCenter: parent.verticalCenter
                        horizontalAlignment: Text.AlignRight
                        text: Math.round(size.value)
                        color: Theme.text
                        font.pixelSize: Theme.fontBody
                        font.features: { "tnum": 1 }
                    }
                }
                SettingRow {
                    title: qsTr("Заглавные буквы")
                    hint: popup.phrase ? qsTr("Каждое слово с большой буквы") : ""
                    value: popup.upper
                    onChanged: next => { popup.upper = next; popup.refresh() }
                }
                SettingRow {
                    title: qsTr("Цифры")
                    value: popup.digits
                    onChanged: next => { popup.digits = next; popup.refresh() }
                }
                SettingRow {
                    visible: !popup.phrase
                    title: qsTr("Знаки")
                    value: popup.symbols
                    onChanged: next => { popup.symbols = next; popup.refresh() }
                }
                SettingRow {
                    visible: !popup.phrase
                    title: qsTr("Без похожих знаков")
                    hint: "l, 1, O, 0"
                    value: popup.plain
                    onChanged: next => { popup.plain = next; popup.refresh() }
                }
            }
        }

        Row {
            anchors.right: parent.right
            topPadding: 4
            spacing: 8
            Btn { text: qsTr("Закрыть"); onClicked: popup.close() }
            Btn { text: popup.accept; primary: true; enabled: popup.value.length > 0; onClicked: { popup.picked(popup.value); popup.close() } }
        }
    }
}
