// Правый Ctrl приходит прямо от Hyprland, и нажатие, и отпускание: программы ради этого не запускаются.
// Сами сочетания в build/files/hypr/hyprland.conf.
import QtQuick
import Quickshell
import Quickshell.Hyprland

Scope {
    GlobalShortcut {
        appid: "agos"
        name: "ctrl"
        description: Core.t("Говорить с ИИ")
        onPressed: Core.send("home", "ctrl", true)
        onReleased: Core.send("home", "ctrl", false)
    }
    // Ctrl+C и другие сочетания: Ctrl нажали не ради разговора.
    GlobalShortcut { appid: "agos"; name: "combo"; onPressed: Core.send("home", "combo") }
}
