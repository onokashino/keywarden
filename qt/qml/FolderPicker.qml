import QtQuick
import QtQuick.Dialogs

// Системное окно выбора папки. Открывать через pick(), а не open().
FolderDialog {
    id: picker

    // портал отказывает процессу с закрытой памятью: защита снимается, пока окно открыто
    function pick() {
        vault.allowPortal(true)
        lifted = true
        open()
        fallback.restart()
    }
    property bool lifted: false
    function restore() {
        if (!lifted)
            return
        lifted = false
        vault.allowPortal(false)
    }
    onVisibleChanged: if (!visible) restore()
    // окно так и не появилось (портал недоступен): защиту всё равно возвращаем
    property Timer fallback: Timer { interval: 3000; onTriggered: if (!picker.visible) picker.restore() }
}
