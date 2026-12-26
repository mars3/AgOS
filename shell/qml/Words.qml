// Надпись. Начертание говорит о роли: 300 большие числа, 400 текст, 500 кнопка, 600 имя, курсив подсказка.
import QtQuick

Text {
    color: Style.text
    font.family: Style.font
    font.pixelSize: Style.body
    font.weight: Font.Normal
    textFormat: Text.PlainText
    renderType: Text.NativeRendering
    wrapMode: Text.Wrap
}
