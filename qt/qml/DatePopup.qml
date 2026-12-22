import QtQuick
import QtQuick.Controls

// Выбор даты календарём. Дата уходит сигналом picked в виде ГГГГ-ММ-ДД.
Sheet {
    id: popup

    property int year: new Date().getFullYear()
    property int month: new Date().getMonth()
    signal picked(string date)

    width: 320
    padding: 16

    // открыть на месяце уже заданной даты, если она есть
    function show(current) {
        const parts = /^(\d{4})-(\d{2})-\d{2}$/.exec(current || "")
        const base = parts ? new Date(Number(parts[1]), Number(parts[2]) - 1, 1) : new Date()
        year = base.getFullYear()
        month = base.getMonth()
        open()
    }
    function step(by) {
        const next = new Date(year, month + by, 1)
        year = next.getFullYear()
        month = next.getMonth()
    }

    contentItem: Column {
        spacing: 10
        Item {
            width: parent.width
            height: Theme.control
            Btn { icon: "chevron-left"; onClicked: popup.step(-1) }
            Text {
                anchors.centerIn: parent
                readonly property string name: Qt.locale().standaloneMonthName(popup.month)
                text: name.charAt(0).toUpperCase() + name.slice(1) + " " + popup.year
                color: Theme.text
                font.pixelSize: Theme.fontBody
                font.weight: Font.DemiBold
            }
            Btn { anchors.right: parent.right; icon: "chevron-right"; onClicked: popup.step(1) }
        }
        DayOfWeekRow {
            width: parent.width
            delegate: Text {
                required property string shortName
                text: shortName
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
                horizontalAlignment: Text.AlignHCenter
            }
        }
        MonthGrid {
            id: grid
            width: parent.width
            // шесть недель: сетка сама высоту по дням не берёт
            height: 6 * 36
            spacing: 2
            year: popup.year
            month: popup.month
            delegate: Rectangle {
                id: day
                required property var model
                readonly property bool inMonth: model.month === grid.month
                implicitHeight: 34
                radius: Theme.radius
                color: dayHover.hovered && inMonth ? Theme.selected : Theme.clear
                border.color: model.today ? Theme.accent : "transparent"
                Text {
                    anchors.centerIn: parent
                    text: day.model.day
                    color: day.inMonth ? Theme.text : Theme.faint
                    opacity: day.inMonth ? 1 : 0.5
                    font.pixelSize: Theme.fontLabel
                }
                HoverHandler { id: dayHover; enabled: day.inMonth; cursorShape: Qt.PointingHandCursor }
                TapHandler {
                    enabled: day.inMonth
                    onTapped: {
                        const pad = n => String(n).padStart(2, "0")
                        popup.picked(day.model.year + "-" + pad(day.model.month + 1) + "-" + pad(day.model.day))
                        popup.close()
                    }
                }
            }
        }
    }
}
