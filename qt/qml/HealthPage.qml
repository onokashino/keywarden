import QtQuick
import QtQuick.Controls

// Проверка паролей: счётчики и записи с проблемами, самые серьёзные сверху.
Item {
    id: page

    readonly property var report: vault.health
    readonly property bool ready: report.checked !== undefined
    signal picked(string id)

    // подпись и цвет одной проблемы записи
    function describe(issue) {
        switch (issue.kind) {
        case "breached": return [qsTr("в утечках: %1").arg(issue.count), Theme.danger]
        case "weak": return [qsTr("слабый %1/4").arg(issue.score), Theme.danger]
        case "reused": return [qsTr("повтор ×%1").arg(issue.count), Theme.warn]
        case "old": return [qsTr("%1 мес. без смены").arg(Math.floor(issue.days / 30)), Theme.muted]
        case "expired": return [qsTr("срок истёк"), Theme.danger]
        case "insecure": return [qsTr("http без шифрования"), Theme.warn]
        case "no_two_factor": return [qsTr("можно включить 2FA"), Theme.accentInk]
        case "passkey_ready": return [qsTr("можно ключ доступа"), Theme.accentInk]
        case "bad_seed": return [qsTr("фраза: %1").arg(issue.message), Theme.danger]
        case "address_mismatch": return [qsTr("чужие адреса: %1").arg(issue.addresses.length), Theme.danger]
        }
        return [issue.kind, Theme.muted]
    }

    component Count: Item {
        id: count
        property int value: 0
        property string label
        property color tone: Theme.text
        width: parent.width / 6
        height: parent.height
        Rectangle { visible: count.x > 0; width: 1; height: parent.height - 24; anchors.verticalCenter: parent.verticalCenter; color: Theme.border }
        Column {
            x: 18
            anchors.verticalCenter: parent.verticalCenter
            spacing: 2
            Text { text: count.value; color: count.value > 0 ? count.tone : Theme.faint; font.pixelSize: Theme.fontDisplay; font.weight: Font.DemiBold }
            Text { text: count.label; color: Theme.muted; font.pixelSize: Theme.fontSmall }
        }
    }

    Column {
        id: head
        x: 32
        y: 28
        width: parent.width - 64
        spacing: 18

        Item {
            width: parent.width
            height: 34
            Text {
                anchors.verticalCenter: parent.verticalCenter
                text: qsTr("Проверка паролей")
                color: Theme.text
                font.pixelSize: Theme.fontDisplay
                font.weight: Font.DemiBold
            }
            Row {
                anchors.right: parent.right
                spacing: 8
                Btn { text: qsTr("Проверить снова"); enabled: !vault.healthBusy; onClicked: vault.checkHealth(false) }
                Btn { text: qsTr("Проверить утечки"); enabled: !vault.healthBusy; onClicked: vault.checkHealth(true) }
            }
        }
        Text {
            width: parent.width
            wrapMode: Text.Wrap
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
            text: vault.healthBusy ? qsTr("Проверяю…")
                : !page.ready ? ""
                : page.report.breaches_checked ? qsTr("Проверено записей: %1, исключено из отчёта: %2. Утечки проверены в Have I Been Pwned: наружу ушли только первые знаки хеша.").arg(page.report.checked).arg(page.report.excluded || 0)
                : qsTr("Проверено записей: %1, исключено из отчёта: %2. Утечки не проверялись: это запрос в сеть, он делается только по кнопке.").arg(page.report.checked).arg(page.report.excluded || 0)
        }
        Rectangle {
            visible: page.ready
            width: parent.width
            height: 76
            radius: Theme.radiusLarge
            color: Theme.surface
            border.color: Theme.border
            Row {
            anchors.fill: parent
            Count { value: page.report.breached || 0; label: qsTr("в утечках"); tone: Theme.danger }
            Count { value: page.report.weak || 0; label: qsTr("слабых"); tone: Theme.danger }
            Count { value: page.report.reused || 0; label: qsTr("повторов"); tone: Theme.warn }
            Count { value: page.report.old || 0; label: qsTr("старых"); tone: Theme.text }
            Count { value: page.report.expired || 0; label: qsTr("истёкших"); tone: Theme.danger }
            Count { value: page.report.insecure || 0; label: qsTr("по http"); tone: Theme.warn }
            }
        }
    }

    ListView {
        id: list
        anchors.top: head.bottom
        anchors.topMargin: 14
        anchors.bottom: parent.bottom
        x: 22
        width: parent.width - 44
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}
        model: page.ready ? page.report.items : []
        delegate: Rectangle {
            id: row
            required property var modelData
            width: list.width
            height: 57
            radius: Theme.radiusRow
            color: hover.hovered ? Theme.hover : Theme.clear
            Behavior on color { ColorAnimation { duration: Theme.fast } }
            HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
            TapHandler { onTapped: page.picked(row.modelData.id) }
            EntryTile {
                id: tile
                x: 10
                anchors.verticalCenter: parent.verticalCenter
                kind: row.modelData.kind
                letter: vault.entries.letterOf(row.modelData.title)
                tint: vault.entries.tintOf(row.modelData.title)
            }
            Column {
                anchors.left: tile.right
                anchors.leftMargin: 12
                anchors.right: marks.left
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                spacing: 3
                Text { width: parent.width; text: row.modelData.title; textFormat: Text.PlainText; color: Theme.text; font.pixelSize: Theme.fontBody; font.weight: Font.Medium; elide: Text.ElideRight }
                Text { width: parent.width; visible: text.length > 0; text: row.modelData.username; textFormat: Text.PlainText; color: Theme.muted; font.pixelSize: Theme.fontSmall; elide: Text.ElideRight }
            }
            Row {
                id: marks
                anchors.right: parent.right
                anchors.rightMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                spacing: 6
                Btn {
                    visible: hover.hovered
                    implicitHeight: Theme.controlSmall
                    text: qsTr("Не проверять")
                    onClicked: vault.excludeFromHealth(row.modelData.id, true)
                }
                Repeater {
                    model: row.modelData.issues
                    Badge {
                        required property var modelData
                        readonly property var look: page.describe(modelData)
                        text: look[0]
                        tone: look[1]
                    }
                }
            }
        }
        Text {
            anchors.centerIn: parent
            visible: page.ready && list.count === 0 && !vault.healthBusy
            text: qsTr("Проблем не найдено")
            color: Theme.good
            font.pixelSize: Theme.fontBody
        }
    }
}
