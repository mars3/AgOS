// Упал браузер или отпал Wi-Fi: что случилось и что сделать (ADR 0042). Справа под полосой.
import QtQuick
import QtQuick.Layouts
import Quickshell.Wayland

Float {
    id: window
    readonly property var now: Core.assist.fault
    // Уходящая карточка показывает прежние слова, пока не растает.
    property var fault: ({})
    onNowChanged: if (now) fault = now

    // Панель агентов встаёт на то же место, карточка ждёт под ней.
    open: !!now && Core.agents.open !== true
    fromX: 40
    anchors { top: true; right: true }
    margins { top: 10; right: 10 }
    implicitWidth: 440
    implicitHeight: 420
    cardWidth: 440
    cardHeight: Math.min(inside.implicitHeight + 36, 420)
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "agos-fault"
    edge: Style.fade(Style.danger, 0.4)

    ColumnLayout {
        id: inside
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: 18 }
        spacing: 6
        Words { Layout.fillWidth: true; text: window.fault.title || ""; font.weight: Font.DemiBold; maximumLineCount: 3; elide: Text.ElideRight }
        Small { Layout.fillWidth: true; visible: !!text; text: window.fault.text || ""; maximumLineCount: 10; elide: Text.ElideRight }
        RowLayout {
            Layout.topMargin: 8
            spacing: 8
            Press { visible: window.fault.fix === true; look: "accent"; label: Core.t("Починить"); size: Style.small; padX: 16; padY: 11; onAct: Core.send("assist", "fix") }
            Press { visible: window.fault.ask === true; look: window.fault.fix ? "glass" : "accent"; label: Core.t("Разобрать"); size: Style.small; padX: 16; padY: 11; onAct: Core.send("assist", "solve") }
            Press { label: Core.t("Скрыть"); size: Style.small; padX: 16; padY: 11; onAct: Core.send("assist", "hide") }
        }
    }
}
