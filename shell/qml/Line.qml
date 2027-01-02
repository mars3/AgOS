// Строка ИИ внизу главного экрана. Её вызывает правый Ctrl, убирают Esc, щелчок мимо или время.
import QtQuick
import QtQuick.Layouts

Rectangle {
    id: line
    readonly property var home: Core.home
    readonly property bool shown: home.line === true
    readonly property bool listening: home.talk === "listening"
    implicitHeight: inside.implicitHeight + 28
    color: Style.fade(Style.bg, 0.65)

    enabled: shown
    onShownChanged: if (shown) field.input.forceActiveFocus(); else field.input.focus = false
    // Забытая пустая строка уходит сама. Пока идёт разговор или человек что-то набрал, она на месте.
    Timer {
        interval: 10000
        running: line.shown && !field.text && !line.home.talking && !Core.assist.strip && !over.hovered
        onTriggered: Core.send("home", "hide")
    }
    HoverHandler { id: over }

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
            Field { id: field; Layout.fillWidth: true; hint: Core.t("Спросите или продиктуйте"); onEnter: Core.send("home", "send", text); onLeave: Core.send("home", "hide") }
            Press { visible: !!field.text; label: Core.t("Очистить"); onAct: { field.text = ""; field.input.forceActiveFocus(); Core.send("home", "clear"); } }
            Press { visible: !!field.text; look: "accent"; label: Core.t("Спросить"); ready: line.home.ready === true; onAct: Core.send("home", "send", field.text) }
            Press { label: line.home.english ? "English" : "Русский"; ready: !line.home.talking; onAct: Core.send("home", "language") }
            // Кнопку держат, пока говорят.
            Press {
                look: "accent"
                implicitWidth: 124
                label: line.listening ? Core.t("Слушаю") : line.home.talk === "thinking" ? Core.t("Разбираю") : Core.t("Говорить")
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
            Choice { name: Core.t("Ответы:"); key: "short"; on: Core.t("коротко"); off: Core.t("подробно") }
            Choice { name: Core.t("Поиск в интернете:"); key: "web" }
            Choice { name: Core.t("Озвучка:"); key: "voice"; on: Core.t("включена"); off: Core.t("выключена") }
            Choice { name: Core.t("Память:"); key: "memory"; on: Core.t("включена"); off: Core.t("выключена") }
        }
    }
}
