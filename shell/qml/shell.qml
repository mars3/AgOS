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
    // Автоблокировка (ADR 0073). Видео и звонки просят не считать это простоем.
    // Монитор на каждое время свой: менять timeout у живого нельзя. Quickshell 0.3.2 заводит новое уведомление
    // на месте старого и, если адрес совпал, больше не замечает простоя.
    Variants {
        model: Core.setup.idle > 0 ? [Core.setup.idle] : []
        IdleMonitor {
            required property int modelData
            timeout: modelData
            onIsIdleChanged: if (isIdle) Core.send("setup", "idle")
        }
    }
    // Клавиши, которые в Hyprland приходят без запуска программ. В запасном labwc их заменяет rc.xml.
    LazyLoader {
        active: !!Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE")
        source: "Shortcuts.qml"
    }
}
