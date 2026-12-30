// Стеклянная карточка на фоне экрана.
import QtQuick
import QtQuick.Layouts

Rectangle {
    default property alias content: inside.data
    property int pad: Style.px("pad-card")
    property alias spacing: inside.spacing

    Layout.fillWidth: true
    implicitHeight: inside.implicitHeight + pad * 2
    radius: Style.radiusCard
    border.color: Style.glassLine
    gradient: Gradient {
        GradientStop { position: 0; color: Style.glassTop }
        GradientStop { position: 1; color: Style.glassBottom }
    }

    ColumnLayout {
        id: inside
        anchors { fill: parent; margins: parent.pad }
        spacing: 9
    }
}
