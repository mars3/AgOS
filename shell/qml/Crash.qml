import QtQuick
import QtQuick.Layouts

Rectangle {
    id: box
    property var crash: ({})
    Layout.fillWidth: true
    implicitHeight: inside.implicitHeight + 24
    radius: Style.radiusField
    color: Style.fade(Style.danger, 0.1)
    border.color: Style.fade(Style.danger, 0.4)

    ColumnLayout {
        id: inside
        anchors { left: parent.left; right: parent.right; margins: 14; verticalCenter: parent.verticalCenter }
        spacing: 2
        Words { Layout.fillWidth: true; text: Core.t("Упала программа {}").replace("{}", box.crash.program || ""); font.weight: Font.Medium }
        Small { Layout.fillWidth: true; text: box.crash.note || "" }
        RowLayout {
            Layout.topMargin: 8
            spacing: 6
            Press { look: "accent"; label: Core.t("Разобрать"); size: Style.small; padX: 14; padY: 9; onAct: Core.send("agents", "open", ["crash", box.crash.id]) }
            Press { label: Core.t("Скрыть"); size: Style.small; padX: 14; padY: 9; onAct: Core.send("agents", "seen", box.crash.id) }
            Press { label: Core.t("Не сообщать"); size: Style.small; padX: 14; padY: 9; onAct: Core.send("agents", "mute", box.crash.program) }
        }
    }
}
