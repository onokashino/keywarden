import QtQuick

// QR-код: всегда чёрный на белом, так его читает любая камера.
Rectangle {
    id: view

    property int size: 0
    // клетки построчно, строкой из 0 и 1
    property string cells
    onCellsChanged: canvas.requestPaint()

    height: width
    radius: Theme.radiusRow
    color: "white"

    Canvas {
        id: canvas
        anchors.fill: parent
        anchors.margins: 16
        onPaint: {
            const context = getContext("2d")
            context.reset()
            if (view.size === 0)
                return
            const cell = Math.floor(width / view.size)
            const shift = Math.floor((width - cell * view.size) / 2)
            context.fillStyle = "black"
            for (let i = 0; i < view.cells.length; i++)
                if (view.cells[i] === "1")
                    context.fillRect(shift + (i % view.size) * cell, shift + Math.floor(i / view.size) * cell, cell, cell)
        }
    }
}
