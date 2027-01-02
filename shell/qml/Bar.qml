// Полоса сверху: домой, открытые приложения, агенты, микрофон, сеть, батарея, часы.
import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland

PanelWindow {
    id: window
    required property var modelData
    readonly property var bar: Core.bar
    readonly property bool low: Core.look.bar === "bottom"
    screen: modelData
    anchors { top: !window.low; bottom: window.low; left: true; right: true }
    implicitHeight: Style.touch
    exclusiveZone: Style.touch
    color: "transparent"
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "agos-bar"
    // Набор текста в приложении полоса не перехватывает.
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    Rectangle {
        anchors.fill: parent
        // На домашнем экране полоса сливается с фоном.
        color: Style.fade(Style.bar, window.bar.home === false ? 1 : 0.45)
        Behavior on color { ColorAnimation { duration: Style.motion } }
        Rectangle { anchors { left: parent.left; right: parent.right } y: window.low ? 0 : parent.height - 1; height: 1; color: Style.line }
    }
    RowLayout {
        anchors { fill: parent; rightMargin: 18 }
        spacing: 4

        Press {
            Layout.fillHeight: true
            implicitWidth: 48
            look: "tab"
            selected: window.bar.home === true
            onAct: Core.send("bar", "home")
            Icon { anchors.centerIn: parent; name: "home"; color: window.bar.home ? Style.accent : Style.text }
        }
        ListView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            orientation: ListView.Horizontal
            interactive: contentWidth > width
            boundsBehavior: Flickable.StopAtBounds
            clip: true
            spacing: 4
            model: ScriptModel { values: Core.ids(window.bar.tabs) }
            delegate: Tab { required property string modelData; tab: Core.find(window.bar.tabs, modelData) }
            add: Transition { NumberAnimation { property: "opacity"; from: 0; to: 1; duration: Style.slide } }
            displaced: Transition { NumberAnimation { property: "x"; duration: Style.slide; easing.type: Easing.OutQuint } }
        }
        // Стол агента открыт: это видно всегда, пока он не закрыт (ADR 0054).
        RowLayout {
            visible: window.bar.pilot !== null && window.bar.pilot !== undefined
            spacing: 6
            Small {
                text: window.bar.pilot ? Core.t("ИИ в своём окне: {}").replace("{}", window.bar.pilot) : Core.t("ИИ в своём окне")
                color: Style.accent
                font.weight: Font.Medium
            }
            Press { padX: 12; padY: 4; size: Style.small; label: window.bar.looking ? Core.t("Скрыть") : Core.t("Смотреть"); onAct: Core.send("bar", "look") }
            Press { padX: 12; padY: 4; size: Style.small; look: "danger"; label: Core.t("Стоп"); onAct: Core.send("bar", "stop") }
        }
        Press {
            Layout.fillHeight: true
            implicitWidth: agents.implicitWidth + 28
            look: "tab"
            selected: Core.agents.open === true
            // Щелчок открывает панель, правая кнопка сразу зовёт главного агента.
            onAct: mouse => Core.send("bar", mouse.button === Qt.RightButton ? "main" : "agents")
            Row {
                id: agents
                anchors.centerIn: parent
                spacing: 8
                Icon { name: "agents"; color: window.bar.crashed ? Style.danger : Style.accent }
                Small {
                    anchors.verticalCenter: parent.verticalCenter
                    visible: !!text
                    text: window.bar.crashed ? Core.t("Сбой: {}").replace("{}", window.bar.crashed) : window.bar.invite ? Core.t("Настройте ИИ") : ""
                    color: window.bar.crashed ? Style.danger : Style.accent
                    font.weight: Font.Medium
                }
            }
        }
        Press {
            Layout.fillHeight: true
            implicitWidth: 48
            look: "tab"
            selected: Core.setup.open === true
            onAct: Core.send("setup", "toggle")
            Icon { anchors.centerIn: parent; name: "settings" }
        }
        Press {
            Layout.fillHeight: true
            implicitWidth: 48
            look: "tab"
            onAct: Core.send("bar", "talk")
            Icon { anchors.centerIn: parent; name: "mic"; color: Style.accent }
        }
        RowLayout {
            Layout.leftMargin: 6
            spacing: 14
            Icon { visible: !!window.bar.link; name: window.bar.link || "" }
            Small { visible: !window.bar.link; text: Core.t("Нет сети") }
            Small { visible: !!window.bar.battery; text: (window.bar.battery || {}).text || ""; color: (window.bar.battery || {}).low ? Style.danger : Style.text; font.features: ({ tnum: 1 }) }
            Words { text: window.bar.time || "--:--"; font { weight: Font.Medium; features: ({ tnum: 1 }) } }
        }
    }
}
