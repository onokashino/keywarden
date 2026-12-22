import QtQuick

// Рамка фокуса: одна на всё окно. Видна, когда элемент выбран с клавиатуры,
// и не мигает при щелчке мышью.
Rectangle {
    // чей фокус показываем; по умолчанию родителя
    property Item target: parent
    // показать рамку независимо от фокуса цели (строка списка, у которого фокус)
    property bool shown: target.activeFocus
        && (target.focusReason === Qt.TabFocusReason || target.focusReason === Qt.BacktabFocusReason
            || target.focusReason === Qt.ShortcutFocusReason)

    anchors.fill: parent
    anchors.margins: -2
    radius: (parent.radius || 0) + 2
    color: "transparent"
    border.width: 2
    border.color: Theme.accentInk
    visible: shown
}
