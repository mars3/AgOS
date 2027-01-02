// Будильник: выше всех окон, слева под полосой.
import QtQuick
import QtQuick.Layouts
import Quickshell.Wayland

Float {
    id: window
    readonly property var now: Core.assist.alarm
    property var ring: ({})
    onNowChanged: if (now) ring = now

    open: !!now
    fromY: -30
    anchors { top: true; left: true }
    margins { top: 10; left: 10 }
    implicitWidth: 480
    implicitHeight: 280
    cardWidth: 480
    cardHeight: inside.implicitHeight + 40
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "agos-alarm"

    ColumnLayout {
        id: inside
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: 20 }
        spacing: 12
        Small { text: window.ring.late ? Core.t("Будильник пропущен: компьютер был выключен") : Core.t("Будильник"); color: Style.accent; font.weight: Font.Medium }
        Words { text: window.ring.time || ""; font { pixelSize: 44; weight: Font.Light; features: ({ tnum: 1 }) } }
        Words { Layout.fillWidth: true; visible: !!text; text: window.ring.text || ""; maximumLineCount: 3; elide: Text.ElideRight }
        RowLayout {
            spacing: 8
            Press { look: "accent"; label: window.ring.late ? Core.t("Понятно") : Core.t("Выключить"); onAct: Core.send("assist", "silence") }
            Press { visible: !window.ring.late; label: Core.t("Через 10 минут"); onAct: Core.send("assist", "later") }
        }
    }
}
