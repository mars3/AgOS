// Блокировка экрана (ADR 0051). Отдельный процесс Quickshell: запускает его /usr/libexec/agos-lock.
// Выход с кодом 0 значит, что экран открыт паролем. Убитый процесс экран не открывает.
import QtQuick
import Quickshell
import Quickshell.Wayland
import Quickshell.Services.Pam

ShellRoot {
    id: root
    property string typed: ""
    property bool wrong: false
    property date now: new Date()

    // Отдельный процесс без agos-shell, поэтому свои четыре надписи он переводит сам.
    readonly property string lang: Quickshell.env("AGOS_LANG") || "ru"
    function t(ru, kk, en) {
        return lang === "kk" ? kk : lang === "en" ? en : ru;
    }

    function check() {
        if (typed.length === 0 || pam.active)
            return;
        wrong = false;
        pam.start();
    }

    // Композитор не дал замок: не делать вид, что экран закрыт.
    Timer { interval: 3000; running: true; onTriggered: if (!lock.secure) Qt.exit(1) }

    Timer { interval: 1000; running: true; repeat: true; onTriggered: root.now = new Date() }

    PamContext {
        id: pam
        configDirectory: "/etc/pam.d"
        config: "agos-lock"
        onPamMessage: if (responseRequired) respond(root.typed)
        onCompleted: result => {
            root.typed = "";
            if (result === PamResult.Success) {
                lock.locked = false;
                Qt.quit();
            } else {
                root.wrong = true;
            }
        }
    }

    WlSessionLock {
        id: lock
        locked: true

        WlSessionLockSurface {
            color: Style.bg

            Column {
                anchors.centerIn: parent
                spacing: 14

                Words {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: Qt.formatTime(root.now, "HH:mm")
                    font.pixelSize: 112
                    font.weight: Font.Light
                }
                Words {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: root.now.toLocaleDateString(Qt.locale(root.t("ru_RU", "kk_KZ", "en_US")), "dddd, d MMMM")
                    color: Style.muted
                    font.pixelSize: 20
                }
                Item { width: 1; height: 24 }
                Rectangle {
                    anchors.horizontalCenter: parent.horizontalCenter
                    width: 380
                    height: 54
                    radius: Style.radiusField
                    color: Style.color("field")
                    border.width: 2
                    border.color: root.wrong ? Style.danger : Style.accent

                    Words {
                        anchors.centerIn: parent
                        visible: field.length === 0
                        text: pam.active ? root.t("Проверяю", "Тексеріп жатырмын", "Checking") : root.t("Пароль", "Құпиясөз", "Password")
                        color: Style.muted
                    }
                    TextInput {
                        id: field
                        anchors.fill: parent
                        anchors.margins: 16
                        focus: true
                        clip: true
                        readOnly: pam.active
                        echoMode: TextInput.Password
                        horizontalAlignment: TextInput.AlignHCenter
                        verticalAlignment: TextInput.AlignVCenter
                        color: Style.text
                        font.family: Style.font
                        font.pixelSize: Style.body
                        text: root.typed
                        onTextEdited: {
                            root.typed = text;
                            root.wrong = false;
                        }
                        onAccepted: root.check()
                        Keys.onEscapePressed: root.typed = ""
                        Component.onCompleted: forceActiveFocus()
                    }
                }
                Small {
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: root.wrong ? root.t("Пароль не подошёл. Проверьте раскладку и Caps Lock.", "Құпиясөз сәйкес келмеді. Пернетақта тілі мен Caps Lock-ты тексеріңіз.", "Wrong password. Check the keyboard layout and Caps Lock.") : root.t("Тот же пароль, что при включении, английскими буквами", "Қосқандағы құпиясөз, ағылшын әріптерімен", "The same password as at startup, in English letters")
                    color: root.wrong ? Style.danger : Style.muted
                }
            }
        }
    }
}
