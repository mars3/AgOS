// Значок из style/icons. Линия в файле белая, нужный цвет подставляется в сам рисунок:
// цветные фильтры Qt без видеокарты не работают.
import QtQuick
import Quickshell.Io

Item {
    id: icon
    property string name
    property color color: Style.text
    property int size: Style.icon

    // Картинка вдвое подробнее места на экране, поэтому её размер раскладкам не виден.
    implicitWidth: size
    implicitHeight: size

    Image {
        anchors.fill: parent
        sourceSize: Qt.size(icon.size * 2, icon.size * 2)
        source: file.text() ? "data:image/svg+xml;utf8," + encodeURIComponent(file.text().replace(/#f1f1f6/g, icon.color.toString())) : ""
    }
    FileView { id: file; path: icon.name ? Style.dir + "/icons/" + icon.name + ".svg" : ""; blockLoading: true; printErrors: false }
}
