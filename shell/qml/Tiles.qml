// Плитки приложений.
import QtQuick
import QtQuick.Layouts
import Quickshell

GridLayout {
    Layout.fillWidth: true
    columns: Core.look.tiles || 3
    uniformCellWidths: true
    columnSpacing: Style.gap
    rowSpacing: Style.gap

    Repeater {
        model: ScriptModel { values: Core.ids(Core.home.apps) }
        Press {
            id: tile
            required property string modelData
            readonly property var app: Core.find(Core.home.apps, modelData)
            Layout.fillWidth: true
            implicitHeight: 84
            look: "tile"
            ready: app.ready !== false
            onAct: Core.send("home", "open", modelData)

            RowLayout {
                anchors { fill: parent; leftMargin: 20; rightMargin: 16 }
                spacing: 16
                AppIcon { app: tile.app; size: 32 }
                ColumnLayout {
                    spacing: 3
                    Words { Layout.fillWidth: true; text: tile.app.name || ""; elide: Text.ElideRight; wrapMode: Text.NoWrap; font.weight: Font.DemiBold }
                    Small { Layout.fillWidth: true; text: tile.app.note || ""; color: Style.tone(tile.app.tone); elide: Text.ElideRight; maximumLineCount: 2; lineHeight: 0.95 }
                }
            }
        }
    }
}
