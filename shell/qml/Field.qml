// Строка ввода.
import QtQuick

Rectangle {
    id: field
    property alias text: input.text
    property alias input: input
    property string hint
    property bool secret
    signal enter()
    signal leave()

    implicitHeight: 50
    radius: Style.radiusField
    color: Style.fade(Style.bg, 0.6)
    border.color: input.activeFocus ? Style.accent : Style.glassLine
    Behavior on border.color { ColorAnimation { duration: Style.motion } }

    function add(words) {
        input.text += (input.text && !input.text.endsWith(" ") ? " " : "") + words;
        input.cursorPosition = input.length;
        input.forceActiveFocus();
    }

    TextInput {
        id: input
        anchors { fill: parent; leftMargin: 16; rightMargin: 16 }
        verticalAlignment: TextInput.AlignVCenter
        clip: true
        color: Style.text
        selectionColor: Style.selection
        selectedTextColor: Style.text
        selectByMouse: true
        font { family: Style.font; pixelSize: Style.body }
        renderType: TextInput.NativeRendering
        echoMode: field.secret ? TextInput.Password : TextInput.Normal
        onAccepted: field.enter()
        Keys.onEscapePressed: field.leave()

        Words {
            anchors.verticalCenter: parent.verticalCenter
            visible: !input.text
            text: field.hint
            color: Style.muted
            font.italic: true
        }
    }
}
