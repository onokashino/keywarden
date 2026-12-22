import QtQuick

// Остаток времени пилюлями: горят те, что ещё не истекли.
Row {
    id: pills

    property real value: 0
    property real total: 1
    property color tone: Theme.accent
    property int count: 10
    readonly property int lit: Math.ceil(count * Math.max(value, 0) / Math.max(total, 1))

    height: 4
    spacing: 3
    Repeater {
        model: pills.count
        Rectangle {
            required property int index
            width: (pills.width - pills.spacing * (pills.count - 1)) / pills.count
            height: pills.height
            radius: height / 2
            color: index < pills.lit ? pills.tone : Theme.selected
            Behavior on color { ColorAnimation { duration: Theme.smooth } }
        }
    }
}
