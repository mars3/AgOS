import QtQuick
import QtQuick.Layouts

Card {
    id: card
    readonly property string ask: Core.home.ask || ""
    spacing: 14

    Words { visible: !!card.ask; text: card.ask === "off" ? Core.t("Выключить компьютер?") : Core.t("Перезагрузить компьютер?"); font.weight: Font.DemiBold }
    Small { visible: !!card.ask; Layout.fillWidth: true; text: Core.t("Чтобы вернуться в Windows, выньте флешку, когда экран погаснет.") }
    // Крупный шрифт не помещается в строку: кнопки переносятся.
    Flow {
        Layout.fillWidth: true
        spacing: 8
        visible: !card.ask
        Press { label: Core.t("Заблокировать"); onAct: Core.send("home", "lock") }
        Press { label: Core.t("Выключить"); onAct: Core.send("home", "power", "off") }
        Press { label: Core.t("Перезагрузить"); onAct: Core.send("home", "power", "reboot") }
    }
    Flow {
        Layout.fillWidth: true
        spacing: 8
        visible: !!card.ask
        Press { look: "danger"; label: card.ask === "off" ? Core.t("Выключить") : Core.t("Перезагрузить"); onAct: Core.send("home", "do", card.ask) }
        Press { label: Core.t("Отмена"); onAct: Core.send("home", "cancel") }
    }
    Small { visible: Core.home.powerFailed === true && !card.ask; Layout.fillWidth: true; text: Core.t("Не получилось. Удерживайте кнопку питания 5 секунд.") }
}
