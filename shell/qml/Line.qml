// Строка ввода внизу видна всегда, вместе с ней и знак открытого микрофона.
import QtQuick
import QtQuick.Layouts

Rectangle {
    id: line
    readonly property var home: Core.home
    readonly property bool listening: home.talk === "listening"
    implicitHeight: inside.implicitHeight + 28
    color: Qt.rgba(0, 0, 0, 0.35)

    Connections {
        target: Core
        function onHappened(part, what) {
            if (part !== "home") return;
            if (what.insert) field.add(what.insert);
            // Пока вопрос уходил, человек мог начать новый.
            if (what.sent && field.text === what.sent) field.text = "";
        }
    }

    ColumnLayout {
        id: inside
        width: Math.min(1360, parent.width - 72)
        anchors { horizontalCenter: parent.horizontalCenter; verticalCenter: parent.verticalCenter }
        spacing: 8

        RowLayout {
            spacing: 8
            Field { id: field; Layout.fillWidth: true; hint: "Спросите или продиктуйте"; onEnter: Core.send("home", "send", text) }
            Press { visible: !!field.text; label: "Очистить"; onAct: { field.text = ""; field.input.forceActiveFocus(); Core.send("home", "clear"); } }
            Press { visible: !!field.text; look: "accent"; label: "Спросить"; ready: line.home.ready === true; onAct: Core.send("home", "send", field.text) }
            Press { label: line.home.english ? "English" : "Русский"; ready: !line.home.talking; onAct: Core.send("home", "language") }
            // Кнопку держат, пока говорят.
            Press {
                look: "accent"
                implicitWidth: 124
                label: line.listening ? "Слушаю" : line.home.talk === "thinking" ? "Разбираю" : "Говорить"
                border { width: line.listening ? 4 : 0; color: Style.text }
                onHeld: on => Core.send("home", "hold", on)
            }
        }
        RowLayout {
            spacing: 4
            Small {
                Layout.fillWidth: true
                Layout.leftMargin: 4
                // На узком экране от подсказки остались бы два слова.
                opacity: line.width > 1300 ? 1 : 0
                text: (field.text ? line.home.hintTyped : line.home.hint) || ""
                color: Style.tone(line.home.hintTone)
                font.italic: true
                elide: Text.ElideRight
                wrapMode: Text.NoWrap
            }
            Choice { name: "Ответы:"; key: "short"; on: "коротко"; off: "подробно" }
            Choice { name: "Поиск в интернете:"; key: "web" }
            Choice { name: "Озвучка:"; key: "voice"; on: "включена"; off: "выключена" }
            Choice { name: "Память:"; key: "memory"; on: "включена"; off: "выключена" }
        }
    }
}
