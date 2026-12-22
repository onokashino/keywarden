import QtQuick

// Появление содержимого: проявление с небольшим сдвигом (fromX, fromY). Играет один раз по play().
ParallelAnimation {
    id: entrance

    property Item target
    // откуда выезжает содержимое: по умолчанию чуть снизу
    property real fromX: 0
    property real fromY: 8
    function play() { if (Theme.motion && target) restart() }

    NumberAnimation { target: entrance.target; property: "opacity"; from: 0; to: 1; duration: Theme.smooth; easing.type: Easing.OutCubic }
    NumberAnimation { target: shift; property: "x"; from: entrance.fromX; to: 0; duration: Theme.reveal; easing.type: Easing.OutCubic }
    NumberAnimation { target: shift; property: "y"; from: entrance.fromY; to: 0; duration: Theme.reveal; easing.type: Easing.OutCubic }
    // сдвиг через transform: раскладку и привязки цели он не трогает
    property Translate shift: Translate {}
    onTargetChanged: if (target) target.transform = [shift]
}
