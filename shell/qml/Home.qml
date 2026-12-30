// Домашний экран: виден там, где нет окон. Что в нём лежит и где, берётся из вида (Core.look, ADR 0065).
import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland

PanelWindow {
    id: window
    required property var modelData
    readonly property var home: Core.home
    readonly property var look: Core.look
    // Второй монитор показывает только фон: строка ввода и часы нужны одни.
    readonly property bool main: modelData === Quickshell.screens[0]
    readonly property bool shown: Core.bar.home !== false

    screen: modelData
    anchors { top: true; bottom: true; left: true; right: true }
    exclusionMode: ExclusionMode.Ignore
    color: Style.bg
    WlrLayershell.layer: WlrLayer.Bottom
    WlrLayershell.namespace: "agos-home"
    WlrLayershell.keyboardFocus: !main || !shown ? WlrKeyboardFocus.None : calling.running || called && !Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE") ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.OnDemand
    // Строку вызвали клавишей: композитор отдаёт ей клавиатуру без щелчка. Держать её дольше нельзя,
    // иначе новое окно осталось бы без клавиатуры. А labwc, если не держать, забирает её сразу.
    readonly property bool called: home.line === true
    onCalledChanged: if (called) calling.restart()
    Timer { id: calling; interval: 300 }

    Image { anchors.fill: parent; source: window.look.backdrop ? "file://" + window.look.backdrop : ""; fillMode: Image.PreserveAspectCrop; asynchronous: false; cache: false }

    Loader {
        anchors { fill: parent; topMargin: window.look.bar === "bottom" ? 0 : Style.touch; bottomMargin: window.look.bar === "bottom" ? Style.touch : 0 }
        active: window.main
        opacity: window.shown ? 1 : 0
        visible: opacity > 0
        // Между плитками окон видна полоска фона, карточкам там делать нечего.
        Behavior on opacity { NumberAnimation { duration: Style.motion } }
        sourceComponent: page
    }

    Component {
        id: page
        Item {
            id: body
            readonly property bool wide: width >= 1080
            readonly property var columns: window.look.columns || [["clock", "apps", "disks", "rings", "computer"], ["network", "power"]]

            Scroll {
                id: scroll
                anchors { left: parent.left; right: parent.right; top: parent.top; bottom: line.top }
                contentHeight: cards.height + cards.y * 2

                // Щелчок мимо строки ИИ убирает её.
                MouseArea { width: scroll.width; height: Math.max(scroll.height, scroll.contentHeight); enabled: line.shown; onClicked: Core.send("home", "hide") }

                GridLayout {
                    id: cards
                    width: Math.min(1360, parent.width - 72)
                    x: (parent.width - width) / 2
                    y: body.wide ? Math.max(28, Math.min(160, (body.height - 880) / 2)) : 28
                    columns: body.wide ? 2 : 1
                    columnSpacing: Style.gap
                    rowSpacing: Style.gap

                    Repeater {
                        model: 2
                        ColumnLayout {
                            id: column
                            required property int index
                            visible: (body.columns[index] || []).length > 0
                            Layout.fillWidth: true
                            Layout.preferredWidth: index === 0 ? 3 : 2
                            Layout.alignment: Qt.AlignTop
                            spacing: Style.gap
                            Repeater {
                                model: ScriptModel { values: body.columns[column.index] || [] }
                                Block { required property string modelData; name: modelData }
                            }
                        }
                    }
                }
            }
            Line {
                id: line
                anchors { left: parent.left; right: parent.right; bottom: parent.bottom; bottomMargin: shown ? 0 : -height }
                visible: anchors.bottomMargin > -height
                Behavior on anchors.bottomMargin { NumberAnimation { duration: Style.slide; easing.type: Easing.OutQuint } }
            }
        }
    }
}
