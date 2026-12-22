import QtQuick
import QtQuick.Controls

// Рейка у левого края: база, разделы окна, синхронизация, настройки, блокировка.
Rectangle {
    id: rail

    // открытая страница: "entries", "codes", "settings" или "health"
    property string page: "entries"
    // колонка папок и тегов скрыта: рейка показывает кнопку, которая её возвращает
    property bool treeHidden: false
    signal pageRequested(string page)
    signal generatorRequested()
    signal treeRequested()
    // сколько записей проверка паролей считает проблемными: число на её кнопке
    property int issues: 0

    color: Theme.sidebar

    component RailButton: Rectangle {
        id: button
        property string icon
        property string tip
        property bool current: false
        property color ink: Theme.muted
        property int badge: 0
        signal clicked()

        anchors.horizontalCenter: parent.horizontalCenter
        width: 36
        height: 36
        radius: Theme.radiusRow
        color: current ? Qt.alpha(Theme.accent, 0.16) : hover.hovered ? Theme.hover : Theme.clear
        activeFocusOnTab: true
        Accessible.role: Accessible.Button
        Accessible.name: tip
        Behavior on color { ColorAnimation { duration: Theme.fast } }
        HoverHandler { id: hover; cursorShape: Qt.PointingHandCursor }
        TapHandler { id: railTap; onTapped: button.clicked() }
        scale: railTap.pressed ? 0.92 : 1
        Behavior on scale { NumberAnimation { duration: Theme.fast } }
        Keys.onReturnPressed: clicked()
        Keys.onSpacePressed: clicked()
        FocusRing {}
        // подсказка справа от рейки, а не поверх соседней кнопки
        Tip { visible: hover.hovered; text: button.tip; delay: 400; x: button.width + 8; y: (button.height - height) / 2 }
        Icon {
            anchors.centerIn: parent
            name: button.icon
            size: 18
            color: button.current ? Theme.accentInk : hover.hovered ? Theme.text : button.ink
        }
        Rectangle {
            visible: button.badge > 0
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: -3
            width: Math.max(15, badgeText.implicitWidth + 8)
            height: 15
            radius: 8
            color: Theme.warn
            Text { id: badgeText; anchors.centerIn: parent; text: button.badge > 99 ? "99+" : button.badge; color: Theme.window; font.pixelSize: 10; font.weight: Font.Bold }
        }
    }

    Column {
        y: 10
        width: parent.width
        spacing: 4
        // баз несколько: щелчок по значку открывает их список
        RailButton {
            id: vaultButton
            icon: "shield-check"
            ink: Theme.accent
            tip: vault.profiles.length > 1 ? qsTr("База: %1").arg(vault.fileName) : vault.fileName
            onClicked: if (vault.profiles.length > 1) profileMenu.popup(vaultButton, width + 6, 0)
        }
        Item { width: 1; height: 6 }
        RailButton { icon: "inbox"; tip: qsTr("Записи"); current: rail.page === "entries"; onClicked: rail.pageRequested("entries") }
        RailButton { icon: "timer"; tip: qsTr("Коды 2FA"); current: rail.page === "codes"; onClicked: rail.pageRequested("codes") }
        RailButton { icon: "shield-alert"; tip: qsTr("Проверка паролей"); badge: rail.issues; current: rail.page === "health"; onClicked: rail.pageRequested("health") }
        RailButton { icon: "wand-sparkles"; tip: qsTr("Генератор") + "  Ctrl+G"; onClicked: rail.generatorRequested() }
        RailButton {
            visible: rail.treeHidden && rail.page === "entries"
            icon: "folder"
            tip: qsTr("Показать папки и теги") + "  Ctrl+B"
            onClicked: rail.treeRequested()
        }
    }
    PopMenu {
        id: profileMenu
        Repeater {
            model: vault.profiles
            PopItem {
                required property string modelData
                text: (modelData === "default" ? qsTr("Основная база") : modelData) + (modelData === vault.profile ? "  ✓" : "")
                onTriggered: vault.switchProfile(modelData)
            }
        }
    }

    // состояние синхронизации: видно, не заходя в настройки
    readonly property string syncText: vault.remote.webdav_state || vault.remote.lan_state || ""
    Column {
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 10
        width: parent.width
        spacing: 4
        RailButton {
            visible: rail.syncText.length > 0 || !!vault.sync.held
            icon: "refresh-cw"
            ink: vault.sync.held ? Theme.warn : vault.remote.webdav_url && !vault.remote.webdav_ok ? Theme.danger : Theme.muted
            tip: vault.sync.held ? qsTr("Входящая версия ждёт решения") : rail.syncText
            onClicked: rail.pageRequested("settings")
        }
        RailButton { icon: "settings"; tip: qsTr("Настройки") + "  Ctrl+,"; current: rail.page === "settings"; onClicked: rail.pageRequested("settings") }
        RailButton { icon: "lock"; tip: qsTr("Заблокировать") + "  Ctrl+L"; onClicked: vault.lock() }
    }
}
