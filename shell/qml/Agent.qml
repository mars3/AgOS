import QtQuick
import QtQuick.Layouts

RowLayout {
    id: row
    property var agent: ({})
    Layout.fillWidth: true
    spacing: 4

    Press {
        Layout.fillWidth: true
        look: "row"
        selected: row.agent.main === true
        implicitHeight: words.implicitHeight + 22
        onAct: Core.send("agents", "open", ["ask", row.agent.id])
        ColumnLayout {
            id: words
            anchors { left: parent.left; right: parent.right; leftMargin: 14; rightMargin: 14; verticalCenter: parent.verticalCenter }
            spacing: 2
            Words { Layout.fillWidth: true; text: row.agent.name || ""; font.weight: Font.Medium; elide: Text.ElideRight; wrapMode: Text.NoWrap }
            Small { Layout.fillWidth: true; text: row.agent.note || ""; elide: Text.ElideRight; wrapMode: Text.NoWrap }
            Small { Layout.fillWidth: true; visible: !!text; text: row.agent.hint || ""; font.italic: true }
            Repeater {
                model: row.agent.bars || []
                ColumnLayout {
                    id: limit
                    required property var modelData
                    Layout.fillWidth: true
                    Layout.topMargin: 5
                    spacing: 5
                    RowLayout {
                        Small { Layout.fillWidth: true; text: limit.modelData.name + ": " + limit.modelData.used + " %" }
                        Small { text: limit.modelData.left }
                    }
                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: 6
                        radius: 3
                        color: Style.white(0.12)
                        Rectangle { width: parent.width * Math.min(100, limit.modelData.used) / 100; height: 6; radius: 3; color: limit.modelData.used >= 90 ? Style.danger : Style.accent }
                    }
                }
            }
        }
    }
    Press {
        look: "row"
        implicitWidth: Style.touch
        implicitHeight: Style.touch
        onAct: Core.send("agents", "main", row.agent.id)
        Icon { anchors.centerIn: parent; name: "star"; size: 18; color: row.agent.main ? Style.accent : Style.muted }
    }
}
