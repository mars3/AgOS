// Настройки системы под полосой справа (ADR 0064). Что показывать, решает agos-shell (shell/src/setup.rs).
import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland

Float {
    id: window
    readonly property var setup: Core.setup
    open: setup.open === true
    fromX: 40
    anchors { top: true; right: true; bottom: true }
    margins { top: 10; right: 10; bottom: 10 }
    implicitWidth: 520
    cardWidth: 520
    cardHeight: height
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "agos-settings"
    WlrLayershell.keyboardFocus: open ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    ColumnLayout {
        anchors { fill: parent; margins: 16 }
        spacing: 8
        focus: true
        Keys.onEscapePressed: Core.send("setup", "close")

        RowLayout {
            Words { Layout.fillWidth: true; Layout.leftMargin: 4; text: Core.t("Настройки"); font.weight: Font.DemiBold }
            Press { look: "row"; implicitWidth: Style.touch; implicitHeight: Style.touch; onAct: Core.send("setup", "close"); Icon { anchors.centerIn: parent; name: "close"; size: 18; color: Style.muted } }
        }
        ColumnLayout {
            visible: !!window.setup.confirm
            spacing: 8
            Words { Layout.fillWidth: true; Layout.leftMargin: 4; text: window.setup.confirm || ""; color: Style.accent }
            RowLayout {
                spacing: 8
                Press { look: "accent"; label: Core.t("Оставить"); onAct: Core.send("setup", "keep") }
                Press { label: Core.t("Вернуть"); onAct: Core.send("setup", "back") }
            }
        }
        Small { Layout.fillWidth: true; Layout.leftMargin: 4; visible: !!text; text: window.setup.trouble || ""; color: Style.danger }
        Scroll {
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentHeight: list.implicitHeight
            ColumnLayout {
                id: list
                width: parent.width - 14
                spacing: Style.gap
                Repeater {
                    model: window.setup.groups || []
                    Card {
                        id: group
                        required property var modelData
                        Words { text: group.modelData.title; font.weight: Font.DemiBold }
                        Small { Layout.fillWidth: true; visible: !!text; text: group.modelData.note || "" }
                        Repeater {
                            model: group.modelData.rows
                            ColumnLayout {
                                id: row
                                required property var modelData
                                spacing: 4
                                Small { text: row.modelData.name }
                                Flow {
                                    Layout.fillWidth: true
                                    spacing: 6
                                    Repeater {
                                        model: row.modelData.chips
                                        Press {
                                            id: chip
                                            required property var modelData
                                            // Без set это не кнопка, а нынешнее значение между «−» и «+».
                                            label: modelData.name
                                            look: modelData.picked ? "accent" : modelData.set ? "glass" : "row"
                                            size: Style.small
                                            padX: 14
                                            padY: 8
                                            onAct: if (modelData.set) Core.send("setup", "set", modelData.set)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
