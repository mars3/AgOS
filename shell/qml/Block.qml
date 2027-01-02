// Один блок домашнего экрана по имени: встроенный или виджет по лекалу.
import QtQuick
import QtQuick.Layouts
import Quickshell

Loader {
    id: block
    property string name
    readonly property var home: Core.home
    Layout.fillWidth: true
    Layout.margins: name === "clock" ? 8 : 0
    sourceComponent: ({ clock: clock, apps: apps, disks: disks, rings: rings, computer: computer, network: network, power: power })[name] || widget

    Component { id: clock; Clock { } }
    Component { id: apps; Tiles { } }
    Component {
        id: disks
        Card {
            readonly property var state: block.home.protection || ({})
            spacing: 6
            Words { Layout.fillWidth: true; text: parent.parent.state.head || ""; color: Style.tone(parent.parent.state.tone); font.weight: Font.DemiBold }
            Small { Layout.fillWidth: true; visible: !!text; text: parent.parent.state.note || "" }
        }
    }
    Component {
        id: rings
        RowLayout {
            spacing: Style.gap
            uniformCellSizes: true
            Repeater {
                model: ScriptModel { values: Core.ids(block.home.rings) }
                Ring { required property string modelData; ring: Core.find(block.home.rings, modelData) }
            }
        }
    }
    Component {
        id: computer
        Card {
            Words { text: Core.t("Компьютер"); font.weight: Font.DemiBold }
            Repeater {
                model: block.home.facts || []
                RowLayout {
                    required property var modelData
                    spacing: 12
                    Small { Layout.preferredWidth: 110 * Style.textScale; Layout.alignment: Qt.AlignTop; text: modelData[0] }
                    Words { Layout.fillWidth: true; text: modelData[1] }
                }
            }
        }
    }
    Component { id: network; Network { } }
    Component { id: power; Power { } }
    Component { id: widget; Widget { data_: Core.find(Core.look.widgets, block.name) } }
}
