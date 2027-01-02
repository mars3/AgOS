// Экран AgOS. Что показывать, решает программа agos-shell (shell/src), здесь только вид.
import QtQuick
import Quickshell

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
    WindowMenu { }
    // Клавиши, которые в Hyprland приходят без запуска программ. В запасном labwc их заменяет rc.xml.
    LazyLoader {
        active: !!Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE")
        source: "Shortcuts.qml"
    }
}
