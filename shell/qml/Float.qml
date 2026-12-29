// Поверхность поверх окон: появляется и уходит плавно, а нажатия мимо неё достаются приложению.
import QtQuick
import Quickshell
import Quickshell.Wayland

PanelWindow {
    id: window
    property bool open
    /// Откуда появляется.
    property int fromX
    property int fromY
    property alias pad: card.pad
    property alias cardWidth: card.width
    property alias cardHeight: card.height
    property alias cardX: card.x
    property alias cardY: card.y
    property alias edge: card.border.color
    default property alias content: card.data

    visible: open || card.opacity > 0
    color: "transparent"
    exclusiveZone: 0
    mask: Region { item: card }
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    Rectangle {
        id: card
        property int pad: 16
        radius: Style.radiusCard
        color: Style.surface
        border.color: Style.line
        opacity: window.open ? 1 : 0
        transform: Translate {
            x: window.open ? 0 : window.fromX
            y: window.open ? 0 : window.fromY
            Behavior on x { NumberAnimation { duration: Style.slide; easing.type: Easing.OutQuint } }
            Behavior on y { NumberAnimation { duration: Style.slide; easing.type: Easing.OutQuint } }
        }
        Behavior on opacity { NumberAnimation { duration: Style.motion } }
    }
}
