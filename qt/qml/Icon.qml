import QtQuick

// Иконка из набора, перекрашенная в цвет `color`.
Item {
    property string name
    property color color: Theme.muted
    property int size: 16

    // свой размер, а не размер картинки: она загружена вдвое крупнее для чётких краёв
    implicitWidth: size
    implicitHeight: size

    Image {
        anchors.fill: parent
        sourceSize: Qt.size(parent.size * 2, parent.size * 2)
        source: parent.name ? "image://icon/" + parent.name + "/" + parent.color.toString().slice(1) : ""
    }
}
