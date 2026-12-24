import QtQuick
import QtQuick.Controls

// Обмен: внутри сети через её контракт обмена или в другую сеть. Форма видна сразу, остаток
// и оценка подгружаются в неё же. Что отдаётся, что придёт и куда, Keywarden ещё раз покажет
// в своём окне перед подписью.
Item {
    id: form

    property var network: ({})
    property int fromIndex: 0
    // человек выбрал другой адрес отправителя
    signal fromPicked(int index)

    readonly property var swapping: wallet.swapping
    readonly property bool ready: swapping.state === "ready"
    // адрес, остаток и монеты отправителя ещё спрашиваются у сети
    readonly property bool preparing: swapping.preparing === true
    readonly property bool many: network.many === true
    readonly property var gives: swapping.give || []
    readonly property var heres: swapping.here || []
    readonly property var theres: swapping.there || []
    readonly property var own: swapping.own || []
    readonly property var quote: swapping.quote || ({})
    readonly property bool quoted: quote.get !== undefined
    readonly property bool asking: swapping.asking === true

    // что отдаём: 0 монета сети, дальше токены
    property int give: 0
    // что получаем: токен или монету этой сети (номер) либо монету другой сети (её id)
    property int here: 1
    property string there
    readonly property bool cross: there.length > 0
    property bool destOther: false
    property int destOwn: 0
    property int destMore: 0
    property int slip: 1
    // провайдер, выбранный человеком; пусто: лучший по курсу
    property string provider

    readonly property string giveSymbol: gives[give] || network.symbol || ""
    readonly property var target: theres.find(item => item.id === there) || ({})
    readonly property string getSymbol: cross ? (target.symbol || "") : (heres[here] || "")
    // сумма и название получаемого приходят одной строкой: «12.5 LTC»
    readonly property string getAmount: quoted ? String(quote.get).split(" ")[0] : ""

    function brandOf(id) { return wallet.networks.find(net => net.id === id) || ({}) }

    function open() {
        give = 0
        here = 1
        there = ""
        destOther = false
        destOwn = 0
        destMore = 0
        amount.clear()
        dest.clear()
        wallet.openSwap(network.id, fromIndex)
        amount.forceActiveFocus()
        riseGive.play()
        riseGet.play()
        riseDest.play()
    }
    function request() {
        const asked = { give: give, amount: amount.text.trim(), dest_other: destOther, dest: dest.text.trim(),
                        dest_own: destOwn, dest_more: destMore, slip: slip, provider: provider }
        if (cross)
            asked.there = there
        else
            asked.here = here
        return asked
    }
    // у сетей со счетами оценке нужен адрес отправителя: ждём, пока он придёт
    readonly property bool canAsk: ready && (many || !preparing)
    // оценка для прежней формы не годится: новую спрашиваем, когда правки утихнут
    function touch() { if (canAsk) ask.restart() }
    Timer { id: ask; interval: 700; onTriggered: if (form.canAsk) wallet.quoteSwap(form.request()) }
    // курс уходит, а адрес хранилища у обмена между сетями меняется: оценку на экране держим свежей
    Timer {
        interval: 60000
        repeat: true
        running: form.visible && form.quoted && !form.asking
        onTriggered: wallet.quoteSwap(form.request())
    }
    onGiveChanged: {
        // менять актив на самого себя незачем
        if (!cross && here === give)
            here = give === 0 ? 1 : 0
        provider = ""
        touch()
    }
    // у другой пары свои маршруты: прежний выбор провайдера к ней не относится
    onHereChanged: { provider = ""; touch() }
    // между сетями курс успевает уйти дальше: допуск шире
    onThereChanged: { destOwn = 0; destMore = 0; slip = cross ? 2 : 1; provider = ""; touch() }
    onDestOtherChanged: touch()
    onDestOwnChanged: touch()
    onDestMoreChanged: touch()
    onSlipChanged: touch()
    // остаток пришёл: оценка узнаёт, хватает ли на обмен
    onPreparingChanged: if (!preparing) touch()
    onReadyChanged: {
        if (!ready)
            return
        // производные свойства к этому моменту ещё не пересчитаны: читаем сам ответ службы
        const here = wallet.swapping.here || [], other = wallet.swapping.there || []
        // у сети без своего обмена получить можно только монету другой сети
        if (here.length === 0 && other.length > 0)
            there = other[0].id
        slip = wallet.swapping.slip !== undefined ? wallet.swapping.slip : 1
        touch()
    }

    component Caption: Text {
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }
    // карточка шага: отдаёте, получаете, маршрут
    component Box: Rectangle {
        default property alias content: inner.data
        width: parent.width
        height: inner.height + 2 * Theme.inset
        radius: Theme.radiusLarge
        color: Theme.surface
        border.color: Theme.border
        Column { id: inner; x: Theme.inset; y: Theme.inset; width: parent.width - 2 * Theme.inset; spacing: 10 }
    }
    component Chip: Rectangle {
        id: chip
        property string label
        property bool on: false
        property bool mono: false
        // сеть, значок которой показать перед названием
        property string coin
        property var brand: ({})
        signal picked()
        width: chipRow.implicitWidth + 22
        height: Theme.control
        radius: Theme.radius
        color: on ? Qt.alpha(Theme.accent, 0.32) : chipHover.hovered ? Theme.buttonHover : Theme.button
        border.width: on ? 1 : 0
        border.color: Qt.alpha(Theme.accent, 0.9)
        Accessible.role: Accessible.RadioButton
        Accessible.name: label
        Behavior on color { ColorAnimation { duration: Theme.fast } }
        HoverHandler { id: chipHover; cursorShape: Qt.PointingHandCursor }
        TapHandler { id: chipTap; onTapped: chip.picked() }
        scale: chipTap.pressed ? 0.96 : 1
        Behavior on scale { NumberAnimation { duration: Theme.fast } }
        Row {
            id: chipRow
            anchors.centerIn: parent
            spacing: 6
            EntryTile {
                visible: chip.coin.length > 0
                anchors.verticalCenter: parent.verticalCenter
                round: true
                size: 16
                kind: "login"
                letter: chip.label[0] || "?"
                tint: vault.entries.tintOf(chip.label)
                brand: chip.brand.brand || ""
                brandInk: chip.brand.brandInk || "white"
            }
            Text {
                anchors.verticalCenter: parent.verticalCenter
                text: chip.label
                color: Theme.text
                font.family: chip.mono ? Theme.mono : Qt.application.font.family
                font.pixelSize: Theme.fontLabel
                font.weight: Font.Medium
            }
        }
    }
    // место под значение, которое ещё в пути: мягко мерцает
    component Shimmer: Rectangle {
        id: shimmer
        radius: Math.min(6, height / 2)
        color: Qt.alpha(Theme.text, 0.1)
        SequentialAnimation on opacity {
            running: shimmer.visible && Theme.motion
            loops: Animation.Infinite
            NumberAnimation { from: 0.35; to: 1; duration: 620; easing.type: Easing.InOutSine }
            NumberAnimation { from: 1; to: 0.35; duration: 620; easing.type: Easing.InOutSine }
        }
    }
    component Fact: Column {
        id: fact
        property string name
        property string value
        property bool pending: false
        width: (parent.width - 12) / 2
        spacing: 3
        Caption { text: fact.name }
        Item {
            width: parent.width
            height: factValue.implicitHeight
            Text {
                id: factValue
                width: parent.width
                elide: Text.ElideRight
                opacity: fact.pending ? 0 : 1
                text: fact.value.length > 0 ? fact.value : "—"
                color: Theme.text
                font.pixelSize: Theme.fontLabel
                font.weight: Font.Medium
                Behavior on opacity { NumberAnimation { duration: Theme.smooth } }
            }
            Shimmer { visible: fact.pending; width: Math.min(parent.width - 24, 132); height: 12; anchors.verticalCenter: parent.verticalCenter }
        }
    }

    // обмена в этой сети нет или он не для Testnet: больше показать нечего
    Text {
        visible: form.swapping.state === "failed"
        anchors.centerIn: parent
        width: parent.width
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
        text: form.swapping.error || ""
        color: Theme.danger
        font.pixelSize: Theme.fontLabel
    }

    Flickable {
        visible: form.swapping.state !== "failed"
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
            spacing: 0

            // у сетей с обходом адресов обмен берёт монеты со всего кошелька
            WalletFrom {
                visible: !form.many
                width: parent.width
                network: form.network
                index: form.fromIndex
                onPicked: index => form.fromPicked(index)
            }
            Item { width: 1; height: form.many ? 12 : 10 }

            // что отдаём
            Rise { id: riseGive; target: giveBox; order: 0 }
            Rise { id: riseGet; target: getBox; order: 1 }
            Rise { id: riseDest; target: destBlock; order: 2 }
            Box {
                id: giveBox
                Item {
                    width: parent.width
                    height: giveCaption.height
                    Caption { id: giveCaption; text: qsTr("Отдаёте") }
                    Caption {
                        anchors.right: parent.right
                        visible: !form.preparing && (form.quote.have || "").length > 0
                        text: form.many ? qsTr("в кошельке %1").arg(form.quote.have || "") : qsTr("на адресе %1").arg(form.quote.have || "")
                    }
                    Row {
                        anchors.right: parent.right
                        visible: form.preparing
                        spacing: 6
                        Shimmer { anchors.verticalCenter: parent.verticalCenter; width: 8; height: 8 }
                        Caption { text: qsTr("спрашиваем остаток") }
                    }
                }
                Item {
                    width: parent.width
                    height: amount.height
                    TextField {
                        id: amount
                        anchors.left: parent.left
                        anchors.right: giveName.left
                        anchors.rightMargin: 10
                        padding: 0
                        placeholderText: "0"
                        placeholderTextColor: Theme.faint
                        color: Theme.text
                        selectionColor: Theme.accent
                        selectedTextColor: Theme.accentText
                        font.pixelSize: Theme.fontDisplay
                        font.weight: Font.DemiBold
                        background: Item {}
                        Accessible.name: qsTr("Сумма")
                        onTextEdited: form.touch()
                        onAccepted: if (form.canAsk) wallet.quoteSwap(form.request())
                    }
                    Text {
                        id: giveName
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        text: form.giveSymbol
                        color: Theme.muted
                        font.pixelSize: Theme.fontTitle
                        font.weight: Font.Medium
                    }
                }
                Flow {
                    visible: form.gives.length > 1
                    width: parent.width
                    spacing: 6
                    Repeater {
                        model: form.gives
                        Chip {
                            required property string modelData
                            required property int index
                            label: modelData
                            on: form.give === index
                            onPicked: form.give = index
                        }
                    }
                }
            }

            // стрелка между «отдаёте» и «получаете»
            Item {
                width: parent.width
                height: 10
                z: 1
                Rectangle {
                    anchors.centerIn: parent
                    width: 30
                    height: 30
                    radius: 15
                    color: Theme.window
                    border.color: Theme.border
                    Icon { anchors.centerIn: parent; name: "arrow-up-down"; size: 14; color: Theme.muted }
                }
            }

            // что получаем
            Box {
                id: getBox
                Caption { text: qsTr("Получаете") }
                Item {
                    width: parent.width
                    height: getValue.implicitHeight
                    Text {
                        id: getValue
                        anchors.left: parent.left
                        anchors.right: getName.left
                        anchors.rightMargin: 10
                        elide: Text.ElideRight
                        // новая сумма проявляется, а не перескакивает
                        property string shown: form.getAmount
                        // пока оценка в пути, на месте суммы заглушка: ноль под ней не просвечивает
                        visible: !(form.asking && !form.quoted)
                        text: shown.length > 0 ? shown : "0"
                        color: form.quoted ? Theme.text : Theme.faint
                        font.pixelSize: Theme.fontDisplay
                        font.weight: Font.DemiBold
                        Behavior on shown {
                            enabled: Theme.motion
                            SequentialAnimation {
                                NumberAnimation { target: getValue; property: "opacity"; to: 0; duration: 90 }
                                PropertyAction {}
                                NumberAnimation { target: getValue; property: "opacity"; to: 1; duration: Theme.smooth }
                            }
                        }
                    }
                    Shimmer { visible: form.asking && !form.quoted; width: 168; height: 22; anchors.verticalCenter: parent.verticalCenter }
                    Text {
                        id: getName
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        text: form.getSymbol
                        color: Theme.muted
                        font.pixelSize: Theme.fontTitle
                        font.weight: Font.Medium
                    }
                }
                Caption { visible: form.heres.length > 0; text: qsTr("В этой сети") }
                Flow {
                    visible: form.heres.length > 0
                    width: parent.width
                    spacing: 6
                    Repeater {
                        model: form.heres
                        Chip {
                            required property string modelData
                            required property int index
                            visible: index !== form.give
                            label: modelData
                            on: !form.cross && form.here === index
                            onPicked: { form.there = ""; form.here = index }
                        }
                    }
                }
                Caption { visible: form.theres.length > 0; text: qsTr("В другой сети") }
                Flow {
                    visible: form.theres.length > 0
                    width: parent.width
                    spacing: 6
                    Repeater {
                        model: form.theres
                        Chip {
                            required property var modelData
                            label: modelData.symbol
                            coin: modelData.id
                            brand: form.brandOf(modelData.id)
                            on: form.there === modelData.id
                            onPicked: form.there = modelData.id
                        }
                    }
                }
                // форма ещё не знает, что на что меняется: место под выбор занято заранее
                Row {
                    visible: !form.ready
                    spacing: 6
                    Repeater { model: 4; Shimmer { width: 58; height: Theme.control } }
                }
            }

            // маршрут: через кого идёт обмен и во что он обойдётся. Раскрывается с первой оценкой
            Item {
                id: route
                readonly property bool shown: form.quoted || form.asking
                width: parent.width
                height: shown ? routeBox.height + 10 : 0
                opacity: shown ? 1 : 0
                clip: true
                Behavior on height { NumberAnimation { duration: Theme.reveal; easing.type: Easing.OutCubic } }
                Behavior on opacity { NumberAnimation { duration: Theme.reveal } }
                Box {
                    id: routeBox
                    y: 10
                    Item {
                        width: parent.width
                        height: 32
                        // от отдаваемого к получаемому, посередине провайдер
                        Rectangle { anchors.verticalCenter: parent.verticalCenter; x: 20; width: parent.width - 40; height: 1; color: Theme.border }
                        Rectangle {
                            anchors.verticalCenter: parent.verticalCenter
                            width: fromText.implicitWidth + 22
                            height: 26
                            radius: 13
                            color: Theme.window
                            border.color: Theme.border
                            Text { id: fromText; anchors.centerIn: parent; text: form.giveSymbol; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium }
                        }
                        Rectangle {
                            anchors.centerIn: parent
                            width: providerRow.implicitWidth + 24
                            height: 28
                            radius: 14
                            color: Theme.window
                            border.color: Qt.alpha(Theme.accent, 0.6)
                            Row {
                                id: providerRow
                                anchors.centerIn: parent
                                spacing: 7
                                Rectangle { anchors.verticalCenter: parent.verticalCenter; width: 7; height: 7; radius: 4; color: Theme.accent }
                                Text {
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: form.quote.provider || qsTr("Ищем маршрут")
                                    color: Theme.text
                                    font.pixelSize: Theme.fontLabel
                                    font.weight: Font.DemiBold
                                }
                                Text {
                                    visible: (form.quote.scope || "").length > 0
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: form.quote.scope || ""
                                    color: Theme.muted
                                    font.pixelSize: Theme.fontSmall
                                }
                            }
                        }
                        Rectangle {
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            width: toText.implicitWidth + 22
                            height: 26
                            radius: 13
                            color: Theme.window
                            border.color: Theme.border
                            Text { id: toText; anchors.centerIn: parent; text: form.getSymbol; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium }
                        }
                    }
                    // маршрутов несколько: виден каждый с его суммой, лучший выбран сам
                    Caption { visible: (form.quote.providers || []).length > 1; text: qsTr("Маршруты") }
                    Flow {
                        visible: (form.quote.providers || []).length > 1
                        width: parent.width
                        spacing: 6
                        Repeater {
                            model: form.quote.providers || []
                            Chip {
                                required property var modelData
                                label: modelData.name + "   " + modelData.get + (modelData.best ? "   " + qsTr("лучший курс") : "")
                                on: form.quote.provider === modelData.name
                                onPicked: {
                                    form.provider = modelData.name
                                    wallet.quoteSwap(form.request())
                                }
                            }
                        }
                    }
                    Flow {
                        width: parent.width
                        spacing: 12
                        Fact { name: qsTr("Курс"); value: form.quote.rate || ""; pending: !form.quoted }
                        Fact { name: qsTr("Не меньше"); value: form.quote.floor || ""; pending: !form.quoted }
                        Fact { name: qsTr("Комиссия обмена"); value: form.quote.fee || ""; pending: !form.quoted }
                        Fact { name: qsTr("Время"); value: form.quote.time || ""; pending: !form.quoted }
                        Fact {
                            visible: !!form.quote.market
                            name: qsTr("По рынку")
                            value: form.quote.market ? qsTr("%1 за %2").arg(form.quote.market.got).arg(form.quote.market.given) : ""
                            pending: !form.quoted
                        }
                    }
                    // курс заметно хуже рыночного: пул с малым запасом, плохой маршрут или подмена
                    Text {
                        visible: form.quoted && !!form.quote.market && form.quote.market.warn === true
                        width: parent.width
                        wrapMode: Text.Wrap
                        text: qsTr("Вы получите на %1 меньше рыночной цены вместе с комиссиями. Проверьте сумму, другой маршрут или обменяйте меньше.").arg(form.quote.market ? form.quote.market.loss : "")
                        color: Theme.danger
                        font.pixelSize: Theme.fontSmall
                        font.weight: Font.Medium
                    }
                    // обмен между сетями виден всем: адреса отправки и получения связаны навсегда
                    Text {
                        visible: form.cross && form.quoted
                        width: parent.width
                        wrapMode: Text.Wrap
                        text: qsTr("Обмен между сетями публичен: адрес отправки и адрес получения будут связаны в открытых записях.")
                        color: Theme.muted
                        font.pixelSize: Theme.fontSmall
                    }
                    Text {
                        visible: form.quote.approve === true
                        width: parent.width
                        wrapMode: Text.Wrap
                        text: qsTr("Сначала разрешение: контракт обмена сможет потратить не больше %1 %2. Это отдельная транзакция с комиссией сети. Когда она попадёт в блок, спросите курс заново и обменяйте.")
                            .arg(amount.text.trim()).arg(form.giveSymbol)
                        color: Theme.warn
                        font.pixelSize: Theme.fontSmall
                    }
                }
            }
            Text {
                visible: !form.quoted && !form.asking && (form.swapping.quoteError || form.swapping.prepareError || "").length > 0
                width: parent.width
                topPadding: 10
                wrapMode: Text.Wrap
                text: form.swapping.quoteError || form.swapping.prepareError || ""
                color: Theme.danger
                font.pixelSize: Theme.fontLabel
            }

            // куда придёт результат
            Item { width: 1; height: 16 }
            Column {
            id: destBlock
            width: parent.width
            Caption { bottomPadding: 8; text: qsTr("Куда") }
            Row {
                width: parent.width
                spacing: 6
                Chip { width: (parent.width - 6) / 2; label: qsTr("Свой адрес"); on: !form.destOther; onPicked: form.destOther = false }
                Chip { width: (parent.width - 6) / 2; label: qsTr("Другой адрес"); on: form.destOther; onPicked: form.destOther = true }
            }
            Item { width: 1; height: 8 }
            Input {
                id: dest
                visible: form.destOther
                width: parent.width
                font.family: Theme.mono
                font.pixelSize: Theme.fontLabel
                placeholderText: qsTr("Адрес получателя")
                onTextEdited: form.touch()
            }
            Text {
                visible: form.destOther
                width: parent.width
                topPadding: 6
                wrapMode: Text.Wrap
                text: qsTr("Монеты уйдут на этот адрес и вернуть их будет нельзя. Keywarden покажет его перед подписью.")
                color: Theme.warn
                font.pixelSize: Theme.fontSmall
            }
            Text {
                visible: !form.destOther && form.own.length === 0 && !form.asking && !form.preparing
                width: parent.width
                wrapMode: Text.Wrap
                text: qsTr("Адрес ещё не известен: откройте эту сеть и дождитесь баланса.")
                color: Theme.muted
                font.pixelSize: Theme.fontLabel
            }
            Flow {
                visible: !form.destOther && form.own.length > 0
                width: parent.width
                spacing: 6
                Repeater {
                    model: form.own
                    Chip {
                        required property string modelData
                        required property int index
                        mono: true
                        label: modelData.length > 18 ? modelData.slice(0, 8) + "…" + modelData.slice(-6) : modelData
                        on: form.destOwn === index
                        onPicked: form.destOwn = index
                    }
                }
                Btn {
                    // у обмена внутри сети результат приходит на адрес отправителя
                    visible: form.cross && form.own.length < 8
                    icon: "plus"
                    text: qsTr("Ещё адрес")
                    onClicked: {
                        wallet.moreSwap(form.there)
                        form.destMore = Math.min(form.destMore + 1, 7)
                        form.destOwn = form.own.length
                        again.restart()
                    }
                }
            }
            // новый адрес сети со счётом появляется после её опроса
            Timer { id: again; interval: 4000; onTriggered: form.touch() }

            Item { width: 1; height: 16 }
            Caption { bottomPadding: 8; text: qsTr("Допуск курса") }
            Row {
                width: parent.width
                spacing: 6
                Repeater {
                    model: form.swapping.slips || []
                    Chip {
                        required property string modelData
                        required property int index
                        width: (parent.width - 12) / 3
                        label: modelData
                        on: form.slip === index
                        onPicked: form.slip = index
                    }
                }
            }
            }
        }
    }

    Column {
        id: foot
        visible: form.swapping.state !== "failed"
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 20
        width: parent.width
        spacing: 10
        WideButton {
            width: parent.width
            readonly property bool go: form.quoted && form.quote.short !== true && form.quote.expired !== true && !form.asking
            enabled: form.network.watch !== true && form.canAsk && !form.asking && amount.text.trim().length > 0 && form.quote.short !== true
            opacity: enabled ? 1 : 0.5
            Behavior on opacity { NumberAnimation { duration: Theme.fast } }
            text: form.asking ? qsTr("Узнаю курс")
                : form.quote.short === true ? qsTr("Не хватает %1").arg(form.giveSymbol)
                : go ? (form.quote.approve === true ? qsTr("Разрешить") : qsTr("Обменять"))
                : qsTr("Узнать курс")
            onClicked: go ? wallet.goSwap() : wallet.quoteSwap(form.request())
        }
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: form.cross ? qsTr("Адрес хранилища сообщает сервер обмена. Начните с небольшой суммы.")
                             : qsTr("Курс даёт сам контракт обмена. Начните с небольшой суммы.")
            color: Theme.faint
            font.pixelSize: Theme.fontSmall
        }
    }
}
