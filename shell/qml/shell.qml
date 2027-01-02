// Экран AgOS. Что показывать, решает программа agos-shell (shell/src), здесь только вид.
import QtQuick
import Quickshell
import Quickshell.Wayland

ShellRoot {
    Variants {
        model: Quickshell.screens
        Home { }
    }
    Variants {
        model: Quickshell.screens
        Bar { }
    }
    Agents { }
    Setup { }
    Strip { }
    Alarm { }
    Fault { }
    First { }
    Pilot { }
    // Автоблокировка (ADR 0072). Видео и звонки просят не считать это простоем.
    IdleMonitor {
        enabled: (Core.setup.idle || 0) > 0
        timeout: Core.setup.idle || 0
        onIsIdleChanged: if (isIdle) Core.send("setup", "idle")
    }
    // Клавиши, которые в Hyprland приходят без запуска программ. В запасном labwc их заменяет rc.xml.
    LazyLoader {
        active: !!Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE")
        source: "Shortcuts.qml"
    }
}
