import QtQuick
import QtQuick.Layouts

ColumnLayout {
    id: row
    property var wifi: ({})
    property bool reveal
    readonly property bool asks: wifi.password === true
    readonly property bool busy: Core.home.busy === true
    Layout.fillWidth: true
    spacing: 10

    onAsksChanged: if (asks) { reveal = false; password.text = ""; password.input.forceActiveFocus(); }
    function connect() { if (password.text.length >= 8 && !busy) Core.send("home", "connect", password.text); }

    Press {
        Layout.fillWidth: true
        look: "row"
        implicitHeight: Style.touch
        ready: row.wifi.ready === true
        selected: row.wifi.picked === true
        onAct: Core.send("home", "wifi", row.wifi.id)
        RowLayout {
            anchors { fill: parent; leftMargin: 14; rightMargin: 14 }
            spacing: 14
            Row {
                spacing: 2
                Repeater {
                    model: 4
                    Rectangle {
                        required property int index
                        anchors.bottom: parent.bottom
                        width: 3.5; height: 5 + 3.5 * index; radius: 1.5
                        color: Style.fade(Style.text, index < (row.wifi.bars || 0) ? 1 : 0.25)
                    }
                }
            }
            Words { Layout.fillWidth: true; text: row.wifi.id || ""; elide: Text.ElideRight; wrapMode: Text.NoWrap }
            Small { text: row.wifi.note || ""; visible: !!text }
            Icon { visible: row.wifi.locked === true; name: "lock"; size: 16; color: Style.muted }
        }
    }
    ColumnLayout {
        visible: row.asks
        Layout.margins: 10
        Layout.topMargin: 0
        spacing: 10
        Field { id: password; Layout.fillWidth: true; hint: Core.t("Пароль сети"); secret: !row.reveal; onEnter: row.connect() }
        RowLayout {
            spacing: 8
            Press { look: "accent"; label: Core.t("Подключить"); ready: password.text.length >= 8 && !row.busy; onAct: row.connect() }
            Press { label: row.reveal ? Core.t("Скрыть") : Core.t("Показать"); onAct: row.reveal = !row.reveal }
            Press { label: Core.t("Отмена"); ready: !row.busy; onAct: Core.send("home", "cancel") }
        }
        Small { Layout.fillWidth: true; font.italic: true; text: row.busy ? Core.t("Подключаюсь, это до 40 секунд") : Core.t("Не меньше 8 знаков. Раскладка: Alt+Shift") }
    }
    Small { Layout.leftMargin: 14; Layout.fillWidth: true; visible: !!text; text: row.wifi.error || ""; color: Style.danger }
}
