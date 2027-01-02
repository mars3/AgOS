import QtQuick
import QtQuick.Layouts
import Quickshell

Card {
    id: card
    readonly property var net: Core.home.net || ({})
    spacing: 8

    Words { text: Core.t("Сеть"); font.weight: Font.DemiBold }
    Words { Layout.fillWidth: true; text: card.net.state || ""; font { pixelSize: Style.big; weight: Font.Light } }
    Small { visible: !!text; text: card.net.address || "" }
    Rectangle { Layout.fillWidth: true; Layout.topMargin: 4; implicitHeight: 1; color: Style.glassLine; visible: list.count > 0 || note.visible }
    Small { id: note; Layout.fillWidth: true; visible: !!text; text: card.net.note || "" }
    Press { visible: card.net.off === true; look: "accent"; label: Core.t("Включить Wi‑Fi"); ready: card.net.busy !== true; onAct: Core.send("home", "enable") }
    Scroll {
        Layout.fillWidth: true
        visible: list.count > 0
        implicitHeight: Math.min(460, rows.implicitHeight)
        contentHeight: rows.implicitHeight
        ColumnLayout {
            id: rows
            width: parent.width - 10
            spacing: 2
            Repeater {
                id: list
                model: ScriptModel { values: Core.ids(Core.home.wifi) }
                Wifi { required property string modelData; wifi: Core.find(Core.home.wifi, modelData) }
            }
        }
    }
}
