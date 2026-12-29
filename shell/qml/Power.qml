import QtQuick
import QtQuick.Layouts

Card {
    id: card
    readonly property string ask: Core.home.ask || ""
    spacing: 14

    Words { visible: !!card.ask; text: card.ask === "off" ? "Выключить компьютер?" : "Перезагрузить компьютер?"; font.weight: Font.DemiBold }
    Small { visible: !!card.ask; Layout.fillWidth: true; text: "Чтобы вернуться в Windows, выньте флешку, когда экран погаснет." }
    // Крупный шрифт не помещается в строку: кнопки переносятся.
    Flow {
        Layout.fillWidth: true
        spacing: 8
        visible: !card.ask
        Press { label: "Заблокировать"; onAct: Core.send("home", "lock") }
        Press { label: "Выключить"; onAct: Core.send("home", "power", "off") }
        Press { label: "Перезагрузить"; onAct: Core.send("home", "power", "reboot") }
    }
    Flow {
        Layout.fillWidth: true
        spacing: 8
        visible: !!card.ask
        Press { look: "danger"; label: card.ask === "off" ? "Выключить" : "Перезагрузить"; onAct: Core.send("home", "do", card.ask) }
        Press { label: "Отмена"; onAct: Core.send("home", "cancel") }
    }
    Small { visible: Core.home.powerFailed === true && !card.ask; Layout.fillWidth: true; text: "Не получилось. Удерживайте кнопку питания 5 секунд." }
}
