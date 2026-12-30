import QtQuick
import QtQuick.Layouts

RowLayout {
    readonly property var home: Core.home
    Layout.fillWidth: true
    Layout.margins: 8
    ColumnLayout {
        spacing: 4
        Words { text: home.time || "--:--"; lineHeight: 0.95; font { pixelSize: Math.round(92 * Style.textScale); weight: Font.Light; features: ({ tnum: 1 }) } }
        Words { text: home.date || ""; color: Style.muted; font.weight: Font.Medium }
    }
    Item { Layout.fillWidth: true }
    ColumnLayout {
        spacing: 6
        Repeater {
            model: Core.home.status || []
            Small { required property string modelData; Layout.alignment: Qt.AlignRight; text: modelData }
        }
    }
}
