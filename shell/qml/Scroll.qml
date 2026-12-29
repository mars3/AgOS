// Прокрутка с узкой полоской справа.
import QtQuick

Flickable {
    id: flick
    property bool bar: contentHeight > height + 1
    contentWidth: width
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    interactive: bar

    Rectangle {
        parent: flick
        visible: flick.bar
        x: flick.width - width
        y: flick.visibleArea.yPosition * flick.height
        width: 6
        height: Math.max(24, flick.visibleArea.heightRatio * flick.height)
        radius: 3
        color: Style.white(0.22)
    }
}
