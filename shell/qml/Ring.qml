// Доля кольцом: процессор, память, флешка.
import QtQuick
import QtQuick.Layouts

Card {
    id: card
    property var ring: ({})
    property real share: ring.share || 0
    Behavior on share { NumberAnimation { duration: Style.slide * 2; easing.type: Easing.OutCubic } }
    spacing: 14

    Words { Layout.alignment: Qt.AlignHCenter; text: Core.t(card.ring.id || ""); font.weight: Font.DemiBold }
    Item {
        Layout.alignment: Qt.AlignHCenter
        implicitWidth: 116
        implicitHeight: 116
        // Холст, а не Shape: без видеокарты Shape рисует мимо границ прокрутки.
        Canvas {
            anchors.fill: parent
            property real share: card.share
            onShareChanged: requestPaint()
            // Холст сам не заметит, что сменились цвета.
            property var colors: [Style.accent, Style.text]
            onColorsChanged: requestPaint()
            onPaint: {
                const ctx = getContext("2d");
                const arc = (part, color) => {
                    ctx.beginPath();
                    ctx.arc(58, 58, 54, -Math.PI / 2, Math.PI * (2 * part - 0.5));
                    ctx.strokeStyle = color;
                    ctx.stroke();
                };
                ctx.reset();
                ctx.lineWidth = 5;
                ctx.lineCap = "round";
                arc(1, Style.veil(0.12));
                if (share > 0.004)
                    arc(share, share > 0.9 ? Style.danger : Style.accent);
            }
        }
        Words { anchors.centerIn: parent; text: Math.round(card.share * 100) + "%"; font { pixelSize: Style.big; weight: Font.Light; features: ({ tnum: 1 }) } }
    }
    Small { Layout.fillWidth: true; horizontalAlignment: Text.AlignHCenter; text: card.ring.note || "" }
}
