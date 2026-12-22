import QtQuick

// Блоки экрана появляются по очереди: каждый проявляется и чуть поднимается, следующий
// с небольшой задержкой (order). Играет по play(), с выключенными анимациями ничего не делает.
SequentialAnimation {
    id: rise

    property Item target
    property int order: 0
    function play() { if (Theme.motion && target) restart() }

    PropertyAction { target: rise.target; property: "opacity"; value: 0 }
    PauseAnimation { duration: rise.order * 45 }
    ParallelAnimation {
        NumberAnimation { target: rise.target; property: "opacity"; from: 0; to: 1; duration: Theme.reveal; easing.type: Easing.OutCubic }
        NumberAnimation { target: shift; property: "y"; from: 12; to: 0; duration: Theme.reveal + 60; easing.type: Easing.OutCubic }
    }
    // сдвиг через transform: раскладку и привязки цели он не трогает
    property Translate shift: Translate {}
    onTargetChanged: if (target) target.transform = [shift]
}
