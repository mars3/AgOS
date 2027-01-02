// Открытое окно на полосе.
import QtQuick

Press {
    id: one
    property var tab: ({})
    look: "tab"
    height: Style.touch
    implicitWidth: row.implicitWidth + 14
    selected: tab.active === true
    onAct: mouse => Core.send("bar", mouse.button === Qt.MiddleButton ? "close" : mouse.button === Qt.RightButton ? "menu" : "show", tab.id)

    Rectangle {
        anchors.bottom: parent.bottom
        width: parent.width
        height: 2
        color: Style.accent
        opacity: one.selected ? 1 : 0
        Behavior on opacity { NumberAnimation { duration: Style.motion } }
    }
    Row {
        id: row
        x: 14
        height: parent.height
        spacing: 10
        AppIcon { anchors.verticalCenter: parent.verticalCenter; app: one.tab; color: one.selected ? Style.accent : Style.muted }
        Small { anchors.verticalCenter: parent.verticalCenter; text: one.tab.name || ""; wrapMode: Text.NoWrap; color: one.selected ? Style.text : Style.muted; font.weight: Font.Medium }
        Item {
            width: 32
            height: parent.height
            Icon { anchors.centerIn: parent; name: "close"; size: 16; color: cross.containsMouse ? Style.text : Style.muted }
            MouseArea { id: cross; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: Core.send("bar", "close", one.tab.id) }
        }
    }
}
