import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs

// Настройки: компьютера (конфиг службы) и самой базы. Выключатели и числа сохраняются сразу,
// действия с несколькими полями выполняются кнопкой в подвале карточки.
Item {
    id: page

    // открытый раздел настроек
    property string section: "general"
    // открыть запись из журнала: окно переходит к списку записей
    signal entryRequested()
    readonly property var sections: [
        { key: "general", label: qsTr("Общие"), icon: "settings" },
        { key: "security", label: qsTr("Защита"), icon: "lock" },
        { key: "sync", label: qsTr("Синхронизация"), icon: "refresh-cw" },
        { key: "apps", label: qsTr("Программы"), icon: "square-terminal" },
        { key: "vault", label: qsTr("База и копии"), icon: "database" }
    ]
    readonly property var prefs: vault.prefs
    readonly property var database: vault.database
    readonly property var remote: vault.remote
    readonly property var keyring: vault.keyring
    property url newKeyfile
    onSectionChanged: { scroll.contentY = 0; entrance.play() }
    function openSection(name) { section = name }

    function fileName(url) { return decodeURIComponent(url.toString().split("/").pop()) }

    component Pref: SettingRow {
        property string key
        value: page.prefs[key]
        onChanged: next => vault.setPref(key, next)
    }
    component Db: SettingRow {
        property string key
        value: page.database[key]
        onChanged: next => vault.setDatabase(key, next)
    }
    component Part: Column {
        property string section
        visible: page.section === section
        width: parent.width
        spacing: 26
    }

    FilePicker { id: exportDialog; fileMode: FileDialog.SaveFile; nameFilters: ["CSV (*.csv)"]; defaultSuffix: "csv"; onAccepted: vault.exportCsv(selectedFile) }
    FilePicker { id: twoFasDialog; fileMode: FileDialog.SaveFile; nameFilters: ["2FAS (*.2fas)"]; defaultSuffix: "2fas"; onAccepted: vault.exportTwoFas(selectedFile) }
    FilePicker { id: bitwardenDialog; fileMode: FileDialog.SaveFile; nameFilters: ["JSON (*.json)"]; defaultSuffix: "json"; onAccepted: vault.exportBitwarden(selectedFile) }
    FilePicker { id: kitDialog; fileMode: FileDialog.SaveFile; nameFilters: ["PDF (*.pdf)"]; defaultSuffix: "pdf"; onAccepted: vault.saveEmergencyKit(selectedFile) }
    FilePicker {
        id: importDialog
        fileMode: FileDialog.OpenFile
        nameFilters: [qsTr("Экспорт и базы (*.csv *.json *.1pux *.zip *.kdbx *.kdb *.2fas)")]
        // пароль чужой базы нужен один раз: в поле он не остаётся
        onAccepted: { vault.importFile(selectedFile, importPassword.text); importPassword.clear() }
    }
    FilePicker { id: keyfileDialog; fileMode: FileDialog.OpenFile; onAccepted: page.newKeyfile = selectedFile }
    FilePicker {
        id: newKeyfileDialog
        fileMode: FileDialog.SaveFile
        defaultSuffix: "keyx"
        onAccepted: { vault.generateKeyfile(selectedFile); page.newKeyfile = selectedFile }
    }
    FolderPicker { id: moveDialog; onAccepted: vault.moveDatabase(selectedFolder) }
    FilePicker { id: mergeDialog; fileMode: FileDialog.OpenFile; nameFilters: ["KeePass (*.kdbx)"]; onAccepted: { vault.mergeFile(selectedFile, mergePassword.text); mergePassword.clear() } }
    FilePicker {
        id: copyDialog
        fileMode: FileDialog.SaveFile
        nameFilters: ["KeePass (*.kdbx)"]
        defaultSuffix: "kdbx"
        onAccepted: { vault.saveCopy(selectedFile, copyPassword.text); copyPassword.clear() }
    }
    FolderPicker { id: receiveDialog; onAccepted: vault.receiveVault(receiveCode.text, selectedFolder) }

    Column {
        id: menu
        x: 20
        y: 28
        width: 200
        spacing: 2
        Text { leftPadding: 12; bottomPadding: 14; text: qsTr("Настройки"); color: Theme.text; font.pixelSize: Theme.fontDisplay; font.weight: Font.DemiBold }
        Repeater {
            model: page.sections
            SidebarItem {
                required property var modelData
                width: menu.width
                icon: modelData.icon
                label: modelData.label
                current: page.section === modelData.key
                onPicked: page.section = modelData.key
            }
        }
    }
    Rectangle { x: 232; width: 1; height: parent.height; color: Theme.border }

    Flickable {
        id: scroll
        x: 233
        width: parent.width - x
        height: parent.height
        contentHeight: body.height + 64
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}

        Entrance { id: entrance; target: body }

        Column {
            id: body
            x: 32
            y: 28
            width: Math.min(scroll.width - 64, 720)

            // --- Общие
            Part {
                section: "general"
                Rectangle {
                    visible: !!page.prefs.update_available
                    width: parent.width
                    height: 44
                    radius: Theme.radiusLarge
                    color: Theme.goodSurface
                    Text { x: 18; anchors.verticalCenter: parent.verticalCenter; text: qsTr("Вышла новая версия: %1").arg(page.prefs.update_available || ""); color: Theme.good; font.pixelSize: Theme.fontLabel }
                }
                Card {
                    title: qsTr("Интерфейс")
                    note: qsTr("Хранится на этом компьютере, а не в базе")
                    SettingRow {
                        kind: "custom"
                        title: qsTr("Язык интерфейса")
                        hint: qsTr("Сменится после перезапуска окна")
                        Select {
                            width: 220
                            model: vault.languages
                            textRole: "name"
                            valueRole: "code"
                            Component.onCompleted: currentIndex = Math.max(0, indexOfValue(vault.language))
                            onActivated: vault.setLanguage(currentValue)
                        }
                    }
                    SettingRow { title: qsTr("Плотный список"); hint: qsTr("Строки записей ниже, на экран помещается больше"); value: Theme.compact; onChanged: next => Theme.compact = next }
                    SettingRow { title: qsTr("Анимации"); hint: qsTr("Плавные переходы и появление окон"); value: Theme.motion; onChanged: next => Theme.motion = next }
                }
                Card {
                    title: qsTr("Система")
                    SettingRow { title: qsTr("Запуск при входе"); hint: qsTr("Работать в фоне сразу после входа в систему"); value: vault.autostart; onChanged: next => vault.setAutostart(next) }
                    Pref { key: "tray"; title: qsTr("Значок в трее") }
                }
                Card {
                    title: qsTr("Запись экрана")
                    SettingRow {
                        visible: !!vault.capture.supported
                        title: qsTr("Скрывать окна Keywarden от записи экрана")
                        hint: vault.capture.hint || ""
                        value: !!vault.capture.enabled
                        onChanged: next => vault.setCapture(next)
                    }
                    SettingRow {
                        visible: !vault.capture.supported
                        kind: "custom"
                        title: qsTr("В этом окружении скрыть окна нельзя")
                        hint: vault.capture.hint || ""
                    }
                }
                Card {
                    title: qsTr("Уведомления")
                    Pref { key: "notify_expiry"; title: qsTr("Срок действия"); hint: qsTr("Записи с истёкшим сроком и истекающие за неделю") }
                    Pref { key: "notify_breaches"; title: qsTr("Утечки"); hint: qsTr("Раз в неделю проверять в Have I Been Pwned") }
                    Pref { visible: page.prefs.ssh_agent === true; key: "notify_ssh"; title: qsTr("Ключи SSH вне базы"); hint: qsTr("Сообщать о ключах в ~/.ssh, которых нет в базе") }
                    Pref { key: "check_updates"; title: qsTr("Обновления"); hint: qsTr("Раз в сутки проверять новую версию на GitHub") }
                }
            }

            // --- Защита
            Part {
                section: "security"
                Card {
                    title: qsTr("Блокировка")
                    note: qsTr("Хранится на этом компьютере, а не в базе")
                    Pref { key: "autolock_minutes"; kind: "number"; unit: qsTr("мин"); title: qsTr("После простоя"); hint: qsTr("0 выключает блокировку по простою") }
                    Pref { key: "lock_on_screen_lock"; title: qsTr("Блокировать вместе с экраном") }
                    Pref { key: "lock_on_sleep"; title: qsTr("Блокировать перед сном") }
                    Pref { key: "clipboard_clear_seconds"; kind: "number"; unit: qsTr("с"); title: qsTr("Очищать буфер обмена"); hint: qsTr("Через сколько секунд после копирования") }
                }
                Card {
                    title: qsTr("Быстрая разблокировка")
                    note: page.prefs.pin_set ? qsTr("PIN задан") : qsTr("PIN не задан. Короткий код вместо мастер-пароля, пока компьютер не перезагружали")
                    SettingRow { id: pin; kind: "secret"; title: qsTr("Новый PIN"); hint: qsTr("От 4 символов"); placeholder: "••••" }
                    SettingRow { id: pinPassword; kind: "secret"; title: qsTr("Мастер-пароль"); hint: qsTr("Нужен, чтобы задать PIN") }
                    Pref { visible: !!page.prefs.pin_set; key: "pin_hours"; kind: "number"; unit: qsTr("ч"); title: qsTr("Срок действия PIN"); hint: qsTr("Сколько часов после полной разблокировки он работает") }
                    footer: [
                        Btn { visible: !!page.prefs.pin_set; danger: true; text: qsTr("Убрать PIN"); onClicked: vault.setPin("", "") },
                        Btn {
                            primary: true
                            text: page.prefs.pin_set ? qsTr("Сменить PIN") : qsTr("Задать PIN")
                            enabled: pin.text.length >= 4 && pinPassword.text.length > 0
                            onClicked: { vault.setPin(pin.text, pinPassword.text); pin.clear(); pinPassword.clear() }
                        }
                    ]
                }
                Card {
                    title: qsTr("Ключ базы")
                    note: vault.keyHint.length > 0 ? qsTr("База перешифруется новым ключом. Сейчас используется: %1").arg(vault.keyHint)
                                                   : qsTr("База перешифруется новым ключом")
                    SettingRow { id: oldPassword; kind: "secret"; title: qsTr("Текущий мастер-пароль") }
                    SettingRow { id: newPassword; kind: "secret"; title: qsTr("Новый мастер-пароль"); hint: qsTr("Пусто, если ключом будет только файл") }
                    SettingRow {
                        id: newAgain
                        kind: "secret"
                        title: qsTr("Ещё раз")
                        hint: text.length > 0 && text !== newPassword.text ? qsTr("Новые пароли не совпадают") : ""
                    }
                    SettingRow {
                        kind: "custom"
                        title: qsTr("Файл-ключ")
                        hint: page.newKeyfile.toString().length > 0 ? page.fileName(page.newKeyfile) : qsTr("Не добавлять")
                        Btn { text: qsTr("Выбрать…"); onClicked: keyfileDialog.pick() }
                        Btn { text: qsTr("Создать новый…"); onClicked: newKeyfileDialog.pick() }
                        Btn { visible: page.newKeyfile.toString().length > 0; icon: "trash"; onClicked: page.newKeyfile = "" }
                    }
                    SettingRow {
                        id: yubikey
                        kind: "custom"
                        title: "YubiKey"
                        hint: qsTr("Слот с challenge-response")
                        property string slot: ""
                        Repeater {
                            model: [{ slot: "", label: qsTr("Нет") }, { slot: "1", label: qsTr("Слот 1") }, { slot: "2", label: qsTr("Слот 2") }]
                            Btn {
                                required property var modelData
                                text: modelData.label
                                primary: yubikey.slot === modelData.slot
                                onClicked: yubikey.slot = modelData.slot
                            }
                        }
                    }
                    footer: [
                    Btn { text: qsTr("Подобрать стойкость шифрования"); onClicked: vault.tuneKdf() },
                    Btn {
                        primary: true
                        text: qsTr("Сменить ключ")
                        // нужен новый пароль, файл-ключ или YubiKey
                        enabled: oldPassword.text.length > 0 && newPassword.text === newAgain.text
                                 && (newPassword.text.length > 0 || page.newKeyfile.toString().length > 0 || yubikey.slot.length > 0)
                        onClicked: {
                            vault.changeKey(oldPassword.text, newPassword.text, page.newKeyfile, yubikey.slot)
                            oldPassword.clear(); newPassword.clear(); newAgain.clear(); yubikey.slot = ""; page.newKeyfile = ""
                        }
                    }
                    ]
                }
            }

            // --- Синхронизация
            Part {
                section: "sync"
                Card {
                    visible: !!vault.sync.held
                    title: qsTr("Входящая версия ждёт решения")
                    note: vault.sync.held ? qsTr("%1: убирает записей %2 из %3").arg(vault.sync.held.source).arg(vault.sync.held.removed).arg(vault.sync.held.live) : ""
                    footer: [
                        Btn { text: qsTr("Отклонить удаления"); onClicked: vault.decideSync(false) },
                        Btn { danger: true; text: qsTr("Принять удаления"); onClicked: vault.decideSync(true) }
                    ]
                }
                Card {
                    title: qsTr("Файл базы")
                    note: vault.sync.db_path ? vault.sync.db_path : qsTr("Для Syncthing, Nextcloud, Dropbox: Keywarden следит за файлом и сливает изменения")
                    footer: [
                        Btn { text: qsTr("Синхронизировать сейчас"); enabled: !page.prefs.sync_paused; onClicked: vault.syncNow() },
                        Btn { text: qsTr("Слить с другой базой…"); onClicked: mergeDialog.pick() },
                        Btn { text: qsTr("Переместить в папку…"); onClicked: moveDialog.pick() }
                    ]
                    // слияние как в KeePassXC: копия этой базы или совсем другая, записи по UUID
                    SettingRow { id: mergePassword; kind: "secret"; title: qsTr("Пароль базы для слияния"); hint: qsTr("Её записи добавятся сюда, общие обновятся по времени правки") }
                    Pref { key: "sync_paused"; title: qsTr("Пауза синхронизации"); hint: qsTr("Чужие версии не сливаются, на сервер ничего не уходит, пока пауза включена") }
                    Pref { key: "sync_watch"; title: qsTr("Сразу сливать изменения файла базы") }
                    Pref { visible: !!page.prefs.sync_watch; key: "sync_guard"; title: qsTr("Защита от массового удаления"); hint: qsTr("Входящая версия, которая убирает много записей, ждёт подтверждения") }
                }
                Card {
                    title: qsTr("Сервер WebDAV")
                    note: page.remote.webdav_url ? (page.remote.webdav_state || qsTr("Подключён"))
                                                 : qsTr("База может синхронизироваться с Nextcloud или другим сервером WebDAV")
                    SettingRow { id: davUrl; kind: "text"; title: qsTr("Адрес"); placeholder: "https://…"; text: page.remote.webdav_url || "" }
                    SettingRow { id: davUser; kind: "text"; title: qsTr("Логин"); text: page.remote.webdav_user || "" }
                    SettingRow { id: davPassword; kind: "secret"; title: qsTr("Пароль"); hint: qsTr("Пароль или пароль приложения") }
                    // свой сертификат (NAS): человек сверяет отпечаток с тем, что показывает сервер
                    SettingRow {
                        visible: vault.webdavCertificate.length > 0
                        kind: "custom"
                        title: qsTr("Сертификат сервера не подписан известным центром")
                        hint: qsTr("Сверьте отпечаток SHA-256 с тем, что показывает сервер, и доверяйте, только если он совпадает:") + "\n" + vault.webdavCertificate
                        Btn { text: qsTr("Отмена"); onClicked: vault.answerWebdavCertificate(false) }
                        Btn { primary: true; text: qsTr("Доверять"); onClicked: vault.answerWebdavCertificate(true) }
                    }
                    footer: [
                        Btn { visible: !!page.remote.webdav_url; danger: true; text: qsTr("Отключить"); onClicked: vault.setWebdav("", "", "") },
                        Btn {
                            primary: true
                            text: qsTr("Подключить")
                            enabled: davUrl.text.trim().length > 0
                            onClicked: { vault.setWebdav(davUrl.text, davUser.text, davPassword.text); davPassword.clear() }
                        }
                    ]
                }
                Card {
                    title: qsTr("Обмен в одной сети")
                    note: page.remote.lan_state || qsTr("Компьютеры с этой же базой в вашей сети обмениваются изменениями напрямую")
                    Pref { key: "lan_sync"; title: qsTr("Обмениваться с компьютерами в этой сети") }
                    SettingRow {
                        visible: !!page.prefs.lan_sync && !!page.remote.lan_networks_supported && !!page.remote.lan_network
                        title: qsTr("Доверять этой сети")
                        hint: page.remote.lan_network ? page.remote.lan_network.name : ""
                        value: !!page.remote.lan_network && (page.remote.lan_networks || []).some(n => n.id === page.remote.lan_network.id)
                        onChanged: next => vault.trustNetwork(next)
                    }
                    Repeater {
                        model: page.prefs.lan_sync ? (page.remote.lan_checks || []) : []
                        SettingRow {
                            required property var modelData
                            kind: "custom"
                            title: (modelData.ok === false ? "✗  " : modelData.ok === true ? "✓  " : "·  ") + modelData.text
                            hint: modelData.fix || ""
                        }
                    }
                    Repeater {
                        model: page.prefs.lan_sync ? (page.remote.lan_peers || []) : []
                        SettingRow {
                            required property var modelData
                            kind: "custom"
                            title: (modelData.error ? "✗  " : "✓  ") + modelData.ip
                            // слышно, но забрать базу не вышло: человек должен видеть почему
                            hint: modelData.error ? modelData.error
                                : (modelData.new ? qsTr("Новый компьютер, на связи в %1") : qsTr("На связи в %1")).arg(modelData.seen)
                        }
                    }
                    footer: Btn { visible: !!page.prefs.lan_sync; text: qsTr("Проверить снова"); onClicked: vault.checkLan() }
                }
                Card {
                    title: qsTr("Перенос базы на новый компьютер")
                    note: qsTr("Оба компьютера должны быть в одной сети")
                    SettingRow {
                        kind: "custom"
                        title: qsTr("Отдать с этого компьютера")
                        hint: page.remote.lan_offer ? qsTr("Код: %1. Введите его на новом компьютере").arg(page.remote.lan_offer.code)
                                                    : qsTr("Покажет одноразовый код")
                        Btn { text: page.remote.lan_offer ? qsTr("Отменить передачу") : qsTr("Показать код"); onClicked: vault.offerVault(!page.remote.lan_offer) }
                    }
                    SettingRow {
                        id: receiveRow
                        kind: "custom"
                        title: qsTr("Получить с другого компьютера")
                        hint: qsTr("Код с того компьютера и папка для базы")
                        Input { id: receiveCode; width: 130; placeholderText: qsTr("Код") }
                        Btn { text: qsTr("Получить…"); enabled: receiveCode.text.trim().length > 0; onClicked: receiveDialog.pick() }
                    }
                }
                Card {
                    title: qsTr("Журнал")
                    note: (vault.sync.records || []).length === 0 ? qsTr("Пока ничего не приходило с других устройств") : ""
                    visible: (vault.sync.records || []).length > 0 || page.section === "sync"
                    Repeater {
                        model: vault.sync.records || []
                        Column {
                            id: record
                            required property var modelData
                            readonly property var changes: modelData.changes || []
                            property bool open: false
                            width: parent.width
                            SettingRow {
                                width: parent.width
                                kind: "custom"
                                title: record.modelData.source + ": " + record.modelData.summary
                                hint: record.modelData.when
                                Btn {
                                    visible: record.changes.length > 0
                                    text: record.open ? qsTr("Скрыть записи") : qsTr("Записи: %1").arg(record.changes.length)
                                    onClicked: record.open = !record.open
                                }
                                Btn { visible: !!record.modelData.snapshot; text: qsTr("Отменить"); onClicked: vault.revertSync(record.modelData.id) }
                            }
                            // по записям: что пришло; правка с двух сторон видна отдельно, другая версия в истории
                            Repeater {
                                model: record.open ? record.changes : []
                                SettingRow {
                                    required property var modelData
                                    width: record.width
                                    kind: "custom"
                                    title: modelData.title || qsTr("Без названия")
                                    hint: ({ created: qsTr("добавлена"), updated: qsTr("изменена"), deleted: qsTr("удалена"), moved: qsTr("перемещена"),
                                             conflict: qsTr("правили на обоих устройствах: здесь осталась эта версия, другая в истории записи") })[modelData.change] || modelData.change
                                    Btn {
                                        visible: modelData.change !== "deleted"
                                        text: modelData.change === "conflict" ? qsTr("Сравнить в истории") : qsTr("Открыть")
                                        onClicked: { vault.open(modelData.id); page.entryRequested() }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // --- Программы
            Part {
                section: "apps"
                Card {
                    title: qsTr("SSH-агент")
                    note: qsTr("Ключи из базы для ssh и git, без файлов в ~/.ssh")
                    Pref { key: "ssh_agent"; title: qsTr("Отдавать ключи из базы программам ssh и git") }
                    Pref { visible: !!page.prefs.ssh_agent; key: "ssh_unlock_prompt"; title: qsTr("Показать окно разблокировки, когда ssh нужен ключ") }
                    Pref { visible: !!page.prefs.ssh_agent; key: "ssh_host_config"; title: qsTr("Свой ключ под каждый сервер"); hint: qsTr("Через ~/.ssh/keywarden/config") }
                    Pref { visible: !!page.prefs.ssh_agent; key: "ssh_connect"; title: qsTr("Открывать терминал с ssh из лаунчера") }
                    SettingRow {
                        visible: !!page.prefs.ssh_agent
                        title: qsTr("Подключить ко всем программам")
                        hint: vault.sshSetup.state === "active" ? qsTr("Программы сессии уже видят агент Keywarden")
                            : vault.sshSetup.state === "relogin" ? qsTr("Прописан: заработает после перезахода в систему")
                            : vault.sshSetup.state === "overridden" ? qsTr("Прописан, но сейчас действует другой агент: %1").arg(vault.sshSetup.other || "")
                            : qsTr("Пропишет агент в окружение, чтобы ssh и git находили его сами")
                        value: vault.sshSetup.state !== undefined && vault.sshSetup.state !== "off"
                        onChanged: next => vault.setSshSetup(next)
                    }
                }
                Card {
                    id: hostsCard
                    visible: !!page.prefs.ssh_agent
                    readonly property var fresh: vault.sshConfigHosts.filter(h => !h.in_vault)
                    title: qsTr("Серверы SSH")
                    note: vault.sshHosts.length === 0 && fresh.length === 0 ? qsTr("Серверов пока нет: добавьте запись «Сервер SSH»")
                        : fresh.length > 0 ? qsTr("В ~/.ssh/config есть серверы, которых нет в базе: %1").arg(fresh.length) : ""
                    Repeater {
                        model: vault.sshHosts
                        SettingRow {
                            required property var modelData
                            kind: "custom"
                            title: modelData.title || modelData.alias
                            hint: modelData.address + (modelData.key ? "  ·  " + modelData.key : "")
                        }
                    }
                    footer: Btn { visible: hostsCard.fresh.length > 0; primary: true; text: qsTr("Перенести из ~/.ssh/config"); onClicked: vault.importSshConfig() }
                }
                Card {
                    id: diskKeys
                    visible: !!page.prefs.ssh_agent
                    readonly property var fresh: vault.sshKeys.filter(k => !k.in_vault)
                    title: qsTr("Ключи SSH на диске")
                    note: vault.sshKeys.length === 0 ? qsTr("В ~/.ssh приватных ключей не найдено")
                        : fresh.length === 0 ? qsTr("Все ключи из ~/.ssh уже в базе")
                        : qsTr("Перенесённый ключ отдаёт агент; файл на диске можно удалить")
                    Repeater {
                        model: vault.sshKeys
                        SettingRow {
                            required property var modelData
                            kind: "custom"
                            title: modelData.path
                            hint: modelData.algorithm + (modelData.comment ? "  ·  " + modelData.comment : "")
                            Badge { visible: modelData.in_vault; text: qsTr("в базе"); tone: Theme.good; fill: Theme.goodSurface }
                        }
                    }
                    SettingRow { id: removeFiles; visible: diskKeys.fresh.length > 0; title: qsTr("Удалить файлы после переноса"); value: false; onChanged: next => value = next }
                    footer: Btn {
                        visible: diskKeys.fresh.length > 0
                        primary: true
                        text: qsTr("Перенести в базу")
                        onClicked: vault.migrateSshKeys(diskKeys.fresh.map(k => k.path), removeFiles.value)
                    }
                }
                Card {
                    title: qsTr("Расширение браузера")
                    note: qsTr("Вход одного сайта подходит и к его равнозначным доменам. Остальные сайты сверяются точно")
                    Pref { key: "equivalent_builtin"; title: qsTr("Домены известных сервисов"); hint: qsTr("Google и YouTube, Microsoft и Outlook, Apple и iCloud, Amazon и Яндекс в разных странах") }
                    SettingRow {
                        kind: "text"
                        title: qsTr("Свои равнозначные домены")
                        hint: qsTr("Домены группы через пробел, группы через точку с запятой")
                        placeholder: "example.com example.net; shop.ru shop.by"
                        value: (page.prefs.equivalent_domains || []).map(g => g.join(" ")).join("; ")
                        // служба оставляет только зарегистрированные домены и показывает, что приняла
                        onChanged: next => vault.setPref("equivalent_domains", next.split(";").map(g => g.split(/[\s,]+/).filter(d => d.length > 0)).filter(g => g.length > 1))
                    }
                }
                Card {
                    title: qsTr("Связка ключей (Secret Service)")
                    note: page.keyring.active ? qsTr("Сейчас обслуживает Keywarden, папка «%1»").arg(page.keyring.group || "")
                        : page.keyring.owner ? qsTr("Сейчас обслуживает %1").arg(page.keyring.owner)
                        : qsTr("Сейчас связку ключей никто не обслуживает")
                    SettingRow {
                        title: qsTr("Хранить секреты программ в базе")
                        hint: qsTr("Браузеры, git и другие программы держат токены в папке базы; чтение подтверждается окном")
                        value: !!page.keyring.enabled
                        onChanged: next => vault.setKeyring(next)
                    }
                    footer: Btn { visible: !!page.keyring.enabled; text: qsTr("Перенести из текущей связки"); onClicked: vault.migrateKeyring() }
                }
                Card {
                    title: qsTr("Доверенные программы")
                    note: (vault.access.trusted || []).length === 0 ? qsTr("«Разрешить всегда» пока никому не выдано. Оно действует до блокировки базы")
                                                                    : qsTr("Читают секреты без вопроса до блокировки базы")
                    Repeater {
                        model: vault.access.trusted || []
                        SettingRow {
                            required property string modelData
                            kind: "custom"
                            // ключ доверия: программа и, со следующей строки, её скрипт
                            title: modelData.split("\n")[0]
                            hint: modelData.split("\n").slice(1).join("  ·  ")
                            Btn { danger: true; text: qsTr("Отозвать"); onClicked: vault.revokeAccess(modelData) }
                        }
                    }
                }
                Card {
                    title: qsTr("Журнал доступа")
                    note: (vault.access.journal || []).length === 0 ? qsTr("С запуска службы к секретам никто не обращался")
                                                                    : qsTr("Последние обращения программ к секретам. Хранится в памяти до перезапуска службы")
                    Repeater {
                        model: (vault.access.journal || []).slice(0, 30)
                        SettingRow {
                            required property var modelData
                            kind: "custom"
                            title: modelData.program
                            hint: modelData.when + "  ·  " + modelData.what
                            Badge {
                                text: modelData.outcome === "denied" ? qsTr("отказано") : modelData.outcome === "always" ? qsTr("без вопроса") : qsTr("разрешено")
                                tone: modelData.outcome === "denied" ? Theme.danger : Theme.good
                                fill: modelData.outcome === "denied" ? Theme.surface : Theme.goodSurface
                            }
                        }
                    }
                }
                Card {
                    title: qsTr("Кошелёк")
                    Pref { key: "wallet_spend_auth"; title: qsTr("Перед переводом просить PIN или мастер-пароль") }
                }
            }

            // --- База и копии
            Part {
                section: "vault"
                Card {
                    title: qsTr("База")
                    note: qsTr("Хранится в самой базе и едет с ней на другие устройства")
                    Db { key: "name"; kind: "text"; title: qsTr("Название") }
                    Db { key: "description"; kind: "text"; title: qsTr("Описание") }
                    Db { key: "recycle_bin"; title: qsTr("Корзина"); hint: qsTr("Удалённые записи сначала попадают в корзину") }
                    Db { key: "history_max_items"; kind: "number"; title: qsTr("История записи"); hint: qsTr("Сколько прежних версий хранить; -1 без ограничения") }
                }
                Card {
                    title: qsTr("Импорт")
                    note: qsTr("В новую папку: CSV, JSON Bitwarden, 1Password (.1pux), Proton Pass, другая база KeePass, бэкап 2FAS. Записи, которые уже есть в базе, пропускаются")
                    SettingRow { id: importPassword; kind: "secret"; title: qsTr("Пароль той базы"); hint: qsTr("Только для базы KeePass") }
                    footer: Btn { primary: true; text: qsTr("Выбрать файл…"); onClicked: importDialog.pick() }
                }
                Card {
                    title: qsTr("Копия под другим паролем")
                    note: qsTr("Целая база отдельным файлом: передать другому человеку или положить в сейф")
                    SettingRow { id: copyPassword; kind: "secret"; title: qsTr("Пароль копии") }
                    footer: Btn { text: qsTr("Сохранить копию…"); enabled: copyPassword.text.length > 0; onClicked: copyDialog.pick() }
                }
                Card {
                    title: qsTr("Аварийный лист")
                    note: qsTr("PDF для печати: где лежит база, нужен ли файл-ключ и как её открыть. Мастер-пароль и сид-фразу вписывают от руки")
                    footer: Btn { text: qsTr("Сохранить PDF…"); onClicked: kitDialog.pick() }
                }
                Card {
                    title: qsTr("Экспорт")
                    note: qsTr("В файлах пароли и секреты открытым текстом: удалите их после переноса")
                    SettingRow { kind: "custom"; title: qsTr("Все записи в CSV"); Btn { text: qsTr("Сохранить…"); onClicked: exportDialog.pick() } }
                    SettingRow { kind: "custom"; title: qsTr("Всё в JSON для Bitwarden"); hint: qsTr("С папками, историей паролей и ключами доступа; без вложений"); Btn { text: qsTr("Сохранить…"); onClicked: bitwardenDialog.pick() } }
                    SettingRow { kind: "custom"; title: qsTr("Коды 2FA для приложения 2FAS"); Btn { text: qsTr("Сохранить…"); onClicked: twoFasDialog.pick() } }
                }
                Card {
                    title: qsTr("Резервные копии")
                    note: vault.backups.length === 0 ? qsTr("Копий пока нет") : qsTr("Восстановление заменяет базу; текущая сама уходит в копии")
                    Pref { key: "backups_keep"; kind: "number"; title: qsTr("Сколько копий хранить") }
                    Repeater {
                        model: vault.backups
                        SettingRow {
                            id: backup
                            required property var modelData
                            property bool armed: false
                            kind: "custom"
                            title: modelData.when
                            hint: qsTr("%1 КиБ").arg(Math.ceil(modelData.size / 1024)) + "  ·  " + modelData.kind
                            Btn {
                                danger: backup.armed
                                // второе нажатие подтверждает замену базы
                                text: backup.armed ? qsTr("Точно заменить базу?") : qsTr("Восстановить")
                                onClicked: {
                                    if (!backup.armed) { backup.armed = true; return }
                                    vault.restoreBackup(backup.modelData.name)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
