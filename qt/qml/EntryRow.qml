import QtQuick

// Одна строка списка записей.
Rectangle {
    id: row

    required property int index
    required property string entryId
    required property string kind
    required property string title
    required property string username
    required property string url
    required property string tags
    required property bool hasOtp
    required property bool expired
    required property string letter
    required property color tint
    required property string brand
    required property color brandInk
    required property string favicon
    property bool current: false
    // слово из строки поиска: его вхождение в название и логин подсвечивается
    property string needle
    function marked(text) {
        const safe = part => part.replace(/&/g, "&amp;").replace(/</g, "&lt;")
        const at = needle.length > 0 ? text.toLowerCase().indexOf(needle) : -1
        if (at < 0)
            return safe(text)
        return safe(text.slice(0, at)) + "<font color=\"" + Theme.accentInk + "\">"
            + safe(text.slice(at, at + needle.length)) + "</font>" + safe(text.slice(at + needle.length))
    }
    readonly property var tagList: tags.length > 0 ? tags.split("  ") : []
    readonly property bool favorite: tagList.includes("#" + vault.favoriteTag)
    // в списке с ручным порядком на строку можно бросить другую запись
    property bool reorderable: false
    // фокус клавиатуры в списке стоит на этой строке
    property bool focused: false
    // запись отмечена в наборе для действий над несколькими
    property bool chosen: false
    signal picked()
    signal activated()
    // щелчок с Ctrl (добавить в набор) и с Shift (набор до этой строки)
    signal toggled()
    signal ranged()
    signal menuRequested()
    signal dragStarted()
    signal dragMoved(point position)
    signal dragEnded()
    signal reordered(string movedId, bool after)

    height: Theme.compact ? 38 : 48
    radius: Theme.radiusRow
    color: chosen ? Qt.alpha(Theme.accent, 0.22) : current ? Theme.selected : hover.hovered ? Theme.hover : Theme.clear
    border.width: chosen ? 1 : 0
    border.color: Qt.alpha(Theme.accent, 0.6)
    Accessible.role: Accessible.ListItem
    Accessible.name: title + (username.length > 0 ? ", " + username : "")

    Behavior on color { ColorAnimation { duration: Theme.fast } }
    FocusRing { anchors.margins: 0; shown: row.focused }
    HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
    DragHandler {
        id: dragger
        // строка остаётся на месте: за указателем едет ярлык из главного окна
        target: null
        onActiveChanged: active ? row.dragStarted() : row.dragEnded()
        onCentroidChanged: if (active) row.dragMoved(centroid.scenePosition)
    }
    DropArea {
        id: drop
        anchors.fill: parent
        enabled: row.reorderable
        keys: ["keywarden/entry"]
        readonly property bool below: containsDrag && drag.y > height / 2
        onDropped: event => row.reordered(event.source.entryId, drag.y > height / 2)
    }
    // куда встанет брошенная запись
    Rectangle {
        visible: drop.containsDrag
        x: 8
        y: drop.below ? parent.height - 1 : -1
        width: parent.width - 16
        height: 2
        radius: 1
        color: Theme.accent
    }
    TapHandler {
        acceptedModifiers: Qt.NoModifier
        onTapped: row.picked()
        onDoubleTapped: row.activated()
    }
    TapHandler { acceptedModifiers: Qt.ControlModifier; onTapped: row.toggled() }
    TapHandler { acceptedModifiers: Qt.ShiftModifier; onTapped: row.ranged() }
    TapHandler { acceptedButtons: Qt.RightButton; onTapped: row.menuRequested() }

    EntryTile {
        id: tile
        anchors.left: parent.left
        anchors.leftMargin: 10
        anchors.verticalCenter: parent.verticalCenter
        size: Theme.compact ? 24 : 32
        kind: row.kind
        letter: row.letter
        tint: row.tint
        brand: row.brand
        brandInk: row.brandInk
        favicon: row.favicon
    }

    readonly property bool active: hover.hovered || current
    // теги и отметки всегда справа; действия под указателем и у выбранной строки встают левее них
    Row {
        id: marks
        anchors.right: parent.right
        anchors.rightMargin: 10
        anchors.verticalCenter: parent.verticalCenter
        spacing: 5
        Icon { visible: row.favorite; anchors.verticalCenter: parent.verticalCenter; name: "star"; color: Theme.warn; size: 14 }
        Badge { visible: row.expired; text: qsTr("истёк"); tone: Theme.danger }
        Repeater {
            // больше трёх тегов в строку не помещается, остальные видны в карточке
            model: row.tagList.filter(tag => tag !== "#" + vault.favoriteTag).slice(0, 3)
            Badge {
                required property string modelData
                text: modelData
                tone: Theme.tagColor(modelData.slice(1))
                fill: Qt.alpha(tone, 0.14)
            }
        }
    }
    Row {
        id: actions
        visible: row.active
        anchors.right: marks.left
        anchors.rightMargin: marks.width > 0 ? 8 : -2
        anchors.verticalCenter: parent.verticalCenter
        spacing: 2
        IconBtn { visible: row.username.length > 0; icon: "copy"; tip: qsTr("Копировать логин"); onClicked: vault.copy(row.entryId, "username") }
        IconBtn {
            visible: row.kind === "login" || row.kind === "ssh_host"
            icon: "key-round"
            tip: qsTr("Копировать пароль")
            onClicked: vault.copy(row.entryId, "password")
        }
        IconBtn { visible: row.hasOtp; icon: "timer"; tip: qsTr("Копировать код 2FA"); onClicked: vault.copy(row.entryId, "totp") }
        IconBtn { visible: row.url.length > 0; icon: "external-link"; tip: qsTr("Открыть сайт"); onClicked: Qt.openUrlExternally(row.url) }
    }
    readonly property real room: width - tile.width - 32 - marks.width - (active && actions.width > 0 ? actions.width + 8 : 0) - 18
    Text {
        id: name
        anchors.left: tile.right
        anchors.leftMargin: 12
        anchors.verticalCenter: parent.verticalCenter
        width: Math.min(implicitWidth, row.room)
        text: row.marked(row.title)
        textFormat: Text.StyledText
        color: Theme.text
        font.pixelSize: Theme.fontBody
        font.weight: Font.Medium
        elide: Text.ElideRight
    }
    Text {
        anchors.left: name.right
        anchors.leftMargin: 10
        anchors.baseline: name.baseline
        width: Math.max(0, row.room - name.width - 10)
        visible: width > 24
        text: row.marked(row.username)
        textFormat: Text.StyledText
        color: Theme.muted
        font.pixelSize: Theme.fontLabel
        elide: Text.ElideRight
    }
}
