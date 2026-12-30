// Виджет по готовому лекалу (ADR 0065): только данные, своего кода у него нет.
// Какие лекала и поля бывают: shell/src/interface.md, проверяет их shell/src/look.rs.
import QtQuick
import QtQuick.Layouts

Card {
    id: card
    property var data_: ({})
    readonly property string kind: data_.kind || ""
    spacing: 8

    Words { Layout.fillWidth: true; visible: !!text; text: card.data_.title || ""; font.weight: Font.DemiBold }

    Words { Layout.fillWidth: true; visible: card.kind === "note" && !!text; text: card.data_.text || "" }

    Repeater {
        model: card.kind === "list" ? card.data_.items || [] : []
        RowLayout {
            required property string modelData
            spacing: 10
            Rectangle { Layout.alignment: Qt.AlignTop; Layout.topMargin: Style.body / 2; implicitWidth: 6; implicitHeight: 6; radius: 3; color: Style.accent }
            Words { Layout.fillWidth: true; text: modelData }
        }
    }

    // Большое число: значение, дни до даты, время в другом поясе.
    Words {
        Layout.fillWidth: true
        visible: ["number", "countdown", "clock"].includes(card.kind)
        text: card.data_.value || ""
        color: Style.accent
        font { pixelSize: Math.round(44 * Style.textScale); weight: Font.Light; features: ({ tnum: 1 }) }
    }

    Rectangle {
        visible: card.kind === "progress"
        Layout.fillWidth: true
        implicitHeight: 8
        radius: 4
        color: Style.veil(0.12)
        Rectangle { width: parent.width * (card.data_.share || 0) / 100; height: parent.height; radius: 4; color: Style.accent }
    }
    Words { visible: card.kind === "progress"; text: (card.data_.share || 0) + " %"; font { pixelSize: Style.big; weight: Font.Light } }

    Small { Layout.fillWidth: true; visible: !!text; text: card.data_.caption || "" }

    Flow {
        Layout.fillWidth: true
        visible: card.kind === "buttons"
        spacing: 8
        Repeater {
            model: card.kind === "buttons" ? card.data_.buttons || [] : []
            Press {
                required property var modelData
                label: modelData.label
                padX: 16
                padY: 9
                onAct: modelData.app ? Core.send("home", "open", modelData.app) : Core.send("home", "visit", modelData.url)
            }
        }
    }

    Image {
        visible: card.kind === "picture"
        source: card.kind === "picture" && card.data_.path ? "file://" + card.data_.path : ""
        Layout.fillWidth: true
        Layout.preferredHeight: 220
        sourceSize.width: 900
        fillMode: Image.PreserveAspectFit
        asynchronous: true
    }
}
