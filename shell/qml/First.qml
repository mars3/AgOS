// Первый запуск: один экран поверх домашнего. Что выбирать, решает agos-shell (shell/src/first.rs).
import QtQuick
import QtQuick.Layouts
import Quickshell.Wayland

Float {
    id: window
    readonly property var first: Core.first
    // Открыли программу: экран не мешает и вернётся на домашнем.
    open: first.open === true && Core.bar.home !== false
    fromY: 30
    anchors { top: true; bottom: true; left: true; right: true }
    cardWidth: Math.min(640, width - 32)
    cardHeight: Math.min(inside.implicitHeight + 48, height - 16)
    cardX: (width - cardWidth) / 2
    cardY: (height - cardHeight) / 2
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.namespace: "agos-first"
    WlrLayershell.keyboardFocus: open ? WlrKeyboardFocus.Exclusive : WlrKeyboardFocus.None

    Scroll {
        anchors { fill: parent; margins: 24 }
        contentHeight: inside.implicitHeight
        focus: true
        Keys.onReturnPressed: Core.send("first", "done")
        Keys.onEnterPressed: Core.send("first", "done")

        ColumnLayout {
            id: inside
            width: parent.width
            spacing: 10

            Words { text: Core.t("Добро пожаловать в AgOS"); font { pixelSize: Style.big; weight: Font.Light } }
            Small { Layout.fillWidth: true; text: Core.t("Всё уже настроено. Проверьте и нажмите «Готово» или Enter. Изменить можно потом.") }

            Words { Layout.topMargin: 6; text: Core.t("ИИ на этом компьютере"); font.weight: Font.DemiBold }
            Small { Layout.fillWidth: true; visible: window.first.short === true; text: Core.t("Для модели в этом компьютере мало памяти.") }
            Repeater {
                model: window.first.choices || []
                Press {
                    id: choice
                    required property var modelData
                    Layout.fillWidth: true
                    implicitHeight: words.implicitHeight + 18
                    look: "row"
                    selected: modelData.picked
                    onAct: Core.send("first", "pick", modelData.id)
                    Column {
                        id: words
                        anchors { left: parent.left; right: mark.left; leftMargin: 14; verticalCenter: parent.verticalCenter }
                        Words { width: parent.width; text: choice.modelData.name; font.weight: Font.Medium }
                        Small { width: parent.width; text: choice.modelData.note }
                    }
                    Icon { id: mark; anchors { right: parent.right; rightMargin: 14; verticalCenter: parent.verticalCenter } name: "check"; color: Style.accent; opacity: choice.modelData.picked ? 1 : 0 }
                }
            }

            Words { Layout.topMargin: 6; text: Core.t("Голос"); font.weight: Font.DemiBold }
            Small { Layout.fillWidth: true; text: Core.t("Нажмите правый Ctrl и скажите, что нужно. Речь распознаётся на компьютере.") }
            RowLayout {
                spacing: 8
                visible: window.first.voice === true || window.first.voice === false
                Press { label: window.first.voice ? Core.t("Ответы вслух: да") : Core.t("Ответы вслух: нет"); onAct: Core.send("first", "voice") }
                Press { visible: window.first.voice === true; ready: !window.first.speaking; label: Core.t("Послушать"); onAct: Core.send("first", "listen") }
            }

            Words { Layout.topMargin: 6; text: Core.t("Интернет и облачный ИИ"); font.weight: Font.DemiBold }
            Small { Layout.fillWidth: true; text: Core.t("Облачные ИИ (ChatGPT, Claude и другие) выключены, пока вы их не подключите.") }
            RowLayout {
                spacing: 8
                Press { visible: window.first.web === true || window.first.web === false; label: window.first.web ? Core.t("Поиск в интернете: да") : Core.t("Поиск в интернете: нет"); onAct: Core.send("first", "web") }
                Press { label: Core.t("Подключить облачный ИИ"); ready: !window.first.busy; onAct: Core.send("first", "connect") }
            }

            Small { Layout.fillWidth: true; visible: !!text; text: window.first.trouble || ""; color: Style.danger }
            Press {
                Layout.topMargin: 8
                Layout.alignment: Qt.AlignRight
                look: "accent"
                ready: !window.first.busy
                label: window.first.trouble ? Core.t("Всё равно дальше") : Core.t("Готово")
                onAct: Core.send("first", "done")
            }
        }
    }
}
