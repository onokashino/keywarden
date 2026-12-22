import QtQuick
import QtQuick.Controls

// Справка: короткие гайды о том, как пользоваться кошельком и чего остерегаться.
Item {
    id: view

    property var guides: []
    property var keys: []

    onVisibleChanged: {
        if (visible && guides.length === 0)
            wallet.ask({ cmd: "guide" }, reply => { view.guides = reply.guides || []; view.keys = reply.keys || [] })
    }

    component Bullet: Row {
        property string text
        property bool risk: false
        width: parent.width
        spacing: 10
        Rectangle { y: 6; width: 6; height: 6; radius: 3; color: risk ? Theme.warn : Theme.accent }
        Text { width: parent.width - 16; wrapMode: Text.Wrap; text: parent.text; color: Theme.text; font.pixelSize: Theme.fontLabel }
    }

    Flickable {
        anchors.fill: parent
        anchors.bottomMargin: 12
        contentHeight: body.height + 24
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}

        Column {
            id: body
            y: 8
            width: parent.width
            spacing: 16

            Repeater {
                model: view.guides
                Rectangle {
                    id: card
                    required property var modelData
                    width: body.width
                    height: text.height + 28
                    radius: Theme.radiusLarge
                    color: Theme.surface
                    border.color: Theme.border
                    Icon { x: 14; y: 16; name: card.modelData.icon; size: 18; color: Theme.accent }
                    Column {
                        id: text
                        x: 44
                        y: 14
                        width: parent.width - 58
                        spacing: 6
                        Text { text: card.modelData.title; color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
                        Text { width: parent.width; wrapMode: Text.Wrap; bottomPadding: 4; text: card.modelData.lead; color: Theme.muted; font.pixelSize: Theme.fontLabel }
                        Repeater {
                            model: card.modelData.points
                            Bullet { required property string modelData; text: modelData }
                        }
                        Repeater {
                            model: card.modelData.risks
                            Bullet { required property string modelData; text: modelData; risk: true }
                        }
                    }
                }
            }

            Rectangle {
                visible: view.keys.length > 0
                width: body.width
                height: keyFlow.height + 28
                radius: Theme.radiusLarge
                color: Theme.surface
                border.color: Theme.border
                Flow {
                    id: keyFlow
                    x: 14
                    y: 14
                    width: parent.width - 28
                    spacing: 16
                    Repeater {
                        model: view.keys
                        Row {
                            id: hint
                            required property var modelData
                            spacing: 6
                            Rectangle {
                                width: keyText.implicitWidth + 12
                                height: 20
                                radius: Theme.radiusSmall
                                color: Theme.field
                                border.color: Theme.fieldBorder
                                Text { id: keyText; anchors.centerIn: parent; text: hint.modelData.key; color: Theme.text; font.family: Theme.mono; font.pixelSize: Theme.fontSmall }
                            }
                            Text { anchors.verticalCenter: parent.verticalCenter; text: hint.modelData.text; color: Theme.muted; font.pixelSize: Theme.fontSmall }
                        }
                    }
                }
            }
        }
    }
}
