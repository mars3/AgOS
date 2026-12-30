// Значок программы: у своих из общего стиля, у поставленных Linux их собственный, цветной.
import QtQuick

Item {
    id: one
    property var app: ({})
    property int size: Style.icon
    property color color: Style.accent
    width: size
    height: size

    Icon { visible: !one.app.picture; name: one.app.picture ? "" : one.app.icon || "grid"; size: one.size; color: one.color }
    Image {
        visible: !!one.app.picture
        source: one.app.picture ? "file://" + one.app.picture : ""
        width: one.size
        height: one.size
        sourceSize: Qt.size(one.size * 2, one.size * 2)
        fillMode: Image.PreserveAspectFit
    }
}
