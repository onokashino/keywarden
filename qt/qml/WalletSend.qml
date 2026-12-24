import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs

// Перевод во всех сетях: получатели, сумма, комиссия, монеты или токены, подтверждение.
// Адрес и сумму Keywarden ещё раз покажет в своём окне перед подписью.
Item {
    id: form

    property var network: ({})
    // с какого адреса счёта идёт перевод в сетях со счетами
    property int fromIndex: 0
    signal closed()
    // человек выбрал другой адрес отправителя
    signal fromPicked(int index)

    readonly property var sending: wallet.sending
    readonly property string step: sending.state || ""
    readonly property string symbol: sending.symbol || network.symbol || ""
    readonly property var rates: sending.rates || []
    // сети со счетами (Ethereum, BNB): один получатель, выбор монеты или токена, цена газа
    // операция без формы: "replace" (замена перевода из истории) или "stake"; пусто: перевод
    readonly property string bare: sending.bare || ""
    // вид формы известен по сети ещё до ответа службы: форма рисуется сразу
    readonly property string kind: sending.kind || (["eth", "bnb"].includes(network.id || "") ? "evm"
        : ["sol", "tron"].includes(network.id || "") ? "acct" : "")
    readonly property bool preparing: step === "preparing"
    readonly property bool evm: kind === "evm"
    // Solana и TRON: тоже счёт и токены, но без цены газа
    readonly property bool acct: kind === "acct"
    readonly property bool single: evm || acct
    // уровни платы за приоритет Solana: комиссия на каждом
    readonly property var levels: sending.levels || []
    // что отправляем: 0 монета сети, дальше токены адреса
    property int asset: 0
    onAssetChanged: replan.restart()
    readonly property var plan: sending.plan || ({})
    readonly property bool planned: plan.sent !== undefined && (sending.planError || "").length === 0

    // отправить первому получателю всё, что останется
    property bool all: false
    // 0 за сутки, 1 за час, 2 в следующий блок, 3 своя цена байта
    property int speed: 1
    property string ownRate
    // монеты, выбранные вручную; пусто: выбирает кошелёк
    property var picked: []
    property bool coinsOpen: false
    ListModel { id: rows; ListElement { to: ""; amount: "" } }

    function draft() {
        const recipients = []
        for (let i = 0; i < rows.count; i++)
            recipients.push({ to: rows.get(i).to, amount: rows.get(i).amount })
        return { recipients: recipients, all: all, speed: speed, rate: ownRate, picked: picked, asset: asset }
    }
    // пересчёт идёт с небольшой задержкой: не на каждую набранную букву
    Timer {
        id: replan
        interval: 250
        onTriggered: {
            if (form.step !== "edit")
                return
            wallet.planSend(form.draft())
            wallet.checkContact(rows.get(0).to)
        }
    }
    // человек вводит имя для адреса из поля «Кому»
    property bool naming: false
    onAllChanged: replan.restart()
    onSpeedChanged: replan.restart()
    onOwnRateChanged: replan.restart()
    onPickedChanged: replan.restart()
    // новый перевод начинается с чистой формы: прежняя могла быть от другой сети
    function reset() {
        rows.clear()
        rows.append({ to: "", amount: "" })
        all = false
        asset = 0
        picked = []
        ownRate = ""
        coinsOpen = false
        naming = false
    }
    onStepChanged: {
        if (step === "preparing") reset()
        else if (step === "edit") replan.restart()
    }
    // своей цены у Solana нет: уровень берётся из настроек
    onAcctChanged: if (acct && speed > 2) speed = sending.speed || 0
    // форма начинает со скорости из настроек; дальше её меняют здесь
    readonly property var startSpeed: sending.speed
    onStartSpeedChanged: if (startSpeed !== undefined) speed = startSpeed

    component Caption: Text {
        topPadding: 16
        bottomPadding: 8
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }

    // монеты и комиссии ещё не пришли или не пришли вовсе
    Column {
        visible: form.step === "failed"
        anchors.centerIn: parent
        width: parent.width
        spacing: 12
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: form.step === "failed" ? (form.sending.error || "") : qsTr("Спрашиваем монеты и комиссии…")
            color: form.step === "failed" ? Theme.danger : Theme.muted
            font.pixelSize: Theme.fontLabel
        }
        Btn {
            visible: form.step === "failed" && form.bare.length === 0
            anchors.horizontalCenter: parent.horizontalCenter
            icon: "refresh-cw"
            text: qsTr("Повторить")
            onClicked: wallet.prepareSend(form.network.id, form.fromIndex)
        }
    }

    Flickable {
        // у замены перевода из истории полей нет: только ход подписи внизу
        visible: (form.step === "edit" || form.step === "busy" || form.preparing) && form.bare.length === 0
        // пока сеть отвечает, поля уже можно заполнять
        enabled: form.step === "edit" || form.preparing
        anchors.top: parent.top
        anchors.bottom: foot.top
        anchors.bottomMargin: 8
        width: parent.width
        contentHeight: fields.height + 16
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}

        Column {
            id: fields
            width: parent.width

            // в очереди сети ждёт прежний перевод: новый встанет за ним
            Rectangle {
                visible: form.sending.stuck === true
                width: parent.width
                height: stuckText.implicitHeight + stuckButtons.height + 34
                radius: Theme.radiusLarge
                color: Qt.alpha(Theme.warn, 0.12)
                border.color: Qt.alpha(Theme.warn, 0.35)
                Text {
                    id: stuckText
                    x: 14
                    y: 12
                    width: parent.width - 28
                    wrapMode: Text.Wrap
                    text: qsTr("Прежний перевод с этого адреса ещё ждёт в очереди сети. Его можно ускорить, заплатив больше, или отменить.")
                    color: Theme.text
                    font.pixelSize: Theme.fontLabel
                }
                Row {
                    id: stuckButtons
                    x: 14
                    anchors.top: stuckText.bottom
                    anchors.topMargin: 10
                    spacing: 8
                    Btn { implicitHeight: Theme.controlSmall; text: qsTr("Ускорить"); onClicked: wallet.replaceSend(false) }
                    Btn { implicitHeight: Theme.controlSmall; text: qsTr("Отменить перевод"); onClicked: wallet.replaceSend(true) }
                }
            }
            // у сетей со счетами перевод идёт с одного адреса: он виден и его можно сменить
            WalletFrom {
                visible: form.single
                width: parent.width
                network: form.network
                index: form.fromIndex
                onPicked: index => form.fromPicked(index)
            }
            Caption { visible: form.single && (form.sending.assets || []).length > 1; text: qsTr("Что отправить") }
            Flow {
                visible: form.single && (form.sending.assets || []).length > 1
                width: parent.width
                spacing: 8
                Repeater {
                    model: form.sending.assets || []
                    Rectangle {
                        id: assetChip
                        required property var modelData
                        required property int index
                        readonly property bool on: form.asset === index
                        width: assetText.implicitWidth + 24
                        height: 44
                        radius: Theme.radiusLarge
                        color: on ? Qt.alpha(Theme.accent, 0.16) : assetHover.hovered ? Theme.hover : Theme.surface
                        Behavior on color { ColorAnimation { duration: Theme.fast } }
                        border.color: on ? Theme.accent : Theme.border
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: modelData.symbol
                        HoverHandler { id: assetHover; cursorShape: Qt.PointingHandCursor }
                        TapHandler { onTapped: form.asset = assetChip.index }
                        Column {
                            id: assetText
                            anchors.centerIn: parent
                            spacing: 1
                            Text { text: assetChip.modelData.symbol; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium }
                            Text { text: assetChip.modelData.text; color: Theme.muted; font.pixelSize: Theme.fontSmall }
                        }
                    }
                }
            }

            Repeater {
                model: rows
                Column {
                    id: recipient
                    required property int index
                    required property string to
                    required property string amount
                    width: fields.width
                    Item {
                        width: parent.width
                        height: caption.height
                        Caption { id: caption; text: recipient.index === 0 ? qsTr("Кому") : qsTr("Ещё получатель") }
                        IconBtn {
                            visible: recipient.index > 0
                            anchors.right: parent.right
                            anchors.bottom: parent.bottom
                            anchors.bottomMargin: 2
                            size: 24
                            icon: "trash"
                            tip: qsTr("Убрать получателя")
                            onClicked: { rows.remove(recipient.index); replan.restart() }
                        }
                    }
                    Input {
                        width: parent.width
                        font.family: Theme.mono
                        font.pixelSize: Theme.fontLabel
                        placeholderText: qsTr("Адрес %1").arg(form.network.name || "")
                        text: recipient.to
                        onTextEdited: { rows.setProperty(recipient.index, "to", text.trim()); replan.restart() }
                    }
                    // перевод самому себе: не ошибка, но человек должен это видеть
                    Text {
                        readonly property var own: (form.network.addresses || []).find(a => a.address === recipient.to)
                        visible: own !== undefined
                        width: parent.width
                        topPadding: 6
                        wrapMode: Text.Wrap
                        text: own && own.label ? qsTr("Это ваш адрес в этом кошельке: %1").arg(own.label) : qsTr("Это ваш адрес в этом кошельке")
                        color: Theme.muted
                        font.pixelSize: Theme.fontSmall
                    }
                    // подмена адреса: адрес похож на знакомый началом и концом, но другой
                    Rectangle {
                        id: lookalike
                        readonly property var found: recipient.index === 0 ? form.sending.lookalike || null : null
                        visible: found !== null && recipient.to.length > 0
                        width: parent.width
                        height: visible ? lookalikeText.implicitHeight + 20 : 0
                        radius: Theme.radius
                        color: Qt.alpha(Theme.danger, 0.10)
                        border.color: Qt.alpha(Theme.danger, 0.45)
                        Column {
                            id: lookalikeText
                            x: 12
                            y: 10
                            width: parent.width - 24
                            spacing: 6
                            Text {
                                width: parent.width
                                wrapMode: Text.Wrap
                                textFormat: Text.PlainText
                                text: lookalike.found && lookalike.found.name
                                      ? qsTr("Адрес похож на «%1», но это другой адрес. Так подменяют получателя: сверьте адрес целиком, а не начало и конец.").arg(lookalike.found.name)
                                      : qsTr("Адрес похож на адрес из вашей истории, но это другой адрес. Так подменяют получателя: сверьте адрес целиком, а не начало и конец.")
                                color: Theme.danger
                                font.pixelSize: Theme.fontSmall
                                font.weight: Font.Medium
                            }
                            Text {
                                width: parent.width
                                wrapMode: Text.WrapAnywhere
                                textFormat: Text.PlainText
                                text: lookalike.found ? qsTr("Знакомый: %1").arg(lookalike.found.address) : ""
                                color: Theme.text
                                font.family: Theme.mono
                                font.pixelSize: Theme.fontSmall
                            }
                        }
                    }
                    Item { width: 1; height: lookalike.visible ? 6 : 0 }
                    // адресаты сети: нажатие подставляет адрес, набранный адрес можно запомнить
                    Flow {
                        id: contacts
                        readonly property var list: form.sending.contacts || []
                        readonly property string known: form.sending.known_contact || ""
                        // свой адрес адресатом не делаем
                        readonly property bool canSave: form.sending.can_save_contact === true
                                                        && !(form.network.addresses || []).some(a => a.address === recipient.to)
                        function save() {
                            if (contactName.text.trim().length === 0)
                                return
                            wallet.saveContact(contactName.text, recipient.to)
                            contactName.clear()
                            form.naming = false
                        }
                        visible: recipient.index === 0 && (list.length > 0 || canSave)
                        width: parent.width
                        topPadding: 8
                        spacing: 6
                        Repeater {
                            model: contacts.list
                            Rectangle {
                                id: contactChip
                                required property var modelData
                                readonly property bool on: modelData.address === recipient.to
                                width: Math.min(contactLabel.implicitWidth + 20, contacts.width)
                                height: Theme.controlSmall
                                radius: Theme.radius
                                color: on ? Qt.alpha(Theme.accent, 0.16) : contactHover.hovered ? Theme.hover : Theme.surface
                                Behavior on color { ColorAnimation { duration: Theme.fast } }
                                border.color: on ? Theme.accent : Theme.border
                                Accessible.role: Accessible.Button
                                Accessible.name: modelData.name
                                HoverHandler { id: contactHover; cursorShape: Qt.PointingHandCursor }
                                TapHandler { onTapped: { rows.setProperty(0, "to", contactChip.modelData.address); replan.restart() } }
                                Text {
                                    id: contactLabel
                                    anchors.centerIn: parent
                                    width: Math.min(implicitWidth, parent.width - 20)
                                    text: contactChip.modelData.name
                                    color: Theme.text
                                    font.pixelSize: Theme.fontLabel
                                    elide: Text.ElideRight
                                }
                            }
                        }
                        Btn {
                            visible: contacts.known.length > 0
                            implicitHeight: Theme.controlSmall
                            icon: "trash"
                            text: qsTr("Забыть")
                            onClicked: wallet.forgetContact(contacts.known, recipient.to)
                        }
                        Btn {
                            visible: contacts.canSave && !form.naming
                            implicitHeight: Theme.controlSmall
                            icon: "plus"
                            text: qsTr("Запомнить адресата")
                            onClicked: { form.naming = true; contactName.forceActiveFocus() }
                        }
                        Input {
                            id: contactName
                            visible: contacts.canSave && form.naming
                            width: 180
                            implicitHeight: Theme.controlSmall
                            placeholderText: qsTr("Имя адресата")
                            onAccepted: contacts.save()
                        }
                        Btn {
                            visible: contactName.visible
                            implicitHeight: Theme.controlSmall
                            text: qsTr("Сохранить")
                            onClicked: contacts.save()
                        }
                    }
                    Item { width: 1; height: 8 }
                    Row {
                        width: parent.width
                        spacing: 8
                        Input {
                            id: amountField
                            width: parent.width - (allChip.visible ? allChip.width + 8 : 0)
                            // «всё»: сумму считает кошелёк, поле не нужно
                            enabled: !(recipient.index === 0 && form.all)
                            opacity: enabled ? 1 : 0.5
                            rightPadding: suffix.implicitWidth + 22
                            placeholderText: recipient.index === 0 && form.all ? qsTr("всё, что есть") : qsTr("Сумма")
                            text: recipient.amount
                            onTextEdited: { rows.setProperty(recipient.index, "amount", text.trim()); replan.restart() }
                            Text {
                                id: suffix
                                anchors.right: parent.right
                                anchors.rightMargin: 11
                                anchors.verticalCenter: parent.verticalCenter
                                text: form.single ? ((form.sending.assets || [])[form.asset] || {}).symbol || "" : form.symbol
                                color: Theme.muted
                                font.pixelSize: Theme.fontLabel
                            }
                        }
                        Rectangle {
                            id: allChip
                            visible: recipient.index === 0
                            width: allText.implicitWidth + 24
                            height: amountField.height
                            radius: Theme.radius
                            color: form.all ? Qt.alpha(Theme.accent, 0.16) : allHover.hovered ? Theme.hover : Theme.surface
                            Behavior on color { ColorAnimation { duration: Theme.fast } }
                            border.color: form.all ? Theme.accent : Theme.border
                            Accessible.role: Accessible.CheckBox
                            Accessible.name: qsTr("Отправить всё")
                            HoverHandler { id: allHover; cursorShape: Qt.PointingHandCursor }
                            TapHandler { onTapped: form.all = !form.all }
                            Text { id: allText; anchors.centerIn: parent; text: qsTr("всё"); color: Theme.text; font.pixelSize: Theme.fontLabel }
                        }
                    }
                }
            }
            Item { width: 1; height: 10 }
            Btn {
                // у сетей со счетами в одном переводе один получатель
                visible: !form.single
                implicitHeight: Theme.controlSmall
                icon: "plus"
                text: qsTr("Ещё получатель")
                onClicked: rows.append({ to: "", amount: "" })
            }

            Item {
                // у TRON выбирать нечего: комиссию определяют ресурсы адреса
                visible: speeds.visible
                width: parent.width
                height: feeCaption.height
                Caption { id: feeCaption; text: form.acct ? qsTr("Приоритет") : qsTr("Комиссия сети") }
                Text {
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: 8
                    visible: !!form.sending.rates_at || form.preparing
                    text: form.preparing ? qsTr("спрашиваем комиссии…") : qsTr("на %1").arg(form.sending.rates_at || "")
                    color: Theme.faint
                    font.pixelSize: Theme.fontSmall
                }
            }
            Row {
                id: speeds
                visible: !form.acct || form.levels.length > 0
                width: parent.width
                spacing: 8
                Repeater {
                    id: options
                    model: form.acct ? [
                        { name: qsTr("Без доплаты"), wait: form.levels[0] || "" },
                        { name: qsTr("Выше"), wait: form.levels[1] || "" },
                        { name: qsTr("Высокий"), wait: form.levels[2] || "" }
                    ] : [
                        { name: qsTr("Не спеша"), wait: qsTr("за сутки") },
                        { name: qsTr("Обычно"), wait: qsTr("за час") },
                        { name: qsTr("Быстро"), wait: qsTr("в следующий блок") },
                        { name: qsTr("Своя"), wait: qsTr("цена байта") }
                    ]
                    Rectangle {
                        id: option
                        required property var modelData
                        required property int index
                        readonly property bool on: form.speed === index
                        width: (speeds.width - 8 * (options.count - 1)) / options.count
                        height: 56
                        radius: Theme.radiusLarge
                        color: on ? Qt.alpha(Theme.accent, 0.16) : optionHover.hovered ? Theme.hover : Theme.surface
                        Behavior on color { ColorAnimation { duration: Theme.fast } }
                        border.color: on ? Theme.accent : Theme.border
                        Accessible.role: Accessible.RadioButton
                        Accessible.name: modelData.name
                        HoverHandler { id: optionHover; cursorShape: Qt.PointingHandCursor }
                        TapHandler { onTapped: form.speed = option.index }
                        Column {
                            x: 10
                            width: parent.width - 20
                            anchors.verticalCenter: parent.verticalCenter
                            spacing: 2
                            Text { width: parent.width; text: option.modelData.name; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium; elide: Text.ElideRight }
                            Text {
                                width: parent.width
                                // цена байта в сатоши; у своей цены подпись вместо числа
                                text: form.acct ? option.modelData.wait
                                    : form.evm && option.index < 3 ? ((form.sending.gas_prices || [])[option.index] ? qsTr("%1 gwei").arg(form.sending.gas_prices[option.index]) : "…")
                                    : option.index < 3 && form.rates[option.index] !== undefined
                                      ? qsTr("%1 сат/байт").arg(Number(form.rates[option.index]).toFixed(1))
                                    : form.evm ? qsTr("цена газа") : option.modelData.wait
                                color: Theme.muted
                                font.pixelSize: Theme.fontSmall
                                elide: Text.ElideRight
                            }
                        }
                    }
                }
            }
            Item { visible: ownRateField.visible; width: 1; height: 8 }
            Input {
                id: ownRateField
                visible: form.speed === 3 && !form.acct
                width: parent.width
                placeholderText: form.evm ? qsTr("Цена газа, gwei") : qsTr("Цена байта, сат")
                text: form.ownRate
                onTextEdited: form.ownRate = text.trim()
            }

            // из каких монет собирать перевод: кошелёк выбирает сам, пока человек не отметил свои
            Item { width: 1; height: 16 }
            Rectangle {
                // монет-выходов у сетей со счетами нет: выбирать не из чего
                visible: !form.single
                width: parent.width
                height: 40
                radius: Theme.radiusLarge
                color: coinsHover.hovered ? Theme.hover : Theme.surface
                Behavior on color { ColorAnimation { duration: Theme.fast } }
                border.color: Theme.border
                Accessible.role: Accessible.Button
                Accessible.name: qsTr("Монеты")
                HoverHandler { id: coinsHover; cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: form.coinsOpen = !form.coinsOpen }
                Text {
                    x: 14
                    anchors.verticalCenter: parent.verticalCenter
                    text: form.picked.length > 0 ? qsTr("Монеты: выбрано %1").arg(form.picked.length)
                        : qsTr("Монеты: выбирает кошелёк, доступно %1").arg(form.sending.available || "")
                    color: Theme.text
                    font.pixelSize: Theme.fontLabel
                }
                Icon { anchors.right: parent.right; anchors.rightMargin: 12; anchors.verticalCenter: parent.verticalCenter; name: "chevron-right"; size: 14; rotation: form.coinsOpen ? 90 : 0 }
            }
            Repeater {
                model: form.coinsOpen ? (form.sending.coins || []) : []
                Rectangle {
                    id: coinRow
                    required property var modelData
                    readonly property bool on: form.picked.includes(modelData.id)
                    width: fields.width
                    height: 48
                    radius: Theme.radiusRow
                    color: coinHover.hovered ? Theme.hover : Theme.clear
                    Behavior on color { ColorAnimation { duration: Theme.fast } }
                    opacity: modelData.frozen ? 0.55 : 1
                    HoverHandler { id: coinHover; cursorShape: Qt.PointingHandCursor }
                    // замороженную монету в перевод не взять
                    TapHandler {
                        enabled: !coinRow.modelData.frozen
                        onTapped: form.picked = coinRow.on ? form.picked.filter(id => id !== coinRow.modelData.id) : form.picked.concat([coinRow.modelData.id])
                    }
                    Rectangle {
                        id: mark
                        x: 12
                        anchors.verticalCenter: parent.verticalCenter
                        width: 18
                        height: 18
                        radius: 5
                        color: coinRow.on ? Theme.accent : Theme.clear
                        border.color: coinRow.on ? Theme.accent : Theme.fieldBorder
                        Icon { visible: coinRow.on; anchors.centerIn: parent; name: "check"; size: 12; color: Theme.accentText }
                    }
                    Column {
                        anchors.left: mark.right
                        anchors.leftMargin: 12
                        anchors.right: coinSide.left
                        anchors.rightMargin: 8
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 2
                        Text { text: coinRow.modelData.text; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium }
                        Text {
                            width: parent.width
                            text: (coinRow.modelData.change ? qsTr("сдача") + "  ·  " : "") + (coinRow.modelData.address || coinRow.modelData.id)
                            color: Theme.muted
                            font.family: Theme.mono
                            font.pixelSize: Theme.fontSmall
                            elide: Text.ElideMiddle
                        }
                    }
                    IconBtn {
                        id: coinSide
                        anchors.right: parent.right
                        anchors.rightMargin: 6
                        anchors.verticalCenter: parent.verticalCenter
                        icon: "lock"
                        ink: coinRow.modelData.frozen ? Theme.warn : Theme.faint
                        tip: coinRow.modelData.frozen ? qsTr("Разморозить: монету снова можно тратить") : qsTr("Заморозить: монета не будет тратиться")
                        onClicked: { form.picked = form.picked.filter(id => id !== coinRow.modelData.id); wallet.toggleFrozen(coinRow.modelData.id) }
                    }
                }
            }

            // во что выльется перевод
            Item { width: 1; height: 16 }
            Rectangle {
                // итог раскрывается, когда расчёт готов
                width: parent.width
                height: form.planned ? summary.height + 24 : 0
                opacity: form.planned ? 1 : 0
                clip: true
                Behavior on height { enabled: Theme.motion; NumberAnimation { duration: Theme.reveal; easing.type: Easing.OutCubic } }
                Behavior on opacity { NumberAnimation { duration: Theme.reveal } }
                radius: Theme.radiusLarge
                color: Theme.surface
                border.color: Theme.border
                Column {
                    id: summary
                    x: 14
                    y: 12
                    width: parent.width - 28
                    spacing: 8
                    Repeater {
                        model: [
                            { name: form.single ? qsTr("Получит адресат") : qsTr("Получателям"), value: form.plan.sent || "" },
                            { name: qsTr("Комиссия"), value: form.plan.fee || "" },
                            { name: qsTr("Спишется"), value: form.plan.total || "" },
                            { name: qsTr("Сдача вернётся"), value: form.plan.change || "" }
                        ].filter(line => line.value.length > 0)
                        Item {
                            required property var modelData
                            width: summary.width
                            height: 18
                            Text { text: modelData.name; color: Theme.muted; font.pixelSize: Theme.fontLabel }
                            Text { anchors.right: parent.right; text: modelData.value; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium }
                        }
                    }
                    Text {
                        visible: (form.plan.note || "").length > 0
                        width: parent.width
                        wrapMode: Text.Wrap
                        text: form.plan.note || ""
                        color: Theme.muted
                        font.pixelSize: Theme.fontSmall
                    }
                    Text {
                        visible: form.plan.fee_heavy === true
                        width: parent.width
                        wrapMode: Text.Wrap
                        text: qsTr("Комиссия больше 5% суммы перевода. Проверьте скорость и сумму, прежде чем отправлять.")
                        color: Theme.warn
                        font.pixelSize: Theme.fontSmall
                    }
                    Text {
                        visible: (form.plan.linked || 0) > 1
                        width: parent.width
                        wrapMode: Text.Wrap
                        text: qsTr("Перевод тратит монеты с %1 адресов: блокчейн навсегда свяжет их между собой.").arg(form.plan.linked || 0)
                        color: Theme.warn
                        font.pixelSize: Theme.fontSmall
                    }
                }
            }
            Text {
                // пока поля пустые, ошибки нет: человек ещё не начал
                visible: !form.planned && (form.sending.planError || "").length > 0 && rows.get(0).to.length > 0
                         && (rows.get(0).amount.length > 0 || form.all)
                width: parent.width
                wrapMode: Text.Wrap
                text: form.sending.planError || ""
                color: Theme.danger
                font.pixelSize: Theme.fontLabel
            }
        }
    }

    // подтверждение траты: Keywarden просит PIN или мастер-пароль
    Column {
        visible: form.step === "auth"
        width: parent.width
        Caption { text: qsTr("Подтверждение") }
        Text {
            width: parent.width
            wrapMode: Text.Wrap
            bottomPadding: 12
            text: form.sending.pin ? qsTr("Keywarden просит PIN, чтобы подписать перевод.") : qsTr("Keywarden просит мастер-пароль, чтобы подписать перевод.")
            color: Theme.muted
            font.pixelSize: Theme.fontLabel
        }
        Input {
            id: secret
            width: parent.width
            echoMode: TextInput.Password
            placeholderText: form.sending.pin ? qsTr("PIN") : qsTr("Мастер-пароль")
            onVisibleChanged: if (visible) forceActiveFocus()
            onAccepted: confirm.clicked()
        }
    }

    // перевод наблюдаемого кошелька: PSBT уходит на подпись в аппаратный кошелёк или Sparrow
    Column {
        id: exportStep
        visible: form.step === "export"
        width: parent.width
        spacing: 10
        readonly property string psbt: form.sending.export || ""
        property int qrSize: 0
        property string qrCells
        onPsbtChanged: {
            qrSize = 0
            qrCells = ""
            signed.clear()
            if (psbt.length > 0 && form.sending.qr === true)
                wallet.requestQr(psbt)
        }
        Connections {
            target: wallet
            function onQrReady(text, size, cells) {
                if (text !== exportStep.psbt)
                    return
                exportStep.qrSize = size
                exportStep.qrCells = cells
            }
        }
        Caption { text: qsTr("Подпись в другом кошельке") }
        Text {
            width: parent.width
            wrapMode: Text.Wrap
            text: qsTr("Этот кошелёк только наблюдает. Подпишите перевод в аппаратном кошельке, Sparrow или Electrum: передайте им PSBT файлом, QR-кодом или текстом. Получателя и сумму сверьте на экране того кошелька.")
            color: Theme.muted
            font.pixelSize: Theme.fontLabel
        }
        QrView {
            visible: exportStep.qrSize > 0
            anchors.horizontalCenter: parent.horizontalCenter
            width: Math.min(280, parent.width)
            radius: 16
            size: exportStep.qrSize
            cells: exportStep.qrCells
        }
        Text {
            visible: form.sending.qr !== true
            width: parent.width
            wrapMode: Text.Wrap
            text: qsTr("PSBT слишком большой для QR-кода: передайте его файлом или текстом.")
            color: Theme.muted
            font.pixelSize: Theme.fontSmall
        }
        Flow {
            width: parent.width
            spacing: 8
            Btn { icon: "copy"; text: qsTr("Копировать PSBT"); onClicked: vault.copyText(exportStep.psbt, false) }
            Btn { icon: "download"; text: qsTr("Сохранить файл…"); onClicked: savePsbt.pick() }
        }
        Item { width: 1; height: 6 }
        Caption { text: qsTr("Подписанный перевод") }
        Input {
            id: signed
            width: parent.width
            font.family: Theme.mono
            font.pixelSize: Theme.fontSmall
            placeholderText: qsTr("PSBT с подписью или транзакция в hex")
        }
        Btn { icon: "folder"; text: qsTr("Загрузить файл…"); onClicked: loadSigned.pick() }
        FilePicker {
            id: savePsbt
            title: qsTr("Сохранить PSBT")
            fileMode: FileDialog.SaveFile
            defaultSuffix: "psbt"
            nameFilters: [qsTr("PSBT (*.psbt)")]
            onAccepted: wallet.savePsbt(selectedFile)
        }
        FilePicker {
            id: loadSigned
            title: qsTr("Подписанный перевод")
            nameFilters: [qsTr("PSBT или транзакция (*.psbt *.txn *.txt)"), qsTr("Все файлы (*)")]
            onAccepted: {
                const text = wallet.readSigned(selectedFile)
                if (text.length > 0)
                    signed.text = text
            }
        }
    }

    // отправлено
    Column {
        visible: form.step === "done"
        anchors.centerIn: parent
        width: parent.width
        spacing: 12
        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 56
            height: 56
            radius: 28
            color: Theme.goodSurface
            // галочка появляется с проскоком: перевод ушёл
            scale: form.step === "done" ? 1 : 0.5
            Behavior on scale { enabled: Theme.motion; NumberAnimation { duration: 460; easing.type: Easing.OutBack; easing.overshoot: 1.8 } }
            Icon { anchors.centerIn: parent; name: "check"; size: 24; color: Theme.good }
        }
        Text { anchors.horizontalCenter: parent.horizontalCenter; text: form.bare === "stake" ? qsTr("Операция отправлена") : form.bare === "swap" ? qsTr("Обмен отправлен") : form.bare === "revoke" ? qsTr("Отзыв отправлен") : qsTr("Перевод отправлен"); color: Theme.text; font.pixelSize: Theme.fontTitle; font.weight: Font.DemiBold }
        Rectangle {
            width: parent.width
            height: txid.implicitHeight + 28
            radius: Theme.radiusLarge
            color: txHover.hovered ? Theme.hover : Theme.surface
            Behavior on color { ColorAnimation { duration: Theme.fast } }
            border.color: Theme.border
            Accessible.role: Accessible.Button
            Accessible.name: qsTr("Копировать номер транзакции")
            HoverHandler { id: txHover; cursorShape: Qt.PointingHandCursor }
            TapHandler { onTapped: vault.copyText(form.sending.txid || "", false) }
            Text {
                id: txid
                x: 14
                y: 14
                width: parent.width - 28
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WrapAnywhere
                text: form.sending.txid || ""
                color: Theme.text
                font.family: Theme.mono
                font.pixelSize: Theme.fontSmall
            }
        }
        Btn {
            // после перевода форму можно открыть заново, не уходя с экрана
            visible: form.bare.length === 0
            anchors.horizontalCenter: parent.horizontalCenter
            icon: "plus"
            text: qsTr("Новый перевод")
            onClicked: wallet.prepareSend(form.network.id, form.fromIndex)
        }
    }

    Text {
        visible: form.step === "busy" && form.bare.length > 0
        anchors.centerIn: parent
        width: parent.width
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
        text: form.bare === "swap" ? qsTr("Обмен покажет и подпишет Keywarden: сверьте в его окне, что отдаёте, что получите и куда.")
            : form.bare === "stake" ? qsTr("Операцию покажет и подпишет Keywarden: сверьте её в его окне.")
            : form.bare === "revoke" ? qsTr("Отзыв покажет и подпишет Keywarden: сверьте в его окне токен и контракт.")
            : form.bare === "child" ? qsTr("Ускорение забирает пришедшие монеты на тот же адрес и доплачивает комиссию за оба перевода.")
            : qsTr("Замена тратит те же монеты, что и прежний перевод, и платит комиссию следующего блока.")
        color: Theme.muted
        font.pixelSize: Theme.fontLabel
    }

    Column {
        id: foot
        visible: form.step !== "failed" && form.step !== ""
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 20
        width: parent.width
        spacing: 10
        Text {
            visible: (form.sending.error || "").length > 0
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: form.sending.error || ""
            color: Theme.danger
            font.pixelSize: Theme.fontLabel
        }
        WideButton {
            id: confirm
            width: parent.width
            enabled: form.step === "done" || form.step === "auth" ? true
                : form.step === "export" ? signed.text.trim().length > 0
                : form.step === "edit" && form.planned
            opacity: enabled ? 1 : 0.5
            text: form.step === "done" ? qsTr("Готово")
                : form.step === "auth" ? qsTr("Подтвердить")
                : form.step === "export" ? qsTr("Отправить подписанный")
                : form.step === "busy" ? (form.sending.stage || qsTr("Собираю перевод"))
                : form.preparing ? qsTr("Спрашиваем сеть…")
                : qsTr("Продолжить")
            onClicked: {
                if (form.step === "done") {
                    form.closed()
                } else if (form.step === "auth") {
                    if (secret.text.length > 0) {
                        wallet.authSend(secret.text)
                        // введённое в поле не остаётся: служба своё уже получила
                        secret.clear()
                    }
                } else if (form.step === "export") {
                    wallet.submitSigned(signed.text)
                } else if (form.step === "edit" && form.planned) {
                    wallet.submitSend(form.draft())
                }
            }
        }
        Text {
            visible: form.step === "edit" || form.step === "busy" || form.preparing
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: form.network.watch === true ? qsTr("Дальше Keywarden соберёт PSBT для подписи в другом кошельке.")
                : qsTr("Дальше Keywarden покажет адрес и сумму в своём окне и попросит подтвердить подпись.")
            color: Theme.faint
            font.pixelSize: Theme.fontSmall
        }
    }
}
