import QtQuick

// Появление содержимого: проявление с небольшим сдвигом снизу. Играет один раз по play().
ParallelAnimation {
    id: entrance

    property Item target
    function play() { if (Theme.motion && target) restart() }

    NumberAnimation { target: entrance.target; property: "opacity"; from: 0; to: 1; duration: Theme.smooth; easing.type: Easing.OutCubic }
    NumberAnimation { target: shift; property: "y"; from: 8; to: 0; duration: Theme.smooth; easing.type: Easing.OutCubic }
    // сдвиг через transform: раскладку и привязки цели он не трогает
    property Translate shift: Translate {}
    onTargetChanged: if (target) target.transform = [shift]
}
