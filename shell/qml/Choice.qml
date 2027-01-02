// Настройка одной строкой: нажатие переключает. Чего служба не знает, того не видно.
import QtQuick

Press {
    id: choice
    property string name
    property string key
    property string on: Core.t("включён")
    property string off: Core.t("выключен")
    readonly property var now: (Core.home.settings || ({}))[key]
    visible: now === true || now === false
    look: "row"
    implicitWidth: words.implicitWidth + 20
    implicitHeight: 28
    onAct: Core.send("home", "set", key + "=" + (now ? 0 : 1))
    Row {
        id: words
        anchors.centerIn: parent
        spacing: 6
        Small { text: choice.name; wrapMode: Text.NoWrap }
        Small { text: choice.now ? choice.on : choice.off; color: Style.accent; wrapMode: Text.NoWrap; font.weight: Font.DemiBold }
    }
}
