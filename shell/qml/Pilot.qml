// Снимок стола агента (ADR 0054): только смотреть, нажатия на него никуда не уходят.
import QtQuick

Float {
    id: window
    readonly property string shot: Core.bar.shot || ""
    open: Core.bar.looking === true && !!shot
    anchors { top: true; right: true }
    implicitWidth: 672
    implicitHeight: 400
    cardWidth: 656
    cardHeight: 376
    cardX: 8
    cardY: 8
    fromY: -12
    Image {
        anchors { fill: parent; margins: 8 }
        source: window.shot
        cache: false
        asynchronous: true
        // Прежний кадр держится, пока грузится новый: без мигания.
        retainWhileLoading: true
        fillMode: Image.PreserveAspectFit
    }
}
