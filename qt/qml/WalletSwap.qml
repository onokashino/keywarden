import QtQuick
import QtQuick.Controls

// Обмен: внутри сети через её контракт обмена или в другую сеть. Что отдаётся, что придёт
// и куда, Keywarden ещё раз покажет в своём окне перед подписью.
Item {
    id: form

    property var network: ({})
    property int fromIndex: 0
    // человек выбрал другой адрес отправителя
    signal fromPicked(int index)

    readonly property var swapping: wallet.swapping
    readonly property bool ready: swapping.state === "ready"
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
    }
    function request() {
        const asked = { give: give, amount: amount.text.trim(), dest_other: destOther, dest: dest.text.trim(),
                        dest_own: destOwn, dest_more: destMore, slip: slip }
        if (cross)
            asked.there = there
        else
            asked.here = here
        return asked
    }
    // оценка для прежней формы не годится: новую спрашиваем, когда правки утихнут
    function touch() { if (ready) ask.restart() }
    Timer { id: ask; interval: 700; onTriggered: if (form.ready) wallet.quoteSwap(form.request()) }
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
        touch()
    }
    onHereChanged: touch()
    // между сетями курс успевает уйти дальше: допуск шире
    onThereChanged: { destOwn = 0; destMore = 0; slip = cross ? 2 : 1; touch() }
    onDestOtherChanged: touch()
    onDestOwnChanged: touch()
    onDestMoreChanged: touch()
    onSlipChanged: touch()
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
        topPadding: 16
        bottomPadding: 8
        color: Theme.faint
        font.pixelSize: Theme.fontSmall
    }
    component Chip: Rectangle {
        id: chip
        property string label
        property bool on: false
        property bool mono: false
        signal picked()
        width: chipText.implicitWidth + 24
        height: Theme.control
        radius: Theme.radius
        color: on ? Qt.alpha(Theme.accent, 0.16) : chipHover.hovered ? Theme.hover : Theme.surface
        border.color: on ? Theme.accent : Theme.border
        Accessible.role: Accessible.RadioButton
        Accessible.name: label
        HoverHandler { id: chipHover; cursorShape: Qt.PointingHandCursor }
        TapHandler { onTapped: chip.picked() }
        Text {
            id: chipText
            anchors.centerIn: parent
            text: chip.label
            color: Theme.text
            font.family: chip.mono ? Theme.mono : Qt.application.font.family
            font.pixelSize: Theme.fontLabel
        }
    }

    Column {
        visible: !form.ready
        anchors.centerIn: parent
        width: parent.width
        spacing: 12
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: form.swapping.error || qsTr("Готовим обмен…")
            color: form.swapping.error ? Theme.danger : Theme.muted
            font.pixelSize: Theme.fontLabel
        }
    }

    Flickable {
        visible: form.ready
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

            // у сетей с обходом адресов обмен берёт монеты со всего кошелька
            WalletFrom {
                visible: form.network.many !== true
                width: parent.width
                network: form.network
                index: form.fromIndex
                onPicked: index => form.fromPicked(index)
            }
            Item {
                width: parent.width
                height: giveCaption.height
                Caption { id: giveCaption; text: qsTr("Отдаёте") }
                Text {
                    visible: (form.quote.have || "").length > 0
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: 8
                    // у сетей с обходом адресов обмен берёт монеты со всего кошелька
                    text: form.network.many === true ? qsTr("в кошельке %1").arg(form.quote.have || "")
                                                     : qsTr("на адресе %1").arg(form.quote.have || "")
                    color: Theme.faint
                    font.pixelSize: Theme.fontSmall
                }
            }
            Flow {
                visible: form.gives.length > 1
                width: parent.width
                spacing: 8
                bottomPadding: 8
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
            Input {
                id: amount
                width: parent.width
                rightPadding: giveSuffix.implicitWidth + 22
                placeholderText: qsTr("Сумма")
                onTextEdited: form.touch()
                onAccepted: if (form.ready) wallet.quoteSwap(form.request())
                Text {
                    id: giveSuffix
                    anchors.right: parent.right
                    anchors.rightMargin: 11
                    anchors.verticalCenter: parent.verticalCenter
                    text: form.gives[form.give] || ""
                    color: Theme.muted
                    font.pixelSize: Theme.fontLabel
                }
            }

            Caption { text: qsTr("Получаете") }
            Text {
                visible: form.heres.length > 0
                bottomPadding: 6
                text: qsTr("В этой сети")
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }
            Flow {
                visible: form.heres.length > 0
                width: parent.width
                spacing: 8
                bottomPadding: 8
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
            Text {
                visible: form.theres.length > 0
                bottomPadding: 6
                text: qsTr("В другой сети")
                color: Theme.muted
                font.pixelSize: Theme.fontSmall
            }
            Flow {
                visible: form.theres.length > 0
                width: parent.width
                spacing: 8
                Repeater {
                    model: form.theres
                    Chip {
                        required property var modelData
                        label: modelData.symbol
                        on: form.there === modelData.id
                        onPicked: form.there = modelData.id
                    }
                }
            }
            Item { width: 1; height: 12 }
            Rectangle {
                width: parent.width
                height: 64
                radius: Theme.radiusLarge
                color: Theme.surface
                border.color: Theme.border
                Text {
                    anchors.centerIn: parent
                    width: parent.width - 28
                    horizontalAlignment: Text.AlignHCenter
                    elide: Text.ElideRight
                    text: form.quoted ? form.quote.get : form.asking ? qsTr("Узнаю курс…") : "—"
                    color: form.quoted ? Theme.text : Theme.muted
                    font.pixelSize: form.quoted ? Theme.fontTitle : Theme.fontLabel
                    font.weight: Font.DemiBold
                }
            }

            Caption { text: qsTr("Куда") }
            Row {
                width: parent.width
                spacing: 8
                Chip { width: (parent.width - 8) / 2; label: qsTr("Свой адрес"); on: !form.destOther; onPicked: form.destOther = false }
                Chip { width: (parent.width - 8) / 2; label: qsTr("Другой адрес"); on: form.destOther; onPicked: form.destOther = true }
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
                visible: !form.destOther && form.own.length === 0
                width: parent.width
                wrapMode: Text.Wrap
                text: qsTr("Адрес ещё не известен: откройте эту сеть и дождитесь баланса.")
                color: Theme.muted
                font.pixelSize: Theme.fontLabel
            }
            Flow {
                visible: !form.destOther && form.own.length > 0
                width: parent.width
                spacing: 8
                Repeater {
                    model: form.own
                    Chip {
                        required property string modelData
                        required property int index
                        mono: true
                        label: modelData.length > 18 ? modelData.slice(0, 8) + "…" + modelData.slice(-6) : modelData
                        on: form.destOwn === Math.min(index, form.own.length - 1) && form.destOwn === index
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

            Caption { text: qsTr("Допуск курса") }
            Row {
                width: parent.width
                spacing: 8
                Repeater {
                    model: form.swapping.slips || []
                    Chip {
                        required property string modelData
                        required property int index
                        width: (parent.width - 16) / 3
                        label: modelData
                        on: form.slip === index
                        onPicked: form.slip = index
                    }
                }
            }

            Item { width: 1; height: 16 }
            Rectangle {
                visible: form.quoted
                width: parent.width
                height: summary.height + 24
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
                            { name: qsTr("Курс"), value: form.quote.rate || "" },
                            { name: qsTr("Не меньше"), value: form.quote.floor || "" },
                            { name: qsTr("Провайдер"), value: form.quote.provider || "" }
                        ].filter(line => line.value.length > 0)
                        Item {
                            required property var modelData
                            width: summary.width
                            height: 18
                            Text { text: modelData.name; color: Theme.muted; font.pixelSize: Theme.fontLabel }
                            Text { anchors.right: parent.right; text: modelData.value; color: Theme.text; font.pixelSize: Theme.fontLabel; font.weight: Font.Medium }
                        }
                    }
                    Repeater {
                        model: [form.quote.provider_note || "", form.quote.floor ? qsTr("Если курс уйдёт дальше допуска, обмен не состоится.") : ""]
                            .filter(part => part.length > 0)
                        Text {
                            required property string modelData
                            width: summary.width
                            wrapMode: Text.Wrap
                            text: modelData
                            color: Theme.muted
                            font.pixelSize: Theme.fontSmall
                        }
                    }
                    Text {
                        visible: form.quote.approve === true
                        width: parent.width
                        wrapMode: Text.Wrap
                        text: qsTr("Сначала разрешение: контракт обмена сможет потратить не больше %1 %2. Это отдельная транзакция с комиссией сети. Когда она попадёт в блок, спросите курс заново и обменяйте.")
                            .arg(amount.text.trim()).arg(form.gives[form.give] || "")
                        color: Theme.warn
                        font.pixelSize: Theme.fontSmall
                    }
                }
            }
            Text {
                visible: !form.quoted && (form.swapping.quoteError || "").length > 0
                width: parent.width
                wrapMode: Text.Wrap
                text: form.swapping.quoteError || ""
                color: Theme.danger
                font.pixelSize: Theme.fontLabel
            }
        }
    }

    Column {
        id: foot
        visible: form.ready
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 20
        width: parent.width
        spacing: 10
        WideButton {
            width: parent.width
            readonly property bool go: form.quoted && form.quote.short !== true && form.quote.expired !== true && !form.asking
            enabled: form.network.watch !== true && !form.asking && amount.text.trim().length > 0 && form.quote.short !== true
            opacity: enabled ? 1 : 0.5
            text: form.asking ? qsTr("Узнаю курс")
                : form.quote.short === true ? qsTr("Не хватает %1").arg(form.gives[form.give] || "")
                : go ? (form.quote.approve === true ? qsTr("Разрешить") : qsTr("Обменять"))
                : qsTr("Узнать курс")
            onClicked: go ? wallet.goSwap() : wallet.quoteSwap(form.request())
        }
        Text {
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            text: (form.cross ? qsTr("Адрес хранилища сообщает сервер обмена. Начните с небольшой суммы.")
                              : qsTr("Курс даёт сам контракт обмена. Начните с небольшой суммы."))
                + " " + qsTr("Что вы отдаёте, что получите и куда, перед подписью покажет Keywarden.")
            color: Theme.faint
            font.pixelSize: Theme.fontSmall
        }
    }
}
