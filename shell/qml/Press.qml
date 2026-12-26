// Всё, что нажимают. look: accent, danger, glass, tile, row, tab.
import QtQuick

Rectangle {
    id: press
    property string look: "glass"
    property string label
    property bool ready: true
    property bool selected
    property int size: Style.body
    property int padX: look === "row" ? 14 : 24
    property int padY: 13
    readonly property bool hover: mouse.containsMouse && ready
    readonly property alias down: mouse.pressed
    readonly property color ink: look === "accent" || look === "danger" ? Style.onAccent : Style.text
    default property alias content: own.data
    signal act(var mouse)
    signal held(bool on)

    implicitWidth: words.implicitWidth + padX * 2
    implicitHeight: Math.max(words.implicitHeight + padY * 2, 34)
    radius: look === "row" ? Style.radiusField : look === "tile" ? Style.radiusCard : look === "tab" ? 0 : Style.radiusButton
    border.width: look === "glass" || look === "tile" ? 1 : 0
    border.color: Style.glassLine
    opacity: ready || look === "row" ? 1 : 0.45
    color: {
        switch (look) {
        case "accent": return hover ? Style.accentHover : Style.accent;
        case "danger": return hover ? Qt.lighter(Style.danger, 1.06) : Style.danger;
        case "row": return Style.white(selected ? 0.12 : hover ? 0.08 : 0);
        case "tab": return Style.white(selected ? 0.13 : hover ? 0.08 : 0);
        default: return Style.white(mouse.pressed ? 0.2 : hover ? 0.15 : 0.08);
        }
    }
    Behavior on color { ColorAnimation { duration: Style.motion } }
    Behavior on opacity { NumberAnimation { duration: Style.motion } }

    Words {
        id: words
        anchors.centerIn: parent
        visible: !!press.label
        text: press.label
        color: press.ink
        wrapMode: Text.NoWrap
        font { pixelSize: press.size; weight: Font.Medium }
    }
    MouseArea {
        id: mouse
        anchors.fill: parent
        enabled: press.ready
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        acceptedButtons: Qt.LeftButton | Qt.RightButton | Qt.MiddleButton
        onClicked: event => press.act(event)
        onPressed: press.held(true)
        onReleased: press.held(false)
        onCanceled: press.held(false)
    }
    Item { id: own; anchors.fill: parent }
}
