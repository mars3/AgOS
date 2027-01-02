// Панель агентов под полосой справа.
import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland

Float {
    id: window
    readonly property var panel: Core.agents
    open: panel.open === true
    fromX: 40
    anchors { top: true; right: true; bottom: true }
    margins { top: 10; right: 10; bottom: 10 }
    implicitWidth: 440
    cardWidth: 440
    cardHeight: Math.min(720, height)
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "agos-agents-panel"
    // Esc закрывает панель, если её нажали. Набор в приложении она не перебивает.
    WlrLayershell.keyboardFocus: open ? WlrKeyboardFocus.OnDemand : WlrKeyboardFocus.None

    ColumnLayout {
        anchors { fill: parent; margins: 16 }
        spacing: 8
        focus: true
        Keys.onEscapePressed: Core.send("agents", "close")

        RowLayout {
            Words { Layout.fillWidth: true; Layout.leftMargin: 4; text: Core.t("ИИ-агенты"); font.weight: Font.DemiBold }
            Press { look: "row"; implicitWidth: Style.touch; implicitHeight: Style.touch; onAct: Core.send("agents", "close"); Icon { anchors.centerIn: parent; name: "close"; size: 18; color: Style.muted } }
        }
        Scroll {
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentHeight: list.implicitHeight
            ColumnLayout {
                id: list
                width: parent.width - 14
                spacing: 6
                Repeater {
                    model: ScriptModel { values: Core.ids(window.panel.crashes) }
                    Crash { required property string modelData; crash: Core.find(window.panel.crashes, modelData) }
                }
                Repeater {
                    model: ScriptModel { values: Core.ids(window.panel.list) }
                    Agent { required property string modelData; agent: Core.find(window.panel.list, modelData) }
                }
                RowLayout {
                    visible: !!window.panel.better
                    Small { Layout.fillWidth: true; Layout.leftMargin: 4; text: Core.t("Компьютеру по силам {}, она умнее").replace("{}", window.panel.better || "") }
                    Press { look: "accent"; label: Core.t("Поставить"); size: Style.small; padX: 14; padY: 8; onAct: Core.send("agents", "open", ["model"]) }
                }
                Small { Layout.fillWidth: true; Layout.margins: 4; visible: !!text; text: window.panel.trouble || ""; color: Style.danger }
                Small { Layout.fillWidth: true; Layout.margins: 4; visible: !!text; text: window.panel.hint || ""; font.italic: true }
                RowLayout {
                    visible: !!window.panel.muted
                    Small { Layout.fillWidth: true; Layout.leftMargin: 4; text: Core.t("Не сообщаю о сбоях: {}").replace("{}", window.panel.muted || "") }
                    Press { label: Core.t("Сообщать"); size: Style.small; padX: 14; padY: 8; onAct: Core.send("agents", "unmute") }
                }
            }
        }
        Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Style.glassLine }
        ColumnLayout {
            spacing: 2
            Repeater {
                model: [
                    { icon: "agents", name: Core.t("Спросить главного"), open: ["ask", "main"], some: true },
                    { icon: "star", name: Core.t("Сделать игру"), open: ["game"], some: true },
                    { icon: "plus", name: Core.t("Подключить ИИ"), open: ["connect"] },
                    { icon: "download", name: Core.t("Локальная модель"), open: ["model"] },
                    { icon: "document", name: Core.t("Правила и навыки"), open: ["rules"] },
                ]
                Press {
                    id: line
                    required property var modelData
                    visible: !modelData.some || window.panel.some === true
                    Layout.fillWidth: true
                    implicitHeight: Style.touch
                    look: "row"
                    onAct: Core.send("agents", "open", modelData.open)
                    Row {
                        x: 14
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 12
                        Icon { name: line.modelData.icon; color: Style.accent }
                        Words { anchors.verticalCenter: parent.verticalCenter; text: line.modelData.name; font.weight: Font.Medium }
                    }
                }
            }
        }
    }
}
