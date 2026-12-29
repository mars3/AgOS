// Меню окна: правая кнопка по вкладке на полосе или «≡» на заголовке окна. Что делать, решает agos-shell.
import QtQuick
import QtQuick.Layouts

Float {
    id: window
    readonly property var menu: Core.bar.menu || null
    open: !!menu
    anchors { top: true; left: true }
    margins.left: 56
    implicitWidth: 316
    implicitHeight: list.implicitHeight + 40
    cardWidth: 300
    cardHeight: list.implicitHeight + 24
    cardX: 8
    cardY: 8
    fromY: -12

    function act(what) { Core.send("bar", "manage", what); }

    component Line: Press {
        Layout.fillWidth: true
        look: "row"
        padY: 9
    }

    ColumnLayout {
        id: list
        anchors { left: parent.left; right: parent.right; top: parent.top; margins: 12 }
        spacing: 2

        Small { Layout.fillWidth: true; Layout.bottomMargin: 6; text: (window.menu || {}).name || ""; elide: Text.ElideRight; wrapMode: Text.NoWrap }
        Line { label: "Свернуть"; onAct: window.act("hide") }
        Line { label: "Развернуть или вернуть"; onAct: window.act("max") }
        Line { visible: (window.menu || {}).desktops === true; label: "Плиткой или свободно"; onAct: window.act("tile") }
        Line { visible: (window.menu || {}).screens === true; label: "На другой монитор"; onAct: window.act("screen") }
        Small { visible: (window.menu || {}).desktops === true; Layout.topMargin: 6; text: "Перенести на рабочий стол" }
        RowLayout {
            visible: (window.menu || {}).desktops === true
            spacing: 6
            Repeater {
                model: 4
                Press {
                    required property int index
                    Layout.fillWidth: true
                    padX: 0
                    padY: 6
                    label: index + 1
                    onAct: window.act(String(index + 1))
                }
            }
        }
        Line { Layout.topMargin: 6; label: "Закрыть окно"; onAct: Core.send("bar", "close", window.menu.id) }
        Line { label: "Отмена"; onAct: Core.send("bar", "dismiss") }
    }
}
