import QtQuick

// Плитка записи: своя иконка сайта, логотип сервиса, буква на цветном фоне (логины)
// или иконка типа записи.
Rectangle {
    id: tile

    property string kind
    property string letter
    property color tint
    property string brand
    property color brandInk
    property string favicon
    property int size: 32
    // круглая плитка: монеты в кошельке
    property bool round: false
    readonly property string look: favicon.length > 0 ? "favicon" : brand.length > 0 ? "brand"
        : (kind === "login" || kind === "passkey") ? "letter" : "kind"
    // у почти чёрных логотипов (белые на плитке) подложка обычная, у цветных в цвет бренда
    readonly property bool tinted: look === "brand" && brandInk != "#ffffff"

    width: size
    height: size
    radius: round ? size / 2 : size * 0.25
    color: look === "letter" ? tint : tinted ? Qt.alpha(brandInk, 0.15) : Theme.surface
    border.width: look === "letter" ? 0 : 1
    border.color: tinted ? Qt.alpha(brandInk, 0.28) : Theme.border

    Text {
        anchors.centerIn: parent
        visible: tile.look === "letter"
        text: tile.letter
        color: "white"
        font.pixelSize: tile.size * 0.45
        font.weight: Font.DemiBold
    }
    Icon {
        anchors.centerIn: parent
        visible: tile.look === "kind"
        name: tile.look === "kind" ? Theme.kindOf(tile.kind).icon : ""
        color: Theme.accent
        size: tile.size * 0.5
    }
    Image {
        anchors.centerIn: parent
        visible: tile.look === "brand"
        width: Math.round(tile.size * 0.56)
        height: width
        sourceSize: Qt.size(width * 2, height * 2)
        source: tile.look === "brand" ? "image://brand/" + tile.brand + "/" + tile.brandInk.toString().slice(1) : ""
    }
    Image {
        anchors.centerIn: parent
        visible: tile.look === "favicon"
        width: Math.round(tile.size * 0.62)
        height: width
        sourceSize: Qt.size(width * 2, height * 2)
        source: tile.favicon
    }
}
