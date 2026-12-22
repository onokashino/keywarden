import QtQuick
import QtQuick.Controls

// Окно поверх главного (генератор, мастера, выбор): общий вид и появление с небольшим сдвигом.
Popup {
    id: sheet

    modal: true
    // окно забирает клавиатуру: Esc закрывает его, а не уходит в главное окно
    focus: true
    anchors.centerIn: Overlay.overlay
    padding: 22
    background: Rectangle { radius: Theme.radiusLarge; color: Theme.sidebar; border.color: Theme.border }
    Overlay.modal: Rectangle {
        color: "#99000000"
        Behavior on opacity { NumberAnimation { duration: Theme.fast } }
    }
    enter: Transition {
        NumberAnimation { property: "opacity"; from: 0; to: 1; duration: Theme.smooth; easing.type: Easing.OutCubic }
        // окно появляется с лёгким проскоком
        NumberAnimation { property: "scale"; from: 0.95; to: 1; duration: Theme.reveal + 60; easing.type: Easing.OutBack; easing.overshoot: 1.3 }
    }
    exit: Transition {
        NumberAnimation { property: "opacity"; from: 1; to: 0; duration: Theme.fast }
    }
}
