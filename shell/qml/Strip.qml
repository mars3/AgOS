// Голосовая полоска внизу, поверх приложений.
import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland

Float {
    id: window
    readonly property var now: Core.assist.strip
    // Уходящая полоска показывает прежние слова, пока не растает.
    property var strip: ({})
    onNowChanged: if (now) strip = now

    open: !!now
    fromY: 40
    pad: 0
    anchors { bottom: true; left: true; right: true }
    // Над строкой ИИ главного экрана, если та открыта.
    margins.bottom: Core.assist.home && Core.home.line ? 122 : 14
    implicitHeight: 280
    WlrLayershell.layer: Core.assist.full ? WlrLayer.Overlay : WlrLayer.Top
    WlrLayershell.namespace: "agos-assist"

    cardWidth: Math.min(1080, width - 40)
    cardHeight: Math.max(60, Math.min(260, inside.implicitHeight + 18))
    cardX: (width - cardWidth) / 2
    cardY: height - cardHeight
    edge: strip.live ? Style.fade(Style.accent, 0.55) : Style.line
    Behavior on cardHeight { NumberAnimation { duration: Style.slide; easing.type: Easing.OutQuint } }

    RowLayout {
        id: inside
        anchors { left: parent.left; right: parent.right; leftMargin: 20; rightMargin: 10; verticalCenter: parent.verticalCenter }
        spacing: 12

        // Слева что происходит, посередине слова, справа одна кнопка.
        Row {
            Layout.preferredWidth: 112
            Layout.alignment: Qt.AlignVCenter
            spacing: 10
            Icon {
                name: "mic"
                color: Style.tone(window.strip.tone)
                SequentialAnimation on opacity {
                    running: window.open && window.strip.live === true && !Style.still
                    loops: Animation.Infinite
                    onRunningChanged: if (!running) parent.opacity = 1
                    NumberAnimation { to: 0.35; duration: 700; easing.type: Easing.InOutSine }
                    NumberAnimation { to: 1; duration: 700; easing.type: Easing.InOutSine }
                }
            }
            Small { anchors.verticalCenter: parent.verticalCenter; text: window.strip.state || ""; color: Style.tone(window.strip.tone); font.weight: Font.Medium }
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 3
            Small { Layout.fillWidth: true; visible: !!text; text: window.strip.question || ""; font.italic: true; elide: Text.ElideRight; wrapMode: Text.NoWrap; maximumLineCount: 1 }
            Scroll {
                id: scroll
                Layout.fillWidth: true
                implicitHeight: Math.min(150, words.implicitHeight)
                contentHeight: words.implicitHeight
                // Длинный ответ пишется снизу: видно новое.
                onContentHeightChanged: contentY = Math.max(0, contentHeight - height)
                Words { id: words; width: scroll.width - 12; text: window.strip.text || ""; color: window.strip.bad ? Style.danger : window.strip.muted ? Style.muted : Style.text; font.italic: window.strip.muted === true }
            }
            Row {
                spacing: 4
                visible: links.count > 0 || window.strip.find === true
                Repeater {
                    id: links
                    model: window.strip.links || []
                    Press { required property var modelData; look: "row"; label: modelData.site; size: Style.small; padX: 12; padY: 9; onAct: Core.send("assist", "visit", modelData.url) }
                }
                Press { visible: window.strip.find === true; look: "row"; label: Core.t("Найти в интернете"); size: Style.small; padX: 12; padY: 9; onAct: Core.send("assist", "find") }
            }
        }
        Press {
            look: "row"
            implicitWidth: Style.touch
            implicitHeight: Style.touch
            onAct: Core.send("assist", window.strip.stop || "close")
            Icon { anchors.centerIn: parent; name: "close"; color: Style.muted }
        }
    }
}
